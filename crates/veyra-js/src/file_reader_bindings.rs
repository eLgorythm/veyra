//! `FileReader` (M83) — async (deferred) reads of a `Blob`.
//!
//! Design (plan §2.5): the read runs synchronously in Rust
//! (the bytes are already in memory), but ALL events + the
//! `result` assignment are deferred through ONE `GenericJob` on
//! `drain_jobs` (the M81 shape) — a driver evaluating
//! immediately after `readAsText()` sees `readyState` 1, and
//! after the next evaluate sees 2 with `result` set. Inside
//! the job the order is `loadstart` (while `readyState` is
//! still 1) → `result` assigned + `readyState` 2 → `load` →
//! `loadend`.
//!
//! `result` is a JS value (string or `ArrayBuffer`), so it
//! lives in `__veyra_refs` as `__filereader_result_<id>` —
//! never in plain Rust state (the empty `Trace` stays sound).
//! `error` is always `null` in Tier 1 (the only failure — a
//! non-`Blob` argument — throws synchronously instead).
//! M268: `progress` fires once with loaded=total=size (the
//! read is one step, but the event sequence loadstart ->
//! progress -> load -> loadend matches Chrome); every
//! FileReader event is a ProgressEvent. `abort()` while LOADING cancels the queued job
//! (the job checks the flag and stays silent) and fires
//! `abort` + `loadend` synchronously, like XHR's `abort()`.
//! Base64 is hand-rolled (~20 lines, standard alphabet — no
//! `base64` dep, plan §0.6).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use boa_engine::{
    js_string, Context, JsError as BoaError, JsObject, JsValue as BoaValue,
};
use boa_engine::object::{builtins::JsFunction, FunctionObjectBuilder, ObjectInitializer};
use boa_engine::JsData;
use boa_gc::{custom_trace, Finalize, Trace};

use crate::bindings::{
    call_listener_callback, define_accessor, delete_from_refs, get_from_refs, js_bool, js_str,
    native_fn, next_ref_id, parse_listener_options, set_method, store_in_refs, this_event_state,
    throw_dom_exception, type_error, wrap_progress_event, EventState,
};
use crate::blob_bindings::{blob_of, make_array_buffer, BlobData};
use crate::runtime::{boa_error_to_js, HostState, JsError, ListenerEntry};

/// Mutable state of one `FileReader` instance. Plain Rust data
/// only (the `result` value lives in `__veyra_refs`), so the
/// empty `Trace` impl is sound.
#[derive(Debug, Default)]
pub(crate) struct FileReaderState {
    pub id: u64,
    /// 0 EMPTY, 1 LOADING, 2 DONE.
    pub ready_state: u8,
    /// Set by `abort()` while LOADING; the queued job then stays
    /// silent (the abort events already fired synchronously).
    pub cancelled: bool,
    pub listeners: HashMap<String, Vec<ListenerEntry>>,
    pub on_handlers: HashMap<String, u64>,
}

/// JS projection of a `FileReader`.
#[derive(Debug)]
pub(crate) struct FileReaderData {
    pub state: Rc<RefCell<FileReaderState>>,
}

unsafe impl Trace for FileReaderData {
    custom_trace!(this, _mark, {});
}

impl Finalize for FileReaderData {}

impl JsData for FileReaderData {}

/// `this` must be a `FileReader` wrapper.
fn this_reader(this: &BoaValue) -> Result<Rc<RefCell<FileReaderState>>, BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-FileReader object"));
    };
    let Some(data) = obj.downcast_ref::<FileReaderData>() else {
        return Err(type_error("method called on a non-FileReader object"));
    };
    Ok(data.state.clone())
}

fn this_reader_obj(
    this: &BoaValue,
) -> Result<(JsObject, Rc<RefCell<FileReaderState>>), BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-FileReader object"));
    };
    let state = this_reader(this)?;
    Ok((obj, state))
}

/// Standard-alphabet base64 (plan §0.6 — hand-rolled, no dep).
/// `pub(crate)`: `toDataURL` (M85) reuses it for PNG bytes.
pub(crate) fn base64_encode(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((bytes.len() + 2) / 3 * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(ALPHABET[(n >> 18) as usize & 63] as char);
        out.push(ALPHABET[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

/// Dispatch one event at a FileReader (the XHR dispatch
/// pattern, over the M83 `EventState` fields).
/// Dispatch an event on a reader: the `_state` form dispatches
/// the CALLER's event object (used by `dispatchEvent` — the
/// XHR pattern); the plain form creates a fresh `Event` (used
/// by the delivery jobs).
fn dispatch_reader_event_state(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    reader_obj: &JsObject,
    reader_state: &Rc<RefCell<FileReaderState>>,
    event_state: &Rc<RefCell<EventState>>,
    event_obj: &JsObject,
) {
    let id = reader_state.borrow().id;
    {
        let mut borrowed = event_state.borrow_mut();
        borrowed.target_filereader_id = Some(id);
        borrowed.current_target_filereader_id = Some(id);
        borrowed.begin_target_dispatch();
    }
    let event_type = event_state.borrow().event_type.clone();
    let entries: Vec<ListenerEntry> = reader_state
        .borrow()
        .listeners
        .get(&event_type)
        .cloned()
        .unwrap_or_default();
    let this = BoaValue::from(reader_obj.clone());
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
        if let Some(list) = reader_state.borrow_mut().listeners.get_mut(&event_type) {
            list.retain(|e| !once_fired.contains(&e.ref_id));
        }
        for id in &once_fired {
            delete_from_refs(state, &format!("__cb_{id}"), ctx);
        }
    }
    {
        let mut borrowed = event_state.borrow_mut();
        borrowed.current_target_filereader_id = None;
        borrowed.end_target_dispatch();
    }
}

fn dispatch_reader_event(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    reader_obj: &JsObject,
    reader_state: &Rc<RefCell<FileReaderState>>,
    event_type: &str,
) {
    dispatch_reader_progress(ctx, state, reader_obj, reader_state, event_type, 0, 0)
}

fn dispatch_reader_progress(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    reader_obj: &JsObject,
    reader_state: &Rc<RefCell<FileReaderState>>,
    event_type: &str,
    loaded: u64,
    total: u64,
) {
    let event_state = Rc::new(RefCell::new(EventState::new(
        event_type.to_string(),
        false,
        false,
        false,
    )));
    event_state.borrow_mut().is_trusted = true;
    let event_obj = wrap_progress_event(event_state.clone(), loaded, total, ctx, state);
    dispatch_reader_event_state(
        ctx,
        state,
        reader_obj,
        reader_state,
        &event_state,
        &event_obj,
    );
}

/// Set (or clear) an `on*` handler (the XHR pattern).
fn set_reader_on_handler(
    reader_state: &Rc<RefCell<FileReaderState>>,
    state: &Rc<RefCell<HostState>>,
    event_type: &str,
    value: &BoaValue,
    ctx: &mut Context,
) {
    let old = reader_state.borrow_mut().on_handlers.remove(event_type);
    if let Some(ref_id) = old {
        if let Some(list) = reader_state.borrow_mut().listeners.get_mut(event_type) {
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
    reader_state
        .borrow_mut()
        .on_handlers
        .insert(event_type.to_string(), ref_id);
    reader_state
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

/// Which read a queued job performs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReadKind {
    Text,
    ArrayBuffer,
    DataUrl,
}

/// Enqueue the delivery job for one `readAs*` call: `loadstart`
/// (readyState still 1) → assign `result` + readyState 2 →
/// `load` → `loadend`. A cancelled read stays silent (the
/// `abort()` events already fired). The job never returns `Err`.
fn schedule_read_delivery(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    reader_state: &Rc<RefCell<FileReaderState>>,
    kind: ReadKind,
    blob: BlobData,
) {
    let state2 = state.clone();
    let reader_state2 = reader_state.clone();
    let realm = ctx.realm().clone();
    ctx.enqueue_job(
        boa_engine::job::GenericJob::new(
            move |ctx: &mut Context| {
                if reader_state2.borrow().cancelled {
                    state2.borrow_mut().host_jobs_run += 1;
                    return Ok(BoaValue::undefined());
                }
                let Some(reader_obj) = get_from_refs(
                    &state2,
                    &format!("__filereader_{}", reader_state2.borrow().id),
                    ctx,
                )
                .and_then(|v| v.as_object())
                else {
                    state2.borrow_mut().host_jobs_run += 1;
                    return Ok(BoaValue::undefined());
                };
                let total = blob.bytes.len() as u64;
                dispatch_reader_progress(ctx, &state2, &reader_obj, &reader_state2, "loadstart", 0, total);
                if reader_state2.borrow().cancelled {
                    state2.borrow_mut().host_jobs_run += 1;
                    return Ok(BoaValue::undefined());
                }
                let result = match kind {
                    ReadKind::Text => js_str(&String::from_utf8_lossy(&blob.bytes)),
                    ReadKind::ArrayBuffer => {
                        make_array_buffer(&blob.bytes, ctx).unwrap_or(BoaValue::undefined())
                    }
                    ReadKind::DataUrl => js_str(&format!(
                        "data:{};base64,{}",
                        blob.type_,
                        base64_encode(&blob.bytes)
                    )),
                };
                let id = reader_state2.borrow().id;
                store_in_refs(&state2, &format!("__filereader_result_{id}"), result, ctx);
                dispatch_reader_progress(ctx, &state2, &reader_obj, &reader_state2, "progress", total, total);
                reader_state2.borrow_mut().ready_state = 2;
                dispatch_reader_progress(ctx, &state2, &reader_obj, &reader_state2, "load", total, total);
                dispatch_reader_progress(ctx, &state2, &reader_obj, &reader_state2, "loadend", total, total);
                state2.borrow_mut().host_jobs_run += 1;
                Ok(BoaValue::undefined())
            },
            realm,
        )
        .into(),
    );
}

/// Start one read: validates the argument + state, flips to
/// LOADING, enqueues the delivery job.
fn start_read(
    this: &BoaValue,
    args: &[BoaValue],
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
    kind: ReadKind,
) -> Result<BoaValue, BoaError> {
    let reader_state = this_reader(this)?;
    let blob = match args.first().and_then(blob_of) {
        Some(blob) => blob,
        None => {
            return Err(type_error(
                "FileReader read method requires a Blob argument",
            ))
        }
    };
    if reader_state.borrow().ready_state == 1 {
        return Err(throw_dom_exception(
            ctx,
            "InvalidStateError",
            "FileReader is already loading",
        ));
    }
    reader_state.borrow_mut().ready_state = 1;
    reader_state.borrow_mut().cancelled = false;
    schedule_read_delivery(ctx, state, &reader_state, kind, blob);
    Ok(BoaValue::undefined())
}

fn build_reader_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = JsObject::with_object_proto(ctx.intrinsics());

    set_method(&proto, ctx, state, "readAsText", 1, |this, args, state, ctx| {
        // `encoding` is accepted and ignored unless UTF-8 (Tier
        // 1: every label reads as UTF-8 — documented deviation,
        // never a throw).
        start_read(this, args, state, ctx, ReadKind::Text)
    });

    set_method(
        &proto,
        ctx,
        state,
        "readAsArrayBuffer",
        1,
        |this, args, state, ctx| start_read(this, args, state, ctx, ReadKind::ArrayBuffer),
    );

    set_method(
        &proto,
        ctx,
        state,
        "readAsDataURL",
        1,
        |this, args, state, ctx| start_read(this, args, state, ctx, ReadKind::DataUrl),
    );

    set_method(&proto, ctx, state, "abort", 0, |this, _args, state, ctx| {
        let (reader_obj, reader_state) = this_reader_obj(this)?;
        if reader_state.borrow().ready_state != 1 {
            // Not loading: no-op (spec).
            return Ok(BoaValue::undefined());
        }
        reader_state.borrow_mut().cancelled = true;
        reader_state.borrow_mut().ready_state = 2;
        dispatch_reader_event(ctx, state, &reader_obj, &reader_state, "abort");
        dispatch_reader_event(ctx, state, &reader_obj, &reader_state, "loadend");
        Ok(BoaValue::undefined())
    });

    set_method(
        &proto,
        ctx,
        state,
        "addEventListener",
        2,
        |this, args, state, ctx| {
            let reader_state = this_reader(this)?;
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
            let existing: Vec<ListenerEntry> = reader_state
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
            reader_state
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
            let reader_state = this_reader(this)?;
            let event_type = crate::bindings::arg_string(args, 0, ctx)?;
            let Some(callback) = args.get(1).and_then(|v| v.as_object()) else {
                return Ok(BoaValue::undefined());
            };
            let (capture, _once, _passive, _abort_signal) = parse_listener_options(args.get(2), ctx)?;
            let candidates: Vec<ListenerEntry> = reader_state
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
                if let Some(entries) = reader_state.borrow_mut().listeners.get_mut(&event_type) {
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
            let (reader_obj, reader_state) = this_reader_obj(this)?;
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
            dispatch_reader_event_state(
                ctx,
                state,
                &reader_obj,
                &reader_state,
                &event_state,
                &event_obj,
            );
            Ok(js_bool(true))
        },
    );

    let get = native_fn(ctx, "get readyState", 0, state, |this, _args, _state, _ctx| {
        let reader_state = this_reader(this)?;
        let ready_state = reader_state.borrow().ready_state;
        Ok(BoaValue::from(f64::from(ready_state)))
    });
    define_accessor(&proto, "readyState", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get result", 0, state, |this, _args, state, ctx| {
        let reader_state = this_reader(this)?;
        let id = reader_state.borrow().id;
        // `get_from_refs` yields `Some(undefined)` for a
        // missing key (JS property access never throws) — a
        // result is only ever a string / ArrayBuffer, so
        // `undefined` here means "not read yet" and the spec
        // value is `null`.
        match get_from_refs(state, &format!("__filereader_result_{id}"), ctx) {
            Some(v) if !v.is_undefined() => Ok(v),
            _ => Ok(BoaValue::null()),
        }
    });
    define_accessor(&proto, "result", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get error", 0, state, |this, _args, _state, _ctx| {
        let _ = this_reader(this)?;
        Ok(BoaValue::null())
    });
    define_accessor(&proto, "error", Some(get), None, ctx)?;

    // ReadyState constants on the prototype (spec has them on
    // both the prototype and the constructor).
    for (name, value) in [("EMPTY", 0), ("LOADING", 1), ("DONE", 2)] {
        crate::bindings::define_data(
            &proto,
            name,
            BoaValue::from(f64::from(value)),
            true,
            true,
            true,
            ctx,
        )?;
    }

    for (prop, event_type) in [
        ("onloadstart", "loadstart"),
        ("onprogress", "progress"),
        ("onload", "load"),
        ("onabort", "abort"),
        ("onerror", "error"),
        ("onloadend", "loadend"),
    ] {
        define_reader_on_handler(&proto, ctx, state, prop, event_type)?;
    }

    Ok(proto)
}

/// One `on*` handler property pair.
fn define_reader_on_handler(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    prop: &str,
    event_type: &str,
) -> Result<(), JsError> {
    let event_type_owned = event_type.to_string();
    let get = native_fn(ctx, &format!("get {prop}"), 0, state, move |this, _args, state, ctx| {
        let reader_state = this_reader(this)?;
        let handler = reader_state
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
            let reader_state = this_reader(this)?;
            let value = args.first().cloned().unwrap_or(BoaValue::undefined());
            set_reader_on_handler(&reader_state, state, &event_type_owned, &value, ctx);
            Ok(BoaValue::undefined())
        },
    );
    define_accessor(proto, prop, Some(get), Some(set), ctx)
}

fn build_reader_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsFunction, JsError> {
    let proto = build_reader_proto(ctx, state)?;
    store_in_refs(
        state,
        "__filereader_proto",
        BoaValue::from(proto.clone()),
        ctx,
    );

    let native = crate::bindings::make_native(state, |_this, _args, state, ctx| {
        let id = next_ref_id(state);
        let reader_state = Rc::new(RefCell::new(FileReaderState {
            id,
            ..Default::default()
        }));
        let Some(proto) = get_from_refs(state, "__filereader_proto", ctx)
            .and_then(|v| v.as_object())
        else {
            return Err(type_error("FileReader proto missing"));
        };
        let obj = ObjectInitializer::with_native_data_and_proto(
            FileReaderData {
                state: reader_state,
            },
            proto,
            ctx,
        )
        .build();
        store_in_refs(
            state,
            &format!("__filereader_{id}"),
            BoaValue::from(obj.clone()),
            ctx,
        );
        Ok(BoaValue::from(obj))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("FileReader")
        .length(0)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let _ = ctor_obj.set(js_string!("prototype"), proto.clone(), false, ctx);
        for (name, value) in [("EMPTY", 0), ("LOADING", 1), ("DONE", 2)] {
            let _ = crate::bindings::define_data(
                &ctor_obj,
                name,
                BoaValue::from(f64::from(value)),
                true,
                true,
                true,
                ctx,
            );
        }
    }
    let _ = proto.set(js_string!("constructor"), ctor.clone(), false, ctx);
    Ok(ctor)
}

/// Install the `FileReader` global (called from
/// `install_globals`).
pub(crate) fn install_file_reader(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let ctor = build_reader_constructor(ctx, state)?;
    ctx.global_object()
        .set(js_string!("FileReader"), ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    Ok(())
}
