//! `window.matchMedia` + `MediaQueryList` (M232): the
//! query evaluates through the same media engine `@media`
//! uses (`veyra_css::media_query_applies`) against the
//! realm's live viewport + emulated color scheme /
//! reduced-motion. `change` fires from
//! `BoaRuntime::set_viewport` (and the scheme/motion
//! setters) when a registered list's `matches` flips —
//! the event is a `MediaQueryListEvent`-shaped object
//! (`type: "change"`, `matches`, `media`, target = the
//! list). Legacy `addListener`/`removeListener` alias the
//! EventTarget pair. A list with no listeners is pruned
//! from the registry on the next viewport change (the
//! object itself stays usable; `matches` is always live).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use boa_engine::object::builtins::JsFunction;
use boa_engine::object::ObjectInitializer;
use boa_engine::{js_string, Context, JsError as BoaError, JsObject, JsValue as BoaValue};
use boa_engine::JsData;
use boa_gc::{custom_trace, Finalize, Trace};

use crate::bindings::{
    arg_string, call_listener_callback, define_accessor, delete_from_refs, get_from_refs, js_bool,
    js_str, native_fn, next_ref_id, parse_listener_options, set_method, store_in_refs,
    this_event_state, throw_dom_exception, type_error, wrap_event, EventState,
};
use crate::message_channel_bindings::PortListeners;
use crate::runtime::{boa_error_to_js, HostState, JsError, ListenerEntry};

#[derive(Debug)]
pub(crate) struct MqlData {
    pub id: u64,
    pub query: String,
    pub listeners: Rc<RefCell<PortListeners>>,
}

unsafe impl Trace for MqlData {
    custom_trace!(this, _mark, {});
}
impl Finalize for MqlData {}
impl JsData for MqlData {}

/// One registered list in `HostState::media_query_lists`.
pub(crate) struct MqlEntry {
    pub id: u64,
    pub query: String,
    pub last_matches: bool,
    pub obj: JsObject,
    pub listeners: Rc<RefCell<PortListeners>>,
}

/// Evaluate `query` against the realm's current viewport
/// and emulated preferences.
pub(crate) fn eval_query(state: &Rc<RefCell<HostState>>, query: &str) -> bool {
    let shared = state.borrow().shared.clone();
    let sh = shared.borrow();
    let (w, h) = sh.viewport.get();
    let vp = veyra_css::Viewport::new(w, h)
        .with_color_scheme(sh.color_scheme.get())
        .with_reduced_motion(sh.reduced_motion.get());
    veyra_css::media_query_applies(query, &vp)
}

fn this_mql(
    this: &BoaValue,
) -> Result<(JsObject, u64, String, Rc<RefCell<PortListeners>>), BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-MediaQueryList object"));
    };
    let found = obj
        .downcast_ref::<MqlData>()
        .map(|data| (data.id, data.query.clone(), data.listeners.clone()));
    match found {
        Some((id, query, listeners)) => Ok((obj, id, query, listeners)),
        None => Err(type_error("method called on a non-MediaQueryList object")),
    }
}

fn add_listener(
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

fn remove_listener(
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

/// Dispatch one event object to a list's listeners
/// (the BroadcastChannel dispatch shape).
fn dispatch_to_list(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    obj: &JsObject,
    listeners: &Rc<RefCell<PortListeners>>,
    event_state: &Rc<RefCell<EventState>>,
    event_obj: &JsObject,
) -> bool {
    if let Some(data) = obj.downcast_ref::<MqlData>() {
        let mut es = event_state.borrow_mut();
        if es.target_mql_id.is_none() {
            es.target_mql_id = Some(data.id);
        }
        es.current_target_mql_id = Some(data.id);
    }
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
    event_state.borrow_mut().current_target_mql_id = None;
    event_state.borrow_mut().end_target_dispatch();
    !(event_state.borrow().cancelable && event_state.borrow().default_prevented)
}

/// Fire `change` on every registered list whose `matches`
/// flipped since the last check; prune listener-less
/// lists. Called by the runtime's viewport/preference
/// setters (outside JS execution).
pub(crate) fn notify_media_change(ctx: &mut Context, state: &Rc<RefCell<HostState>>) {
    let mut flipped: Vec<(JsObject, Rc<RefCell<PortListeners>>, String, bool)> = Vec::new();
    {
        // Take the registry out first: eval_query borrows
        // HostState, so holding borrow_mut across it panics.
        let entries = std::mem::take(&mut state.borrow_mut().media_query_lists);
        let mut keep: Vec<MqlEntry> = Vec::new();
        for mut entry in entries {
            let now = eval_query(state, &entry.query);
            let has_listeners = entry
                .listeners
                .borrow()
                .listeners
                .values()
                .any(|v| !v.is_empty())
                || !entry.listeners.borrow().on_handlers.is_empty();
            if now != entry.last_matches {
                entry.last_matches = now;
                if has_listeners {
                    flipped.push((
                        entry.obj.clone(),
                        entry.listeners.clone(),
                        entry.query.clone(),
                        now,
                    ));
                }
            }
            if has_listeners {
                keep.push(entry);
            }
        }
        state.borrow_mut().media_query_lists = keep;
    }
    for (obj, listeners, query, matches) in flipped {
        let event_state = Rc::new(RefCell::new(EventState::new(
            "change".to_string(),
            false,
            false,
            false,
        )));
        event_state.borrow_mut().is_trusted = true;
        let event_obj = wrap_event(event_state.clone(), ctx, state);
        let _ = event_obj.set(js_string!("matches"), BoaValue::from(matches), false, ctx);
        let _ = event_obj.set(js_string!("media"), js_str(&query), false, ctx);
        dispatch_to_list(ctx, state, &obj, &listeners, &event_state, &event_obj);
    }
}

fn mql_proto(ctx: &mut Context, state: &Rc<RefCell<HostState>>) -> Result<JsObject, JsError> {
    if let Some(p) = get_from_refs(state, "__media_query_list_proto", ctx).and_then(|v| v.as_object())
    {
        return Ok(p);
    }
    let proto = ObjectInitializer::new(ctx).build();
    crate::bindings::set_to_string_tag(&proto, "MediaQueryList", ctx);

    let get = native_fn(ctx, "get matches", 0, state, |this, _args, state, _ctx| {
        let (_obj, _id, query, _l) = this_mql(this)?;
        Ok(js_bool(eval_query(state, &query)))
    });
    define_accessor(&proto, "matches", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get media", 0, state, |this, _args, _state, _ctx| {
        let (_obj, _id, query, _l) = this_mql(this)?;
        Ok(js_str(&query))
    });
    define_accessor(&proto, "media", Some(get), None, ctx)?;

    // `onchange` handler slot (on_handlers map).
    let get = native_fn(ctx, "get onchange", 0, state, |this, _args, state, ctx| {
        let (_obj, _id, _q, listeners) = this_mql(this)?;
        let ref_id = listeners.borrow().on_handlers.get("change").copied();
        match ref_id {
            Some(ref_id) => Ok(get_from_refs(state, &format!("__cb_{ref_id}"), ctx)
                .unwrap_or_else(BoaValue::null)),
            None => Ok(BoaValue::null()),
        }
    });
    let set = native_fn(ctx, "set onchange", 1, state, |this, args, state, ctx| {
        let (_obj, _id, _q, listeners) = this_mql(this)?;
        let old = listeners.borrow_mut().on_handlers.remove("change");
        if let Some(old) = old {
            remove_on_entry(state, &listeners, old, ctx);
        }
        if let Some(callback) = args.first().and_then(|v| v.as_object()) {
            if JsFunction::from_object(callback.clone()).is_some() {
                let ref_id = next_ref_id(state);
                store_in_refs(state, &format!("__cb_{ref_id}"), BoaValue::from(callback), ctx);
                listeners
                    .borrow_mut()
                    .listeners
                    .entry("change".to_string())
                    .or_default()
                    .push(ListenerEntry { ref_id, capture: false, once: false, passive: false, abort_signal: None });
                listeners.borrow_mut().on_handlers.insert("change".to_string(), ref_id);
            }
        }
        Ok(BoaValue::undefined())
    });
    define_accessor(&proto, "onchange", Some(get), Some(set), ctx)?;

    set_method(&proto, ctx, state, "addEventListener", 2, |this, args, state, ctx| {
        let (_obj, _id, _q, listeners) = this_mql(this)?;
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
        add_listener(state, &listeners, &event_type, &callback, capture, once, passive, abort_signal, ctx);
        Ok(BoaValue::undefined())
    });
    set_method(&proto, ctx, state, "removeEventListener", 2, |this, args, state, ctx| {
        let (_obj, _id, _q, listeners) = this_mql(this)?;
        let event_type = arg_string(args, 0, ctx)?;
        let Some(callback) = args.get(1).and_then(|v| v.as_object()) else {
            return Ok(BoaValue::undefined());
        };
        let (capture, _once, _passive, _abort_signal) = parse_listener_options(args.get(2), ctx)?;
        remove_listener(state, &listeners, &event_type, &callback, capture, ctx);
        Ok(BoaValue::undefined())
    });
    // Legacy pair (deprecated in spec, still everywhere).
    set_method(&proto, ctx, state, "addListener", 1, |this, args, state, ctx| {
        let (_obj, _id, _q, listeners) = this_mql(this)?;
        let Some(callback) = args.first().and_then(|v| v.as_object()) else {
            return Ok(BoaValue::undefined());
        };
        if JsFunction::from_object(callback.clone()).is_none() {
            return Ok(BoaValue::undefined());
        }
        add_listener(state, &listeners, "change", &callback, false, false, false, None, ctx);
        Ok(BoaValue::undefined())
    });
    set_method(&proto, ctx, state, "removeListener", 1, |this, args, state, ctx| {
        let (_obj, _id, _q, listeners) = this_mql(this)?;
        let Some(callback) = args.first().and_then(|v| v.as_object()) else {
            return Ok(BoaValue::undefined());
        };
        remove_listener(state, &listeners, "change", &callback, false, ctx);
        Ok(BoaValue::undefined())
    });
    set_method(&proto, ctx, state, "dispatchEvent", 1, |this, args, state, ctx| {
        let (obj, _id, _q, listeners) = this_mql(this)?;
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
        let ok = dispatch_to_list(ctx, state, &obj, &listeners, &event_state, &event_obj);
        Ok(BoaValue::from(ok))
    });

    store_in_refs(state, "__media_query_list_proto", BoaValue::from(proto.clone()), ctx);
    Ok(proto)
}

fn remove_on_entry(
    state: &Rc<RefCell<HostState>>,
    listeners: &Rc<RefCell<PortListeners>>,
    ref_id: u64,
    ctx: &mut Context,
) {
    if let Some(entries) = listeners.borrow_mut().listeners.get_mut("change") {
        entries.retain(|e| e.ref_id != ref_id);
    }
    delete_from_refs(state, &format!("__cb_{ref_id}"), ctx);
}

/// Install `window.matchMedia` + the `MediaQueryList` /
/// `MediaQueryListEvent` globals (abstract constructors).
pub(crate) fn install_match_media(
    global: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let proto = mql_proto(ctx, state)?;
    let ctor = crate::bindings::build_abstract_constructor(ctx, state, "MediaQueryList", &proto)?;
    global
        .set(js_string!("MediaQueryList"), ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    // MediaQueryListEvent: abstract ctor over Event proto
    // shape (instances are the change events above).
    let event_proto = get_from_refs(state, "__event_proto", ctx)
        .and_then(|v| v.as_object())
        .unwrap_or_else(|| ObjectInitializer::new(ctx).build());
    let mql_event_proto = JsObject::from_proto_and_data(Some(event_proto), ());
    crate::bindings::set_to_string_tag(&mql_event_proto, "MediaQueryListEvent", ctx);
    let ctor = crate::bindings::build_abstract_constructor(
        ctx,
        state,
        "MediaQueryListEvent",
        &mql_event_proto,
    )?;
    global
        .set(js_string!("MediaQueryListEvent"), ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;

    let match_media = native_fn(ctx, "matchMedia", 1, state, |_this, args, state, ctx| {
        let query = arg_string(args, 0, ctx)?;
        let proto = mql_proto(ctx, state).map_err(|e| type_error(e.to_string()))?;
        let listeners = Rc::new(RefCell::new(PortListeners {
            listeners: HashMap::new(),
            on_handlers: HashMap::new(),
        }));
        let id = {
            let mut host = state.borrow_mut();
            let id = host.next_mql_id;
            host.next_mql_id += 1;
            id
        };
        let obj = JsObject::from_proto_and_data(
            Some(proto),
            MqlData { id, query: query.clone(), listeners: listeners.clone() },
        );
        store_in_refs(state, &format!("__mql_{id}"), BoaValue::from(obj.clone()), ctx);
        let last = eval_query(state, &query);
        state.borrow_mut().media_query_lists.push(MqlEntry {
            id,
            query,
            last_matches: last,
            obj: obj.clone(),
            listeners,
        });
        Ok(BoaValue::from(obj))
    });
    global
        .set(js_string!("matchMedia"), match_media, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    Ok(())
}
