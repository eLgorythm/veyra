//! `structuredClone` + `MessageChannel` / `MessagePort`
//! Tier 1 (M193).
//!
//! `structuredClone` exposes the shared structured clone
//! (`clone_js_value` / `idb_value_to_boa`, the IDB /
//! history / postMessage boundary). M196: full clone —
//! BigInt, Map, Set, RegExp, typed arrays, DataView,
//! Blob/File, circular/shared identity; function / symbol
//! throw `DataCloneError`; class instances (incl. `Error`)
//! become plain objects. `{transfer:[arrayBuffer]}` detaches
//! the sender buffer (real neuter via Boa `detach`);
//! transferring a `MessagePort` through `structuredClone`
//! throws `DataCloneError` (Tier 1 — ports transfer through
//! `postMessage` instead).
//!
//! Ports live in the tab's `FrameRegistry` (`ports` map), NOT
//! in a realm: a port is plain Rust state (entangled id,
//! inbound queue, started/closed/detached flags, owner
//! `host_id`), so transferring a port between frames (or
//! into a worker) is just an owner change at materialization
//! in the target realm. The JS wrapper is per-realm (the
//! Worker pattern): listeners live in the wrapper's native
//! data, the wrapper is cached in `__veyra_refs` as
//! `__port_<id>`, and materializing a transferred port mints
//! a FRESH wrapper (spec: the receiver gets a new port
//! object; the sender's reference is neutered — posting to
//! it drops silently).
//!
//! Delivery is a task, never synchronous: `port.postMessage`
//! queues on the entangled port; the owner realm's `tick`
//! drains started ports after microtasks (the M191 window
//! message pump point). A port's queue starts DISABLED
//! (spec): messages queue until `start()` is called or
//! `onmessage` is set (implicit start);
//! `addEventListener('message')` alone does not start it.
//! `close()` disentangles and drops the queue.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use boa_engine::object::builtins::{JsArray, JsArrayBuffer, JsFunction};
use boa_engine::object::{FunctionObjectBuilder, ObjectInitializer};
use boa_engine::{js_string, Context, JsError as BoaError, JsObject, JsValue as BoaValue};
use boa_engine::JsData;
use boa_gc::{custom_trace, Finalize, Trace};

use crate::bindings::{
    arg_string, call_listener_callback, define_accessor, delete_from_refs, get_from_refs, js_bool,
    js_str, make_native, native_fn, next_ref_id, parse_listener_options, set_method,
    store_in_refs, this_event_state, throw_dom_exception, type_error, wrap_event_with_proto,
    EventState,
};
use crate::runtime::{boa_error_to_js, FrameRegistry, HostState, JsError, ListenerEntry, PortMessage};

/// Per-realm listener state of one port wrapper (the
/// `WorkerState` listener half). Callbacks live in
/// `__veyra_refs` by ref id, so the empty `Trace` is sound.
#[derive(Debug, Default)]
pub(crate) struct PortListeners {
    pub listeners: HashMap<String, Vec<ListenerEntry>>,
    pub on_handlers: HashMap<String, u64>,
}

/// JS projection of a `MessagePort`: the registry id plus
/// this realm's listeners.
#[derive(Debug)]
pub(crate) struct PortData {
    pub id: u64,
    pub generation: u64,
    pub listeners: Rc<RefCell<PortListeners>>,
}

unsafe impl Trace for PortData {
    custom_trace!(this, _mark, {});
}

impl Finalize for PortData {}
impl JsData for PortData {}

fn registry_of(state: &Rc<RefCell<HostState>>) -> Rc<RefCell<FrameRegistry>> {
    let shared = state.borrow().shared.clone();
    if let Some(registry) = shared.borrow().frames.clone() {
        return registry;
    }
    // Bare runtime (unit tests, no engine): mint a registry
    // so channels still work same-realm. The engine installs
    // its own before scripts run in a real tab.
    let registry = Rc::new(RefCell::new(FrameRegistry::default()));
    shared.borrow_mut().frames = Some(registry.clone());
    registry
}

fn own_host(state: &Rc<RefCell<HostState>>) -> u64 {
    state.borrow().host_id
}

fn this_port(
    this: &BoaValue,
) -> Result<(JsObject, u64, u64, Rc<RefCell<PortListeners>>), BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-MessagePort object"));
    };
    let (id, generation, listeners) = match obj.downcast_ref::<PortData>() {
        Some(data) => (data.id, data.generation, data.listeners.clone()),
        None => return Err(type_error("method called on a non-MessagePort object")),
    };
    Ok((obj, id, generation, listeners))
}

/// True when this wrapper is the port's live generation in
/// its owner realm (not a transferred-away reference).
fn port_live(
    state: &Rc<RefCell<HostState>>,
    port_id: u64,
    generation: u64,
) -> bool {
    let registry = registry_of(state);
    let registry = registry.borrow();
    registry
        .ports
        .get(&port_id)
        .map(|p| p.generation == generation && p.owner_host == own_host(state) && !p.detached)
        .unwrap_or(false)
}

/// Port id behind a JS value, if it is a `MessagePort`.
pub(crate) fn port_id_of(value: &BoaValue) -> Option<u64> {
    value
        .as_object()
        .and_then(|obj| obj.downcast_ref::<PortData>().map(|d| d.id))
}

fn port_proto(ctx: &mut Context, state: &Rc<RefCell<HostState>>) -> JsObject {
    if let Some(proto) = get_from_refs(state, "__message_port_proto", ctx).and_then(|v| v.as_object())
    {
        return proto;
    }
    // Install always builds it first; this is only a guard.
    let proto = build_port_proto(ctx, state).unwrap_or_else(|_| JsObject::with_object_proto(ctx.intrinsics()));
    store_in_refs(state, "__message_port_proto", BoaValue::from(proto.clone()), ctx);
    proto
}

/// The wrapper for `port_id` in THIS realm, cached in
/// `__veyra_refs` so identity holds (`channel.port1 ===
/// channel.port1`, `event.target === port`).
fn wrap_port(state: &Rc<RefCell<HostState>>, ctx: &mut Context, port_id: u64) -> JsObject {
    let key = format!("__port_{port_id}");
    let generation = {
        let registry = registry_of(state);
        let registry = registry.borrow();
        registry.ports.get(&port_id).map(|p| p.generation).unwrap_or(0)
    };
    if let Some(obj) = get_from_refs(state, &key, ctx).and_then(|v| v.as_object()) {
        if obj
            .downcast_ref::<PortData>()
            .map(|d| d.generation == generation)
            .unwrap_or(false)
        {
            return obj;
        }
    }
    mint_port_wrapper(state, ctx, port_id)
}

/// Mint a FRESH wrapper (materializing a transferred port:
/// spec gives the receiver a new object with no listeners,
/// even if this realm held the port before).
fn mint_port_wrapper(state: &Rc<RefCell<HostState>>, ctx: &mut Context, port_id: u64) -> JsObject {
    let proto = port_proto(ctx, state);
    let generation = {
        let registry = registry_of(state);
        let registry = registry.borrow();
        registry.ports.get(&port_id).map(|p| p.generation).unwrap_or(0)
    };
    let obj = ObjectInitializer::with_native_data_and_proto(
        PortData {
            id: port_id,
            generation,
            listeners: Rc::new(RefCell::new(PortListeners::default())),
        },
        proto,
        ctx,
    )
    .build();
    store_in_refs(state, &format!("__port_{port_id}"), BoaValue::from(obj.clone()), ctx);
    obj
}

/// Materialize transferred ports in this realm: ownership
/// moves here, detached clears, queue stays disabled until
/// `onmessage`/`start()` (spec), fresh wrapper each.
pub(crate) fn materialize_ports(
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
    port_ids: &[u64],
) -> Vec<BoaValue> {
    let registry = registry_of(state);
    let host = own_host(state);
    let mut out = Vec::new();
    for &port_id in port_ids {
        {
            let mut registry = registry.borrow_mut();
            if let Some(port) = registry.ports.get_mut(&port_id) {
                port.owner_host = host;
                port.detached = false;
                port.started = false;
                port.generation += 1;
            }
        }
        out.push(BoaValue::from(mint_port_wrapper(state, ctx, port_id)));
    }
    out
}

/// Validate + detach a transfer list. Returns transferred
/// port ids. ArrayBuffers are detached in place. Validation
/// is all-or-nothing: a bad entry throws `DataCloneError`
/// before anything is detached (spec structured-serialize
/// with transfer). `allow_ports` is false for
/// `structuredClone` (Tier 1).
pub(crate) fn extract_transfer(
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
    list: Option<&BoaValue>,
    allow_ports: bool,
) -> Result<Vec<u64>, BoaError> {
    let Some(list) = list else {
        return Ok(Vec::new());
    };
    if list.is_undefined() || list.is_null() {
        return Ok(Vec::new());
    }
    let Some(list_obj) = list.as_object() else {
        return Err(type_error("transfer must be an array"));
    };
    let len = list_obj
        .get(js_string!("length"), ctx)?
        .as_number()
        .unwrap_or(0.0)
        .max(0.0) as usize;
    let registry = registry_of(state);
    let host = own_host(state);
    let mut port_ids: Vec<u64> = Vec::new();
    let mut buffers: Vec<JsArrayBuffer> = Vec::new();
    for i in 0..len {
        let item = list_obj.get(js_string!(i.to_string().as_str()), ctx)?;
        if let Some(port_id) = port_id_of(&item) {
            if !allow_ports {
                return Err(throw_dom_exception(
                    ctx,
                    "DataCloneError",
                    "MessagePort transfer via structuredClone is not supported",
                ));
            }
            if port_ids.contains(&port_id) {
                return Err(throw_dom_exception(
                    ctx,
                    "DataCloneError",
                    "duplicate MessagePort in transfer list",
                ));
            }
            let generation = item
                .as_object()
                .and_then(|o| o.downcast_ref::<PortData>().map(|d| d.generation))
                .unwrap_or(u64::MAX);
            let valid = {
                let registry = registry.borrow();
                registry
                    .ports
                    .get(&port_id)
                    .map(|p| {
                        p.owner_host == host
                            && !p.detached
                            && !p.closed
                            && p.generation == generation
                    })
                    .unwrap_or(false)
            };
            if !valid {
                return Err(throw_dom_exception(
                    ctx,
                    "DataCloneError",
                    "MessagePort is detached or not owned by this realm",
                ));
            }
            port_ids.push(port_id);
        } else if let Some(obj) = item.as_object() {
            match JsArrayBuffer::from_object(obj) {
                Ok(buffer) => {
                    if buffer.data().is_none() {
                        return Err(throw_dom_exception(
                            ctx,
                            "DataCloneError",
                            "ArrayBuffer is already detached",
                        ));
                    }
                    buffers.push(buffer);
                }
                Err(_) => {
                    return Err(throw_dom_exception(
                        ctx,
                        "DataCloneError",
                        "transfer list entry is not transferable",
                    ));
                }
            }
        } else {
            return Err(throw_dom_exception(
                ctx,
                "DataCloneError",
                "transfer list entry is not transferable",
            ));
        }
    }
    // All valid: detach.
    {
        let mut registry = registry.borrow_mut();
        for &port_id in &port_ids {
            if let Some(port) = registry.ports.get_mut(&port_id) {
                port.detached = true;
            }
        }
    }
    for buffer in buffers {
        let _ = buffer.detach(&BoaValue::undefined());
    }
    Ok(port_ids)
}

/// `structuredClone(value[, {transfer}])`.
fn do_structured_clone(
    state: &Rc<RefCell<HostState>>,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let Some(value) = args.first() else {
        return Err(type_error("structuredClone requires a value argument"));
    };
    let transfer = match args.get(1) {
        Some(options) if !options.is_undefined() && !options.is_null() => {
            let Some(options) = options.as_object() else {
                return Err(type_error("structuredClone options must be an object"));
            };
            let list = options.get(js_string!("transfer"), ctx)?;
            if list.is_undefined() {
                None
            } else {
                Some(list)
            }
        }
        _ => None,
    };
    // Clone first (spec): an uncloneable value throws before
    // anything is detached.
    let cloned = crate::indexed_db_bindings::clone_js_value(value, ctx)?;
    extract_transfer(state, ctx, transfer.as_ref(), false)?;
    crate::indexed_db_bindings::idb_value_to_boa(&cloned, ctx)
}

/// Queue one message on the entangled port of `port_id`.
/// Posting from a detached/closed port, or to a closed/
/// disentangled peer, drops silently (spec) — but the clone
/// and transfer validation already threw where they must.
fn do_port_post_message(
    state: &Rc<RefCell<HostState>>,
    port_id: u64,
    generation: u64,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let Some(message) = args.first() else {
        return Err(type_error("MessagePort.postMessage requires a message argument"));
    };
    // Second argument: transfer array OR {transfer} options.
    let transfer = match args.get(1) {
        Some(value) if !value.is_undefined() && !value.is_null() => {
            if value.as_object().map(|o| o.is_array()).unwrap_or(false) {
                Some(value.clone())
            } else if let Some(options) = value.as_object() {
                let list = options.get(js_string!("transfer"), ctx)?;
                if list.is_undefined() {
                    None
                } else {
                    Some(list)
                }
            } else {
                return Err(type_error(
                    "MessagePort.postMessage transfer must be an array or options object",
                ));
            }
        }
        _ => None,
    };
    let data = crate::indexed_db_bindings::clone_js_value(message, ctx)?;
    let ports = extract_transfer(state, ctx, transfer.as_ref(), true)?;
    let registry = registry_of(state);
    let mut registry = registry.borrow_mut();
    let target = match registry.ports.get(&port_id) {
        Some(port)
            if !port.detached && !port.closed && port.generation == generation =>
        {
            port.entangled
        }
        _ => None,
    };
    if let Some(target) = target {
        if let Some(peer) = registry.ports.get_mut(&target) {
            if !peer.closed {
                peer.queue.push_back(PortMessage { data, ports });
            }
        }
    }
    Ok(BoaValue::undefined())
}

fn set_port_on_handler(
    listeners: &Rc<RefCell<PortListeners>>,
    state: &Rc<RefCell<HostState>>,
    port_id: u64,
    generation: u64,
    value: &BoaValue,
    ctx: &mut Context,
) {
    set_port_on_handler_for(listeners, state, port_id, generation, "message", value, ctx)
}

/// M241: the same on-handler registration for any event type
/// (`messageerror`); only `onmessage` implicitly starts.
fn set_port_on_handler_for(
    listeners: &Rc<RefCell<PortListeners>>,
    state: &Rc<RefCell<HostState>>,
    port_id: u64,
    generation: u64,
    event_type: &str,
    value: &BoaValue,
    ctx: &mut Context,
) {
    let old = listeners.borrow_mut().on_handlers.remove(event_type);
    if let Some(ref_id) = old {
        if let Some(list) = listeners.borrow_mut().listeners.get_mut(event_type) {
            list.retain(|e| e.ref_id != ref_id);
        }
        delete_from_refs(state, &format!("__cb_{ref_id}"), ctx);
    }
    let Some(callback) = value.as_object() else {
        return;
    };
    if JsFunction::from_object(callback.clone()).is_none() {
        return;
    }
    let ref_id = next_ref_id(state);
    store_in_refs(state, &format!("__cb_{ref_id}"), BoaValue::from(callback.clone()), ctx);
    {
        let mut borrowed = listeners.borrow_mut();
        borrowed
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
        borrowed
            .on_handlers
            .insert(event_type.to_string(), ref_id);
    }
    // Spec: setting `onmessage` implicitly starts the port
    // (only on the live wrapper generation). `onmessageerror`
    // does NOT start it.
    if event_type == "message" && port_live(state, port_id, generation) {
        let registry = registry_of(state);
        let mut registry = registry.borrow_mut();
        if let Some(port) = registry.ports.get_mut(&port_id) {
            port.started = true;
        }
    }
}

fn build_port_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = JsObject::with_object_proto(ctx.intrinsics());

    set_method(&proto, ctx, state, "postMessage", 1, |this, args, state, ctx| {
        let (_obj, port_id, generation, _listeners) = this_port(this)?;
        do_port_post_message(state, port_id, generation, args, ctx)
    });

    set_method(&proto, ctx, state, "start", 0, |this, _args, state, _ctx| {
        let (_obj, port_id, generation, _listeners) = this_port(this)?;
        if port_live(state, port_id, generation) {
            let registry = registry_of(state);
            let mut registry = registry.borrow_mut();
            if let Some(port) = registry.ports.get_mut(&port_id) {
                port.started = true;
            }
        }
        Ok(BoaValue::undefined())
    });

    set_method(&proto, ctx, state, "close", 0, |this, _args, state, _ctx| {
        let (_obj, port_id, generation, _listeners) = this_port(this)?;
        if !port_live(state, port_id, generation) {
            return Ok(BoaValue::undefined());
        }
        let registry = registry_of(state);
        let mut registry = registry.borrow_mut();
        let entangled = match registry.ports.get_mut(&port_id) {
            Some(port) => {
                port.closed = true;
                port.queue.clear();
                port.entangled.take()
            }
            None => None,
        };
        if let Some(peer_id) = entangled {
            if let Some(peer) = registry.ports.get_mut(&peer_id) {
                if peer.entangled == Some(port_id) {
                    peer.entangled = None;
                }
            }
        }
        Ok(BoaValue::undefined())
    });

    set_method(
        &proto,
        ctx,
        state,
        "addEventListener",
        2,
        |this, args, state, ctx| {
            let (_obj, _port_id, _generation, listeners) = this_port(this)?;
            let event_type = arg_string(args, 0, ctx)?;
            let Some(callback) = args.get(1).and_then(|v| v.as_object()) else {
                return Ok(BoaValue::undefined());
            };
            if JsFunction::from_object(callback.clone()).is_none() {
                return Ok(BoaValue::undefined());
            }
            let (capture, once, passive, abort_signal) = parse_listener_options(args.get(2), ctx)?;
            if abort_signal.as_ref().is_some_and(|s| s.borrow().aborted) {
                return Ok(BoaValue::undefined());
            }
            let existing: Vec<ListenerEntry> = listeners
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
            store_in_refs(state, &format!("__cb_{ref_id}"), BoaValue::from(callback), ctx);
            listeners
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
            let (_obj, _port_id, _generation, listeners) = this_port(this)?;
            let event_type = arg_string(args, 0, ctx)?;
            let Some(callback) = args.get(1).and_then(|v| v.as_object()) else {
                return Ok(BoaValue::undefined());
            };
            let (capture, _once, _passive, _abort_signal) = parse_listener_options(args.get(2), ctx)?;
            let candidates: Vec<ListenerEntry> = listeners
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
                if let Some(entries) = listeners.borrow_mut().listeners.get_mut(&event_type) {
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
            let (obj, port_id, _generation, listeners) = this_port(this)?;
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
            let result =
                dispatch_port_event_state(ctx, state, &obj, port_id, &listeners, &event_state, &event_obj);
            Ok(js_bool(result))
        },
    );

    // `onmessage` (+ implicit start on set).
    let get = native_fn(ctx, "get onmessage", 0, state, |this, _args, state, ctx| {
        let (_obj, _port_id, _generation, listeners) = this_port(this)?;
        let handler = listeners.borrow().on_handlers.get("message").copied();
        match handler {
            Some(ref_id) => Ok(
                get_from_refs(state, &format!("__cb_{ref_id}"), ctx).unwrap_or(BoaValue::null())
            ),
            None => Ok(BoaValue::null()),
        }
    });
    let set = native_fn(ctx, "set onmessage", 1, state, |this, args, state, ctx| {
        let (_obj, port_id, generation, listeners) = this_port(this)?;
        let value = args.first().cloned().unwrap_or(BoaValue::undefined());
        set_port_on_handler(&listeners, state, port_id, generation, &value, ctx);
        Ok(BoaValue::undefined())
    });
    define_accessor(&proto, "onmessage", Some(get), Some(set), ctx)?;

    // M241: `onmessageerror` — real handler storage through
    // the same listener registry (dispatch would find it);
    // the engine still never fires messageerror because clone
    // failures throw at the sender (recorded remainder).
    let get = native_fn(ctx, "get onmessageerror", 0, state, |this, _args, state, ctx| {
        let (_obj, _port_id, _generation, listeners) = this_port(this)?;
        let handler = listeners.borrow().on_handlers.get("messageerror").copied();
        match handler {
            Some(ref_id) => Ok(
                get_from_refs(state, &format!("__cb_{ref_id}"), ctx).unwrap_or(BoaValue::null())
            ),
            None => Ok(BoaValue::null()),
        }
    });
    let set = native_fn(ctx, "set onmessageerror", 1, state, |this, args, state, ctx| {
        let (_obj, port_id, generation, listeners) = this_port(this)?;
        let value = args.first().cloned().unwrap_or(BoaValue::undefined());
        set_port_on_handler_for(
            &listeners,
            state,
            port_id,
            generation,
            "messageerror",
            &value,
            ctx,
        );
        Ok(BoaValue::undefined())
    });
    define_accessor(&proto, "onmessageerror", Some(get), Some(set), ctx)?;
    Ok(proto)
}

/// Listener walk at a port (the Worker dispatch pattern).
fn dispatch_port_event_state(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    port_obj: &JsObject,
    port_id: u64,
    listeners: &Rc<RefCell<PortListeners>>,
    event_state: &Rc<RefCell<EventState>>,
    event_obj: &JsObject,
) -> bool {
    {
        let mut borrowed = event_state.borrow_mut();
        borrowed.target_port_id = Some(port_id);
        borrowed.current_target_port_id = Some(port_id);
        borrowed.begin_target_dispatch();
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
        let Some(_callback) = get_from_refs(state, &format!("__cb_{}", entry.ref_id), ctx)
            .and_then(|v| v.as_object())
        else {
            continue;
        };
        if entry.once {
            once_fired.push(entry.ref_id);
        }
        let this = BoaValue::from(port_obj.clone());
        match call_listener_callback(
            ctx,
            state,
            entry,
            event_state,
            &this,
            &[BoaValue::from(event_obj.clone())],
        ) {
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
        if let Some(list) = listeners.borrow_mut().listeners.get_mut(&event_type) {
            list.retain(|e| !once_fired.contains(&e.ref_id));
        }
        for ref_id in &once_fired {
            delete_from_refs(state, &format!("__cb_{ref_id}"), ctx);
        }
    }
    {
        let mut borrowed = event_state.borrow_mut();
        borrowed.current_target_port_id = None;
        borrowed.end_target_dispatch();
    }
    !(event_state.borrow().cancelable && event_state.borrow().default_prevented)
}

/// Drain this realm's started ports (called from
/// `BoaRuntime::tick` after microtasks + window messages).
/// Returns true when anything dispatched. Messages queued
/// by handlers during the drain wait for the next tick
/// (snapshot semantics — each message is its own task).
pub(crate) fn dispatch_port_messages(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> bool {
    let registry = {
        let shared = state.borrow().shared.clone();
        let frames = shared.borrow().frames.clone();
        frames
    };
    let Some(registry) = registry else {
        return false;
    };
    let host = own_host(state);
    let batches: Vec<(u64, Vec<PortMessage>)> = {
        let mut registry = registry.borrow_mut();
        let mut batches = Vec::new();
        for (port_id, port) in registry.ports.iter_mut() {
            if port.owner_host == host && port.started && !port.closed && !port.detached
                && !port.queue.is_empty()
            {
                batches.push((*port_id, port.queue.drain(..).collect()));
            }
        }
        batches
    };
    if batches.is_empty() {
        return false;
    }
    // Deterministic order by port id.
    let mut batches = batches;
    batches.sort_by_key(|(id, _)| *id);
    for (port_id, messages) in batches {
        let wrapper = wrap_port(state, ctx, port_id);
        let Some(listeners) = wrapper
            .downcast_ref::<PortData>()
            .map(|d| d.listeners.clone())
        else {
            continue;
        };
        for message in messages {
            // A handler may have closed the port mid-batch.
            let closed = {
                let registry = registry.borrow();
                registry.ports.get(&port_id).map(|p| p.closed).unwrap_or(true)
            };
            if closed {
                break;
            }
            let Ok(data) = crate::indexed_db_bindings::idb_value_to_boa(&message.data, ctx)
            else {
                continue;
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
            let ports = materialize_ports(state, ctx, &message.ports);
            let _ = event_obj.set(js_string!("data"), data, false, ctx);
            let _ = event_obj.set(js_string!("origin"), js_str(""), false, ctx);
            let _ = event_obj.set(js_string!("source"), BoaValue::null(), false, ctx);
            let _ = event_obj.set(js_string!("lastEventId"), js_str(""), false, ctx);
            let _ = event_obj.set(
                js_string!("ports"),
                BoaValue::from(JsArray::from_iter(ports, ctx)),
                false,
                ctx,
            );
            dispatch_port_event_state(
                ctx,
                state,
                &wrapper,
                port_id,
                &listeners,
                &event_state,
                &event_obj,
            );
        }
    }
    true
}

/// Install `structuredClone` + `MessageChannel` +
/// `MessagePort` on the global. Called from
/// `install_globals` (window) and `install_worker_globals`
/// (worker — `[Exposed=*]` in spec; ports created there are
/// owned by the worker realm and drain on its tick).
pub(crate) fn install_message_channel(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let port_proto = build_port_proto(ctx, state)?;
    store_in_refs(
        state,
        "__message_port_proto",
        BoaValue::from(port_proto.clone()),
        ctx,
    );

    // MessagePort: illegal constructor (spec).
    let native = make_native(state, |_this, _args, _state, _ctx| {
        Err(type_error("Illegal constructor"))
    });
    let port_ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("MessagePort")
        .length(0)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(port_ctor.clone()).as_object() {
        let _ = ctor_obj.set(js_string!("prototype"), port_proto, false, ctx);
    }
    ctx.global_object()
        .set(js_string!("MessagePort"), port_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;

    // MessageChannel: two entangled ports.
    let channel_proto = JsObject::with_object_proto(ctx.intrinsics());
    store_in_refs(
        state,
        "__message_channel_proto",
        BoaValue::from(channel_proto.clone()),
        ctx,
    );
    let native = make_native(state, |_this, _args, state, ctx| {
        let registry = registry_of(state);
        let host = own_host(state);
        let (port1, port2) = {
            let mut registry = registry.borrow_mut();
            let port1 = registry.next_port_id;
            registry.next_port_id += 1;
            let port2 = registry.next_port_id;
            registry.next_port_id += 1;
            registry.ports.insert(
                port1,
                crate::runtime::PortState {
                    entangled: Some(port2),
                    queue: std::collections::VecDeque::new(),
                    started: false,
                    closed: false,
                    detached: false,
                    owner_host: host,
                    generation: 0,
                },
            );
            registry.ports.insert(
                port2,
                crate::runtime::PortState {
                    entangled: Some(port1),
                    queue: std::collections::VecDeque::new(),
                    started: false,
                    closed: false,
                    detached: false,
                    owner_host: host,
                    generation: 0,
                },
            );
            (port1, port2)
        };
        let proto = get_from_refs(state, "__message_channel_proto", ctx)
            .and_then(|v| v.as_object())
            .unwrap_or_else(|| JsObject::with_object_proto(ctx.intrinsics()));
        let obj = ObjectInitializer::new(ctx).build();
        obj.set_prototype(Some(proto));
        let _ = obj.set(
            js_string!("port1"),
            BoaValue::from(wrap_port(state, ctx, port1)),
            false,
            ctx,
        );
        let _ = obj.set(
            js_string!("port2"),
            BoaValue::from(wrap_port(state, ctx, port2)),
            false,
            ctx,
        );
        Ok(BoaValue::from(obj))
    });
    let channel_ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("MessageChannel")
        .length(0)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(channel_ctor.clone()).as_object() {
        let _ = ctor_obj.set(js_string!("prototype"), channel_proto, false, ctx);
    }
    ctx.global_object()
        .set(js_string!("MessageChannel"), channel_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;

    let clone_fn = native_fn(ctx, "structuredClone", 1, state, |_this, args, state, ctx| {
        do_structured_clone(state, args, ctx)
    });
    ctx.global_object()
        .set(js_string!("structuredClone"), clone_fn, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    Ok(())
}
