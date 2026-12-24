//! `BroadcastChannel` (M221): same-origin, same-browser-context
//! messaging across tabs/frames/workers over the engine-wide
//! `WindowRegistry` broadcast table. Structured clone via the
//! shared converter; delivery is a task on the owner realm's
//! tick pump (the MessagePort point), never synchronous; no
//! echo to the sender; `close()` drops queued + future
//! messages. Opaque origins get a dead channel (spec: the
//! origin is the channel key — an opaque origin matches
//! nothing, not even itself).

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use boa_engine::object::builtins::{JsArray, JsFunction};
use boa_engine::object::FunctionObjectBuilder;
use boa_engine::{js_string, Context, JsError as BoaError, JsObject, JsValue as BoaValue};
use boa_engine::JsData;
use boa_gc::{custom_trace, Finalize, Trace};

use crate::bindings::{
    arg_string, call_listener_callback, define_accessor, delete_from_refs, get_from_refs, js_bool,
    js_str, make_native, native_fn, next_ref_id, parse_listener_options, set_method,
    store_in_refs, this_event_state, throw_dom_exception, type_error, wrap_event_with_proto,
    EventState,
};
use crate::message_channel_bindings::PortListeners;
use crate::runtime::{boa_error_to_js, HostState, JsError, ListenerEntry};
use crate::storage::origin_of;
use crate::window_registry::{BroadcastEntry, WindowRegistry};

#[derive(Debug)]
pub(crate) struct BroadcastData {
    pub id: u64,
    pub name: String,
    pub listeners: Rc<RefCell<PortListeners>>,
}

unsafe impl Trace for BroadcastData {
    custom_trace!(this, _mark, {});
}
impl Finalize for BroadcastData {}
impl JsData for BroadcastData {}

fn registry_of(state: &Rc<RefCell<HostState>>) -> Rc<RefCell<WindowRegistry>> {
    let shared = state.borrow().shared.clone();
    if let Some(registry) = shared.borrow().windows.clone() {
        return registry;
    }
    // Bare runtime: mint a local registry so same-realm
    // channels still work (the MessagePort precedent).
    let registry = Rc::new(RefCell::new(WindowRegistry::new()));
    shared.borrow_mut().windows = Some(registry.clone());
    registry
}

fn this_channel(
    this: &BoaValue,
) -> Result<(JsObject, u64, String, Rc<RefCell<PortListeners>>), BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-BroadcastChannel object"));
    };
    let found = obj
        .downcast_ref::<BroadcastData>()
        .map(|data| (data.id, data.name.clone(), data.listeners.clone()));
    match found {
        Some((id, name, listeners)) => Ok((obj, id, name, listeners)),
        None => Err(type_error("method called on a non-BroadcastChannel object")),
    }
}

fn dispatch_bc_event(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    obj: &JsObject,
    listeners: &Rc<RefCell<PortListeners>>,
    event_state: &Rc<RefCell<EventState>>,
    event_obj: &JsObject,
) -> bool {
    event_state.borrow_mut().begin_target_dispatch();
    let event_type = event_state.borrow().event_type.clone();
    let entries: Vec<ListenerEntry> = listeners
        .borrow()
        .listeners
        .get(&event_type)
        .cloned()
        .unwrap_or_default();
    let mut once_fired: Vec<u64> = Vec::new();
    for entry in &entries {
        if get_from_refs(state, &format!("__cb_{}", entry.ref_id), ctx)
            .and_then(|v| v.as_object())
            .is_none()
        {
            continue;
        }
        if entry.once {
            once_fired.push(entry.ref_id);
        }
        if let Err((err, thrown)) = call_listener_callback(
            ctx,
            state,
            entry,
            event_state,
            &BoaValue::from(obj.clone()),
            &[BoaValue::from(event_obj.clone())],
        ) {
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
    event_state.borrow_mut().end_target_dispatch();
    !(event_state.borrow().cancelable && event_state.borrow().default_prevented)
}

/// Tick pump: drain this realm's broadcast queues.
pub(crate) fn dispatch_broadcast_messages(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> bool {
    let registry = {
        let shared = state.borrow().shared.clone();
        let windows = shared.borrow().windows.clone();
        windows
    };
    let Some(registry) = registry else { return false };
    let host = state.borrow().host_id;
    let mut messages = registry.borrow_mut().take_broadcast_for(host);
    if messages.is_empty() {
        return false;
    }
    messages.sort_by_key(|(id, _, _)| *id);
    for (id, origin, data) in messages {
        let Some(wrapper) = get_from_refs(state, &format!("__bc_{id}"), ctx)
            .and_then(|v| v.as_object())
        else {
            continue;
        };
        let Some(listeners) = wrapper
            .downcast_ref::<BroadcastData>()
            .map(|d| d.listeners.clone())
        else {
            continue;
        };
        let closed = registry
            .borrow()
            .broadcast_channels
            .get(&id)
            .map(|e| e.closed)
            .unwrap_or(true);
        if closed {
            continue;
        }
        let Ok(data) = crate::indexed_db_bindings::idb_value_to_boa(&data, ctx) else {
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
        let _ = event_obj.set(js_string!("data"), data, false, ctx);
        let _ = event_obj.set(js_string!("origin"), js_str(&origin), false, ctx);
        let _ = event_obj.set(js_string!("source"), BoaValue::null(), false, ctx);
        let _ = event_obj.set(js_string!("lastEventId"), js_str(""), false, ctx);
        let _ = event_obj.set(
            js_string!("ports"),
            BoaValue::from(JsArray::from_iter(Vec::<BoaValue>::new(), ctx)),
            false,
            ctx,
        );
        dispatch_bc_event(ctx, state, &wrapper, &listeners, &event_state, &event_obj);
    }
    true
}

fn set_on_handler(
    listeners: &Rc<RefCell<PortListeners>>,
    state: &Rc<RefCell<HostState>>,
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
    let Some(callback) = value.as_object() else { return };
    if JsFunction::from_object(callback.clone()).is_none() {
        return;
    }
    let ref_id = next_ref_id(state);
    store_in_refs(state, &format!("__cb_{ref_id}"), BoaValue::from(callback), ctx);
    let mut borrowed = listeners.borrow_mut();
    borrowed
        .listeners
        .entry(event_type.to_string())
        .or_default()
        .push(ListenerEntry { ref_id, capture: false, once: false, passive: false, abort_signal: None });
    borrowed.on_handlers.insert(event_type.to_string(), ref_id);
}

pub(crate) fn install_broadcast_channel(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let proto = JsObject::with_object_proto(ctx.intrinsics());
    store_in_refs(state, "__broadcast_channel_proto", BoaValue::from(proto.clone()), ctx);

    let get = native_fn(ctx, "get name", 0, state, |this, _args, _state, _ctx| {
        let (_obj, _id, name, _l) = this_channel(this)?;
        Ok(js_str(&name))
    });
    define_accessor(&proto, "name", Some(get), None, ctx)?;

    set_method(&proto, ctx, state, "postMessage", 1, |this, args, state, ctx| {
        let (_obj, id, _name, _l) = this_channel(this)?;
        let Some(message) = args.first() else {
            return Err(type_error("BroadcastChannel.postMessage requires a message argument"));
        };
        // Clone first: an uncloneable value throws DataCloneError
        // even on a closed channel (spec order).
        let data = crate::indexed_db_bindings::clone_js_value(message, ctx)?;
        if id != 0 {
            registry_of(state).borrow_mut().post_broadcast(id, &data);
        }
        Ok(BoaValue::undefined())
    });

    set_method(&proto, ctx, state, "close", 0, |this, _args, state, _ctx| {
        let (_obj, id, _name, _l) = this_channel(this)?;
        if id != 0 {
            registry_of(state).borrow_mut().close_broadcast(id);
        }
        Ok(BoaValue::undefined())
    });

    set_method(&proto, ctx, state, "addEventListener", 2, |this, args, state, ctx| {
        let (_obj, _id, _name, listeners) = this_channel(this)?;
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
            if let Some(stored) = get_from_refs(state, &format!("__cb_{}", entry.ref_id), ctx)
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
            .push(ListenerEntry { ref_id, capture, once, passive, abort_signal });
        Ok(BoaValue::undefined())
    });

    set_method(&proto, ctx, state, "removeEventListener", 2, |this, args, state, ctx| {
        let (_obj, _id, _name, listeners) = this_channel(this)?;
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
            if let Some(stored) = get_from_refs(state, &format!("__cb_{}", entry.ref_id), ctx)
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
    });

    set_method(&proto, ctx, state, "dispatchEvent", 1, |this, args, state, ctx| {
        let (obj, _id, _name, listeners) = this_channel(this)?;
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
        Ok(js_bool(dispatch_bc_event(ctx, state, &obj, &listeners, &event_state, &event_obj)))
    });

    for (prop, event_type) in [("onmessage", "message"), ("onmessageerror", "messageerror")] {
        let get = native_fn(ctx, "get onhandler", 0, state, move |this, _args, state, ctx| {
            let (_obj, _id, _name, listeners) = this_channel(this)?;
            let handler = listeners.borrow().on_handlers.get(event_type).copied();
            match handler {
                Some(ref_id) => Ok(get_from_refs(state, &format!("__cb_{ref_id}"), ctx)
                    .unwrap_or(BoaValue::null())),
                None => Ok(BoaValue::null()),
            }
        });
        let set = native_fn(ctx, "set onhandler", 1, state, move |this, args, state, ctx| {
            let (_obj, _id, _name, listeners) = this_channel(this)?;
            let value = args.first().cloned().unwrap_or(BoaValue::undefined());
            set_on_handler(&listeners, state, event_type, &value, ctx);
            Ok(BoaValue::undefined())
        });
        define_accessor(&proto, prop, Some(get), Some(set), ctx)?;
    }

    let native = make_native(state, |_this, args, state, ctx| {
        let name = arg_string(args, 0, ctx)?;
        let (origin, context_id, host) = {
            let borrowed = state.borrow();
            let shared = borrowed.shared.borrow();
            let origin = shared
                .document_url
                .as_deref()
                .and_then(origin_of)
                .map(|s| s.to_string());
            (origin, shared.browser_context_id.clone(), borrowed.host_id)
        };
        // Opaque origin: dead channel (id 0), never matched.
        let id = match origin {
            Some(origin) => registry_of(state).borrow_mut().mint_broadcast(BroadcastEntry {
                context_id,
                origin,
                name: name.clone(),
                owner_host: host,
                closed: false,
                queue: VecDeque::new(),
            }),
            None => 0,
        };
        let proto = get_from_refs(state, "__broadcast_channel_proto", ctx)
            .and_then(|v| v.as_object())
            .unwrap_or_else(|| JsObject::with_object_proto(ctx.intrinsics()));
        let obj = JsObject::from_proto_and_data(
            Some(proto),
            BroadcastData {
                id,
                name,
                listeners: Rc::new(RefCell::new(PortListeners::default())),
            },
        );
        if id != 0 {
            store_in_refs(state, &format!("__bc_{id}"), BoaValue::from(obj.clone()), ctx);
        }
        Ok(BoaValue::from(obj))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("BroadcastChannel")
        .length(1)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let _ = ctor_obj.set(js_string!("prototype"), proto, false, ctx);
    }
    ctx.global_object()
        .set(js_string!("BroadcastChannel"), ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    Ok(())
}
