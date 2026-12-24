//! `AbortController` / `AbortSignal` (M83; M238 statics +
//! `{signal}` listener removal).
//!
//! Design (plan §2.4): per-signal state in
//! `AbortSignalState { id, aborted, listeners, on_handlers }`
//! (the XHR-state shape); the signal object lives in
//! `__veyra_refs` as `__abort_signal_<controller_id>` and the
//! controller returns that same object on every `.signal`
//! access. `AbortSignal` itself is an abstract constructor
//! (`new AbortSignal()` throws — spec); `AbortSignal.abort()`
//! / `.timeout()` statics are Tier 2 (not installed).
//!
//! The abort `reason` is a JS value, so it lives in
//! `__veyra_refs` as `__abort_reason_<signal_id>` (never in
//! plain Rust state — the native data holds no GC-managed
//! pointer, the empty `Trace` stays sound). The default reason
//! is a genuine `Error` object with an own `name` of
//! `AbortError` (built by `abort_error`), created at signal
//! construction so `signal.reason` is stable before abort too.
//!
//! Honest abort semantics (plan §2.4): the engine is
//! synchronous and the fetch hook runs inline, so a signal can
//! only abort BEFORE the hook runs (checked at `fetch()` start)
//! or cancel a queued delivery (the fetch delivery job —
//! present only when a signal is passed — re-checks the signal
//! before resolving). There is no interrupting an in-flight
//! request, because there is no in-flight request in Veyra's
//! synchronous fetch.

use std::cell::RefCell;
use std::rc::Rc;

use boa_engine::{
    js_string, Context, JsError as BoaError, JsObject, JsValue as BoaValue,
};
use boa_engine::object::{builtins::JsFunction, FunctionObjectBuilder, ObjectInitializer};
use boa_engine::JsData;
use boa_gc::{custom_trace, Finalize, Trace};

use boa_engine::symbol::JsSymbol;

use crate::bindings::{
    build_abstract_constructor, call_listener_callback, construct_dom_exception,
    define_accessor, delete_from_refs, get_from_refs, js_bool, native_fn, native_fn_id,
    next_ref_id, parse_listener_options, set_method, store_in_refs, this_event_state,
    throw_dom_exception, type_error, wrap_event, EventState,
};
use crate::runtime::{boa_error_to_js, HostState, JsError, ListenerEntry, Timer, TimerKind};
pub(crate) use crate::runtime::AbortSignalState;

/// JS projection of an `AbortSignal`.
#[derive(Debug)]
pub(crate) struct AbortSignalData {
    pub state: Rc<RefCell<AbortSignalState>>,
}

unsafe impl Trace for AbortSignalData {
    custom_trace!(this, _mark, {});
}

impl Finalize for AbortSignalData {}

impl JsData for AbortSignalData {}

/// JS projection of an `AbortController`: it only owns its
/// signal's shared state (the signal object itself lives in
/// `__veyra_refs`).
#[derive(Debug)]
pub(crate) struct AbortControllerData {
    pub signal: Rc<RefCell<AbortSignalState>>,
}

unsafe impl Trace for AbortControllerData {
    custom_trace!(this, _mark, {});
}

impl Finalize for AbortControllerData {}

impl JsData for AbortControllerData {}

/// A fresh `AbortError` value: a real `DOMException` (M175
/// — the spec default reason is an `AbortError`
/// `DOMException`, so `signal.reason instanceof
/// DOMException === true` and `instanceof Error === false`).
pub(crate) fn abort_error(ctx: &mut Context) -> Result<BoaValue, BoaError> {
    construct_dom_exception(ctx, "AbortError", "The operation was aborted")
}

/// The reason of a signal: the stored value, or the default
/// `AbortError` (created at signal construction, so it is
/// stable across accesses).
pub(crate) fn signal_reason(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    signal: &Rc<RefCell<AbortSignalState>>,
) -> BoaValue {
    let id = signal.borrow().id;
    // `get_from_refs` yields `Some(undefined)` for a missing
    // key (JS property access never throws) — the fallback
    // must test for `undefined`, not `None`, or it is dead
    // code.
    match get_from_refs(state, &format!("__abort_reason_{id}"), ctx) {
        Some(v) if !v.is_undefined() => v,
        _ => abort_error(ctx).unwrap_or(BoaValue::undefined()),
    }
}

/// The signal state behind a JS value, if it is an
/// `AbortSignal` (used by the `fetch()` signal wiring).
pub(crate) fn signal_state_of(value: &BoaValue) -> Option<Rc<RefCell<AbortSignalState>>> {
    let obj = value.as_object()?;
    obj.downcast_ref::<AbortSignalData>()
        .map(|d| d.state.clone())
}

/// `this` must be an `AbortSignal` wrapper.
fn this_signal(this: &BoaValue) -> Result<Rc<RefCell<AbortSignalState>>, BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-AbortSignal object"));
    };
    let Some(data) = obj.downcast_ref::<AbortSignalData>() else {
        return Err(type_error("method called on a non-AbortSignal object"));
    };
    Ok(data.state.clone())
}

/// `this` must be an `AbortController` wrapper.
fn this_controller(this: &BoaValue) -> Result<Rc<RefCell<AbortSignalState>>, BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error(
            "method called on a non-AbortController object",
        ));
    };
    let Some(data) = obj.downcast_ref::<AbortControllerData>() else {
        return Err(type_error(
            "method called on a non-AbortController object",
        ));
    };
    Ok(data.signal.clone())
}

/// Build a fresh `AbortSignal` JS object around shared state
/// (used by the controller constructor; the object is stored
/// in `__veyra_refs` by the caller).
fn make_signal_object(
    signal: Rc<RefCell<AbortSignalState>>,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, BoaError> {
    let proto = match get_from_refs(state, "__abort_signal_proto", ctx)
        .and_then(|v| v.as_object())
    {
        Some(proto) => proto,
        None => return Err(type_error("AbortSignal prototype not installed")),
    };
    Ok(ObjectInitializer::with_native_data_and_proto(
        AbortSignalData { state: signal },
        proto,
        ctx,
    )
    .build())
}

/// Build a fresh, never-aborted `AbortSignal` (M170): the
/// `Request` constructor's signal when neither `init.signal`
/// nor an input `Request` supplies one (Fetch §5.1 — the
/// spec builds a *dependent* signal; Veyra keeps the same
/// object, D3, so a fresh signal here is simply unowned).
/// Mirrors the controller constructor's state setup
/// (default `AbortError` reason stored at construction, so
/// `signal.reason` is stable before abort too). Returns the
/// JS object and its shared state; the caller stores the
/// object in `__veyra_refs` (the `__abort_signal_<id>` key,
/// like the controller does).
pub(crate) fn fresh_signal(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(JsObject, Rc<RefCell<AbortSignalState>>), BoaError> {
    let id = next_ref_id(state);
    let signal_state = Rc::new(RefCell::new(AbortSignalState {
        id,
        ..Default::default()
    }));
    let reason = abort_error(ctx)?;
    store_in_refs(state, &format!("__abort_reason_{id}"), reason, ctx);
    let signal_obj = make_signal_object(signal_state.clone(), ctx, state)?;
    store_in_refs(
        state,
        &format!("__abort_signal_{id}"),
        BoaValue::from(signal_obj.clone()),
        ctx,
    );
    state
        .borrow_mut()
        .abort_signals
        .insert(id, signal_state.clone());
    Ok((signal_obj, signal_state))
}

/// Dispatch one event at a signal: a real `Event` object whose
/// `target` / `currentTarget` are the signal (via the M83
/// `EventState` fields), listeners snapshotted before invoking,
/// `once` removed after, a throwing listener recorded without
/// stopping the rest (the XHR dispatch pattern). Returns
/// `false` when the event was cancelable and its default was
/// prevented (`dispatchEvent` semantics).
/// Dispatch an event on a signal: the `_state` form dispatches
/// the CALLER's event object (used by `dispatchEvent` — the
/// XHR pattern); the plain form creates a fresh `Event` (used
/// by `abort()`).
/// The DOM "signal abort" algorithm (M238 central form):
/// set reason + aborted, purge `{signal}` listeners from the
/// node/window maps, fire `abort`, then abort `any()`
/// dependents with the same reason. Later calls are no-ops.
pub(crate) fn abort_signal(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    signal: &Rc<RefCell<AbortSignalState>>,
    reason: BoaValue,
) {
    let (id, dependents) = {
        let mut borrowed = signal.borrow_mut();
        if borrowed.aborted {
            return;
        }
        borrowed.aborted = true;
        (borrowed.id, std::mem::take(&mut borrowed.dependents))
    };
    store_in_refs(state, &format!("__abort_reason_{id}"), reason.clone(), ctx);
    // Purge tagged listeners eagerly (dispatch also skips
    // them, covering the per-object listener maps).
    let mut purged: Vec<u64> = Vec::new();
    {
        let mut borrowed = state.borrow_mut();
        let mut purge = |entries: &mut Vec<ListenerEntry>| {
            entries.retain(|entry| {
                let dead = entry
                    .abort_signal
                    .as_ref()
                    .is_some_and(|s| s.borrow().id == id);
                if dead {
                    purged.push(entry.ref_id);
                }
                !dead
            });
        };
        for entries in borrowed.listeners.values_mut() {
            purge(entries);
        }
        for entries in borrowed.window_listeners.values_mut() {
            purge(entries);
        }
    }
    for ref_id in purged {
        delete_from_refs(state, &format!("__cb_{ref_id}"), ctx);
    }
    if let Some(signal_obj) =
        get_from_refs(state, &format!("__abort_signal_{id}"), ctx).and_then(|v| v.as_object())
    {
        dispatch_signal_event(ctx, state, &signal_obj, signal, "abort");
    }
    for dependent in dependents {
        abort_signal(ctx, state, &dependent, reason.clone());
    }
}

fn dispatch_signal_event_state(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    signal_obj: &JsObject,
    signal: &Rc<RefCell<AbortSignalState>>,
    event_state: &Rc<RefCell<EventState>>,
    event_obj: &JsObject,
) -> bool {
    let id = signal.borrow().id;
    {
        let mut borrowed = event_state.borrow_mut();
        borrowed.target_abort_signal_id = Some(id);
        borrowed.current_target_abort_signal_id = Some(id);
        borrowed.begin_target_dispatch();
    }
    let event_type = event_state.borrow().event_type.clone();
    let entries: Vec<ListenerEntry> = signal
        .borrow()
        .listeners
        .get(&event_type)
        .cloned()
        .unwrap_or_default();
    let this = BoaValue::from(signal_obj.clone());
    let mut once_fired: Vec<u64> = Vec::new();
    for entry in &entries {
        if event_state.borrow().immediate_propagation_stopped {
            break;
        }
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
                crate::events::record_and_report_callback_error(ctx, state, err, thrown)
            }
        }
        if entry.once {
            once_fired.push(entry.ref_id);
        }
    }
    if !once_fired.is_empty() {
        if let Some(list) = signal.borrow_mut().listeners.get_mut(&event_type) {
            list.retain(|e| !once_fired.contains(&e.ref_id));
        }
        for id in &once_fired {
            delete_from_refs(state, &format!("__cb_{id}"), ctx);
        }
    }
    let mut borrowed = event_state.borrow_mut();
    borrowed.current_target_abort_signal_id = None;
    borrowed.end_target_dispatch();
    !(borrowed.cancelable && borrowed.default_prevented)
}

fn dispatch_signal_event(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    signal_obj: &JsObject,
    signal: &Rc<RefCell<AbortSignalState>>,
    event_type: &str,
) -> bool {
    let event_state = Rc::new(RefCell::new(EventState::new(
        event_type.to_string(),
        false,
        false,
        false,
    )));
    event_state.borrow_mut().is_trusted = true;
    let event_obj = wrap_event(event_state.clone(), ctx, state);
    dispatch_signal_event_state(ctx, state, signal_obj, signal, &event_state, &event_obj)
}

/// Set (or clear) an `onabort` handler: an entry in the same
/// listener map as `addEventListener` (the XHR pattern).
fn set_signal_on_handler(
    signal: &Rc<RefCell<AbortSignalState>>,
    state: &Rc<RefCell<HostState>>,
    event_type: &str,
    value: &BoaValue,
    ctx: &mut Context,
) {
    let old = signal.borrow_mut().on_handlers.remove(event_type);
    if let Some(ref_id) = old {
        if let Some(list) = signal.borrow_mut().listeners.get_mut(event_type) {
            list.retain(|e| e.ref_id != ref_id);
        }
        delete_from_refs(state, &format!("__cb_{ref_id}"), ctx);
    }
    let Some(obj) = value.as_object() else {
        return;
    };
    if JsFunction::from_object(obj.clone()).is_none() {
        return;
    }
    let ref_id = next_ref_id(state);
    store_in_refs(
        state,
        &format!("__cb_{ref_id}"),
        BoaValue::from(obj.clone()),
        ctx,
    );
    signal
        .borrow_mut()
        .on_handlers
        .insert(event_type.to_string(), ref_id);
    signal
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
}

fn build_signal_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = JsObject::with_object_proto(ctx.intrinsics());

    set_method(
        &proto,
        ctx,
        state,
        "throwIfAborted",
        0,
        |this, _args, state, ctx| {
            let signal = this_signal(this)?;
            if signal.borrow().aborted {
                let reason = signal_reason(ctx, state, &signal);
                return Err(BoaError::from_opaque(reason));
            }
            Ok(BoaValue::undefined())
        },
    );

    set_method(
        &proto,
        ctx,
        state,
        "addEventListener",
        2,
        |this, args, state, ctx| {
            let signal = this_signal(this)?;
            let event_type = crate::bindings::arg_string(args, 0, ctx)?;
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
            let existing: Vec<ListenerEntry> = signal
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
            signal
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
            let signal = this_signal(this)?;
            let event_type = crate::bindings::arg_string(args, 0, ctx)?;
            let Some(callback) = args.get(1).and_then(|v| v.as_object()) else {
                return Ok(BoaValue::undefined());
            };
            let (capture, _once, _passive, _abort_signal) = parse_listener_options(args.get(2), ctx)?;
            let candidates: Vec<ListenerEntry> = signal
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
                if let Some(entries) = signal.borrow_mut().listeners.get_mut(&event_type) {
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
            let signal = this_signal(this)?;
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
            let Some(signal_obj) =
                get_from_refs(state, &format!("__abort_signal_{}", signal.borrow().id), ctx)
                    .and_then(|v| v.as_object())
            else {
                return Err(type_error("AbortSignal object not found"));
            };
            let result = dispatch_signal_event_state(
                ctx,
                state,
                &signal_obj,
                &signal,
                &event_state,
                &event_obj,
            );
            Ok(js_bool(result))
        },
    );

    let get = native_fn(ctx, "get aborted", 0, state, |this, _args, _state, _ctx| {
        let signal = this_signal(this)?;
        let aborted = signal.borrow().aborted;
        Ok(js_bool(aborted))
    });
    define_accessor(&proto, "aborted", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get reason", 0, state, |this, _args, state, ctx| {
        let signal = this_signal(this)?;
        Ok(signal_reason(ctx, state, &signal))
    });
    define_accessor(&proto, "reason", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get onabort", 0, state, |this, _args, state, ctx| {
        let signal = this_signal(this)?;
        let handler = signal.borrow().on_handlers.get("abort").copied();
        match handler {
            Some(ref_id) => Ok(get_from_refs(state, &format!("__cb_{ref_id}"), ctx)
                .unwrap_or(BoaValue::null())),
            None => Ok(BoaValue::null()),
        }
    });
    let set = native_fn(ctx, "set onabort", 1, state, |this, args, state, ctx| {
        let signal = this_signal(this)?;
        let value = args.first().cloned().unwrap_or(BoaValue::undefined());
        set_signal_on_handler(&signal, state, "abort", &value, ctx);
        Ok(BoaValue::undefined())
    });
    define_accessor(&proto, "onabort", Some(get), Some(set), ctx)?;

    Ok(proto)
}

fn build_controller_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsFunction, JsError> {
    let proto = JsObject::with_object_proto(ctx.intrinsics());
    // The constructor closure cannot capture `proto` (it must
    // be `'static`); the proto lives in refs (the XHR pattern).
    store_in_refs(
        state,
        "__abort_controller_proto",
        BoaValue::from(proto.clone()),
        ctx,
    );

    set_method(&proto, ctx, state, "abort", 1, |this, args, state, ctx| {
        let signal = this_controller(this)?;
        let reason = match args.first() {
            Some(v) if !v.is_undefined() => v.clone(),
            _ => abort_error(ctx)?,
        };
        abort_signal(ctx, state, &signal, reason);
        Ok(BoaValue::undefined())
    });

    let get = native_fn(ctx, "get signal", 0, state, |this, _args, state, ctx| {
        let signal = this_controller(this)?;
        let id = signal.borrow().id;
        Ok(get_from_refs(state, &format!("__abort_signal_{id}"), ctx)
            .unwrap_or(BoaValue::undefined()))
    });
    define_accessor(&proto, "signal", Some(get), None, ctx)?;

    let native = crate::bindings::make_native(state, |_this, _args, state, ctx| {
        let (_signal_obj, signal_state) = fresh_signal(ctx, state)?;
        let Some(proto) = get_from_refs(state, "__abort_controller_proto", ctx)
            .and_then(|v| v.as_object())
        else {
            return Err(type_error("AbortController proto missing"));
        };
        let obj = ObjectInitializer::with_native_data_and_proto(
            AbortControllerData {
                signal: signal_state,
            },
            proto,
            ctx,
        )
        .build();
        Ok(BoaValue::from(obj))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("AbortController")
        .length(0)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let _ = ctor_obj.set(js_string!("prototype"), proto.clone(), false, ctx);
    }
    let _ = proto.set(js_string!("constructor"), ctor.clone(), false, ctx);
    Ok(ctor)
}

/// Install the `AbortController` / `AbortSignal` globals
/// (called from `install_globals`).
pub(crate) fn install_abort_controller(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let signal_proto = build_signal_proto(ctx, state)?;
    store_in_refs(
        state,
        "__abort_signal_proto",
        BoaValue::from(signal_proto.clone()),
        ctx,
    );
    // `AbortSignal` is an abstract constructor (`new
    // AbortSignal()` throws — spec); instances come from
    // `AbortController` or the M238 statics.
    let signal_ctor = build_abstract_constructor(ctx, state, "AbortSignal", &signal_proto)?;
    if let Some(ctor_obj) = BoaValue::from(signal_ctor.clone()).as_object() {
        set_method(&ctor_obj, ctx, state, "abort", 1, |_this, args, state, ctx| {
            let (obj, signal) = fresh_signal(ctx, state)?;
            let reason = match args.first() {
                Some(v) if !v.is_undefined() => v.clone(),
                _ => signal_reason(ctx, state, &signal),
            };
            abort_signal(ctx, state, &signal, reason);
            Ok(BoaValue::from(obj))
        });
        set_method(&ctor_obj, ctx, state, "timeout", 1, |_this, args, state, ctx| {
            let ms = match args.first() {
                Some(v) => v.to_number(ctx)?,
                None => return Err(type_error("AbortSignal.timeout requires milliseconds")),
            };
            // Same clamp as setTimeout (24 h); NaN/negative -> 0.
            // Spec WebIDL unsigned-long-long wrap is not modeled.
            let delay = std::time::Duration::from_millis(
                if ms.is_nan() { 0.0 } else { ms }.clamp(0.0, 86_400_000.0) as u64,
            );
            let (obj, signal) = fresh_signal(ctx, state)?;
            let signal_id = signal.borrow().id;
            // Plain-u64 capture only (make_native invariant);
            // the state is looked up in the registry at fire.
            let callback = native_fn_id(
                ctx,
                "",
                0,
                state,
                signal_id,
                |_this, _args, state, signal_id, ctx| {
                    let signal = state.borrow().abort_signals.get(&signal_id).cloned();
                    if let Some(signal) = signal {
                        let reason = construct_dom_exception(
                            ctx,
                            "TimeoutError",
                            "The operation timed out",
                        )?;
                        abort_signal(ctx, state, &signal, reason);
                    }
                    Ok(BoaValue::undefined())
                },
            );
            let ref_id = next_ref_id(state);
            store_in_refs(state, &format!("__cb_{ref_id}"), BoaValue::from(callback), ctx);
            let mut borrowed = state.borrow_mut();
            let timer_id = borrowed.next_timer_id;
            borrowed.next_timer_id += 1;
            let due = borrowed.now + delay;
            borrowed.timers.insert(
                timer_id,
                Timer {
                    kind: TimerKind::Timeout,
                    due,
                    interval: delay,
                    ref_id,
                },
            );
            Ok(BoaValue::from(obj))
        });
        set_method(&ctor_obj, ctx, state, "any", 1, |_this, args, state, ctx| {
            let Some(iterable) = args.first().and_then(|v| v.as_object()) else {
                return Err(type_error("AbortSignal.any requires an iterable of AbortSignals"));
            };
            let iterator_fn = iterable
                .get(JsSymbol::iterator(), ctx)?
                .as_object()
                .and_then(JsFunction::from_object)
                .ok_or_else(|| type_error("AbortSignal.any requires an iterable of AbortSignals"))?;
            let iterator = iterator_fn
                .call(&BoaValue::from(iterable), &[], ctx)?
                .as_object()
                .ok_or_else(|| type_error("AbortSignal.any iterator is not an object"))?;
            let next_fn = iterator
                .get(js_string!("next"), ctx)?
                .as_object()
                .and_then(JsFunction::from_object)
                .ok_or_else(|| type_error("AbortSignal.any iterator has no next()"))?;
            let mut sources: Vec<Rc<RefCell<AbortSignalState>>> = Vec::new();
            for _ in 0..10_000 {
                let step = next_fn
                    .call(&BoaValue::from(iterator.clone()), &[], ctx)?
                    .as_object()
                    .ok_or_else(|| type_error("AbortSignal.any iterator result is not an object"))?;
                if step.get(js_string!("done"), ctx)?.to_boolean() {
                    break;
                }
                let value = step.get(js_string!("value"), ctx)?;
                match signal_state_of(&value) {
                    Some(source) => sources.push(source),
                    None => {
                        return Err(type_error(
                            "AbortSignal.any requires an iterable of AbortSignals",
                        ))
                    }
                }
            }
            let (obj, signal) = fresh_signal(ctx, state)?;
            // Already-aborted source (first in iteration order)
            // aborts the dependent immediately with its reason.
            if let Some(source) = sources.iter().find(|s| s.borrow().aborted) {
                let reason = signal_reason(ctx, state, source);
                abort_signal(ctx, state, &signal, reason);
                return Ok(BoaValue::from(obj));
            }
            for source in &sources {
                source.borrow_mut().dependents.push(signal.clone());
            }
            Ok(BoaValue::from(obj))
        });
    }
    ctx.global_object()
        .set(js_string!("AbortSignal"), signal_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    let controller_ctor = build_controller_constructor(ctx, state)?;
    ctx.global_object()
        .set(js_string!("AbortController"), controller_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    Ok(())
}
