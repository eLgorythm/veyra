//! `WebSocket` (M82) — Tier 1 async client over `veyra-net`.
//!
//! Design (plan §1.3, locked): one background thread per
//! connection owns a single-threaded tokio runtime + the
//! tungstenite stream (`veyra_net::ws_client::spawn_ws`). Two
//! channels cross the boundary — outbound
//! (`tokio::sync::mpsc`, sent from sync JS code) and inbound
//! (`std::sync::mpsc`, polled with `try_recv` from
//! `BoaRuntime::tick`, the M32 pump). Only owned `String`s /
//! small enums cross; the engine never touches the socket, so
//! the `!Send` engine stays intact. **Risk #1 (resolved):** the
//! pump point is `BoaRuntime::tick`, driven by the shared
//! `EngineActor` command loop on every 10 ms `recv_timeout`
//! (CDP `actor.rs:2361`, reused by the BiDi server) — so a page
//! sitting idle after `send()` receives its echo with no new
//! navigation; the echo gate proves it.
//!
//! Delivery rides the job queue like M81: `poll_ws_inbound`
//! drains each inbound message and enqueues ONE `GenericJob`
//! per message; the job applies the transition and dispatches
//! the event on `drain_jobs` (end of the same tick). No event
//! ever fires synchronously inside `send()` / `close()`.
//!
//! State lives per instance in `WsData { state:
//! Rc<RefCell<WsState>> }` (plain Rust data, no GC-managed
//! pointer — the empty `Trace` impl is sound, like `XhrData`).
//! Listeners live in that state as `ListenerEntry`s whose
//! callbacks are stored in `__veyra_refs` under `__cb_<ref>`
//! (the window-listener pattern, M24); the WS object itself is
//! stored under `__ws_<id>` (the `__xhr_<id>` pattern) so the
//! delivery job can find it. `on*` handlers are entries in the
//! same listener map, so they fire in registration order with
//! `addEventListener` listeners. Events are real `Event` objects
//! (`wrap_event`); `event.target` / `event.currentTarget` are
//! the WS via `EventState::target_ws_id` /
//! `current_target_ws_id` (M82 fields, the M81 shape).
//! `onmessage` events carry a `data` property (string);
//! `onclose` events carry `code` / `reason` / `wasClean` as
//! plain data properties on the event object (there is no
//! `MessageEvent` / `CloseEvent` constructor in Tier 1).
//!
//! The runtime keeps only `Weak` handles to live instances
//! (`HostState::ws_poll`) for the tick poll; when the JS
//! object is collected the weak ref dies and the entry is
//! pruned — the registry never keeps a socket alive.
//!
//! Binary frames (M178, closing the M82 Tier-1 drop): incoming
//! binary is delivered as a `Blob` or `ArrayBuffer` per
//! `binaryType` at delivery time; `send()` accepts `Blob` /
//! `ArrayBuffer` / typed arrays / `DataView`; `bufferedAmount`
//! is the shared byte counter (binding adds on enqueue, the
//! thread subtracts once written — text and binary alike).
//!
//! Documented deviations (see also the eval doc): `extensions` is
//! always `""` (no extensions negotiated, `permessage-deflate`
//! NOT negotiated); no `MessageEvent` / `CloseEvent`
//! constructors; no reconnect / backoff; no proxy; `wss` with a
//! self-signed cert is rejected (TLS-strict, same rule as
//! navigation). Cross-origin is ALLOWED by design (no
//! same-origin gate — the gate proves it with a different-port
//! echo server).

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::mpsc as std_mpsc;

use boa_engine::{
    js_string, Context, JsError as BoaError, JsObject, JsValue as BoaValue,
};
use boa_engine::object::{builtins::JsFunction, FunctionObjectBuilder, ObjectInitializer};
use boa_engine::JsData;
use boa_gc::{custom_trace, Finalize, Trace};
use veyra_core::parse_url;
use veyra_net::ws_client::{
    spawn_ws, WsBufferedAmount, WsInbound, WsOutbound, WsOutboundSender,
    WsPnaContext, WsTrySendError,
};

use crate::bindings::{
    arg_string, call_listener_callback, define_accessor, define_data, delete_from_refs,
    get_from_refs, js_bool, js_str, make_native, native_fn, parse_listener_options,
    resolve_url_input, set_method, store_in_refs, syntax_error, this_event_state,
    throw_dom_exception, type_error, wrap_event, EventState,
};
use crate::blob_bindings::{array_buffer_bytes, blob_of, make_array_buffer, make_blob_object,
    typed_array_bytes};
use crate::runtime::{boa_error_to_js, HostState, JsError, ListenerEntry};
use crate::headers::is_valid_token;

/// Mutable state of one `WebSocket` instance. Plain Rust data
/// only (listener callbacks live in `__veyra_refs` by ref id),
/// so the empty `Trace` on `WsData` is sound.
#[derive(Debug)]
pub(crate) struct WsState {
    /// Ref id; the object lives in `__veyra_refs` as `__ws_<id>`.
    pub id: u64,
    /// 0 CONNECTING, 1 OPEN, 2 CLOSING, 3 CLOSED.
    pub ready_state: u8,
    /// Resolved absolute URL (display form, no fragment —
    /// `VeyraUrl` drops fragments at parse time), fixed at
    /// construction.
    pub url: String,
    /// Server-selected subprotocol, or `""`.
    pub protocol: String,
    /// `"blob"` (default) or `"arraybuffer"`.
    pub binary_type: String,
    /// `addEventListener` listeners + `on*` handlers, by type,
    /// in registration order.
    pub listeners: std::collections::HashMap<String, Vec<ListenerEntry>>,
    /// Live `on*` handler per type (at most one, like
    /// `window_on_handlers`).
    pub on_handlers: std::collections::HashMap<String, u64>,
    /// Outbound channel to the background thread (`None` once
    /// the thread is gone — after a terminal inbound message).
    pub outbound: Option<WsOutboundSender>,
    /// M220 A200-M7: overflow queue when the bounded outbound
    /// channel is full — drained by `poll_ws_inbound` each tick
    /// (send() never blocks, never drops, order preserved).
    pub pending_outbound: std::collections::VecDeque<WsOutbound>,
    /// Inbound channel from the thread, polled by
    /// `poll_ws_inbound` from `BoaRuntime::tick`.
    pub inbound: Option<std_mpsc::Receiver<WsInbound>>,
    /// Shared `bufferedAmount` counter: this binding adds a
    /// payload's byte length on enqueue; the socket thread
    /// subtracts it once the frame is written (M178).
    pub buffered: WsBufferedAmount,
}

/// JS projection of a `WebSocket`. Holds only the shared Rust
/// state, so the empty `Trace` impl is sound.
#[derive(Debug)]
pub(crate) struct WsData {
    pub state: Rc<RefCell<WsState>>,
}

unsafe impl Trace for WsData {
    custom_trace!(this, _mark, {});
}

impl Finalize for WsData {}

impl JsData for WsData {}

/// `InvalidStateError` as a real `DOMException` (M175 — the
/// M81 convention was a `TypeError` whose message carried
/// the name).
fn invalid_state(ctx: &mut Context, message: impl Into<String>) -> BoaError {
    throw_dom_exception(ctx, "InvalidStateError", &message.into())
}

/// Same convention for `InvalidAccessError` (bad close code).
fn invalid_access(ctx: &mut Context, message: impl Into<String>) -> BoaError {
    throw_dom_exception(ctx, "InvalidAccessError", &message.into())
}

/// `this` must be a `WebSocket` wrapper.
fn this_ws(this: &BoaValue) -> Result<Rc<RefCell<WsState>>, BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-WebSocket object"));
    };
    let Some(data) = obj.downcast_ref::<WsData>() else {
        return Err(type_error("method called on a non-WebSocket object"));
    };
    Ok(data.state.clone())
}

/// `this` as both the wrapper object (for event dispatch) and the
/// shared state.
fn this_ws_obj(this: &BoaValue) -> Result<(JsObject, Rc<RefCell<WsState>>), BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-WebSocket object"));
    };
    let state = this_ws(this)?;
    Ok((obj, state))
}

/// The document's origin (`scheme://host[:port]`, port omitted
/// when it is the scheme default) for the `Origin` handshake
/// header. `None` when there is no document URL (bare runtime)
/// — then no `Origin` header is sent.
fn document_origin(state: &Rc<RefCell<HostState>>) -> Option<String> {
    let doc_url = state.borrow().shared.borrow().document_url.clone()?;
    let parsed = parse_url(&doc_url).ok()?;
    if parsed.host.is_empty() {
        return None;
    }
    let mut origin = format!("{}://{}", parsed.scheme, parsed.host);
    if let Some(port) = parsed.port {
        if Some(port) != parsed.default_port() {
            origin.push_str(&format!(":{port}"));
        }
    }
    Some(origin)
}

/// Dispatch one event at a WS: a real `Event` object whose
/// `target` / `currentTarget` are the WS (via the M82
/// `EventState` fields), with `extra` plain data properties
/// attached (`data` for `message`; `code` / `reason` /
/// `wasClean` for `close`). Listeners are snapshotted before
/// invoking (additions during the dispatch do not run in it),
/// `once` listeners removed after, a throwing listener recorded
/// as a script error without stopping the rest (the window/node
/// dispatch pattern). `currentTarget` is cleared when the
/// dispatch ends; `target` stays set (spec).
fn dispatch_ws_event(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    ws_obj: &JsObject,
    ws_state: &Rc<RefCell<WsState>>,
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
    dispatch_ws_event_state(ctx, state, ws_obj, ws_state, &event_state, &event_obj);
}

/// Dispatch an already-constructed event at a WS
/// (`dispatchEvent`): the same listener walk as
/// `dispatch_ws_event`, but over the caller's `EventState`.
/// Returns `false` when the event was cancelable and its default
/// was prevented (`dispatchEvent` semantics).
fn dispatch_ws_event_state(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    ws_obj: &JsObject,
    ws_state: &Rc<RefCell<WsState>>,
    event_state: &Rc<RefCell<EventState>>,
    event_obj: &JsObject,
) -> bool {
    let id = ws_state.borrow().id;
    {
        let mut borrowed = event_state.borrow_mut();
        borrowed.target_ws_id = Some(id);
        borrowed.current_target_ws_id = Some(id);
        borrowed.begin_target_dispatch();
    }
    let event_type = event_state.borrow().event_type.clone();
    let entries: Vec<ListenerEntry> = ws_state
        .borrow()
        .listeners
        .get(&event_type)
        .cloned()
        .unwrap_or_default();
    let this = BoaValue::from(ws_obj.clone());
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
        if let Some(list) = ws_state.borrow_mut().listeners.get_mut(&event_type) {
            list.retain(|e| !once_fired.contains(&e.ref_id));
        }
        for id in &once_fired {
            delete_from_refs(state, &format!("__cb_{id}"), ctx);
        }
    }
    let mut borrowed = event_state.borrow_mut();
    borrowed.current_target_ws_id = None;
    borrowed.end_target_dispatch();
    !(borrowed.cancelable && borrowed.default_prevented)
}

/// Set (or clear) an `on*` handler: the handler is an entry in
/// the same listener map as `addEventListener` (the
/// `window.onpopstate` pattern), so it fires in registration
/// order with them; setting it replaces the previous one, and
/// setting `null` / a non-function clears it. The getter returns
/// the callback or `null`.
fn set_ws_on_handler(
    ws_state: &Rc<RefCell<WsState>>,
    state: &Rc<RefCell<HostState>>,
    event_type: &str,
    value: &BoaValue,
    ctx: &mut Context,
) {
    let old = ws_state.borrow_mut().on_handlers.remove(event_type);
    if let Some(ref_id) = old {
        if let Some(list) = ws_state.borrow_mut().listeners.get_mut(event_type) {
            list.retain(|e| e.ref_id != ref_id);
        }
        delete_from_refs(state, &format!("__cb_{ref_id}"), ctx);
    }
    let Some(obj) = value.as_object() else {
        return;
    };
    if boa_engine::object::builtins::JsFunction::from_object(obj.clone()).is_none() {
        return;
    }
    let ref_id = crate::bindings::next_ref_id(state);
    store_in_refs(
        state,
        &format!("__cb_{ref_id}"),
        BoaValue::from(obj.clone()),
        ctx,
    );
    ws_state
        .borrow_mut()
        .on_handlers
        .insert(event_type.to_string(), ref_id);
    ws_state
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

/// Run one inbound message to completion (the delivery job's
/// body). The transition is applied first, then the event
/// dispatches — a listener reading `readyState` sees the new
/// state, like XHR's `xhr_transition`. Never returns `Err` — a
/// throwing listener is recorded as a script error inside
/// `dispatch_ws_event`, and the job must not bail and starve
/// later jobs.
fn deliver_ws_inbound(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    ws_state: &Rc<RefCell<WsState>>,
    msg: WsInbound,
) {
    let Some(ws_obj) = get_from_refs(state, &format!("__ws_{}", ws_state.borrow().id), ctx)
        .and_then(|v| v.as_object())
    else {
        return;
    };
    match msg {
        WsInbound::Opened { protocol } => {
            // `close()` while CONNECTING moves the state to
            // CLOSING first: the socket was closed before it
            // opened, so there is NO `open` event — the
            // `Closed` job that follows fires `close` instead
            // (spec: fail the connection).
            let closing = ws_state.borrow().ready_state == 2;
            if closing {
                return;
            }
            if ws_state.borrow().ready_state != 0 {
                return;
            }
            {
                let mut s = ws_state.borrow_mut();
                s.ready_state = 1;
                s.protocol = protocol;
            }
            dispatch_ws_event(ctx, state, &ws_obj, ws_state, "open", &[]);
        }
        WsInbound::Text(text) => {
            if ws_state.borrow().ready_state != 1 {
                return;
            }
            let data = js_str(&text);
            dispatch_ws_event(ctx, state, &ws_obj, ws_state, "message", &[("data", data)]);
        }
        WsInbound::Binary(bytes) => {
            if ws_state.borrow().ready_state != 1 {
                return;
            }
            // Shape per `binaryType` AT DELIVERY TIME (spec):
            // switching it between frames changes the next
            // delivery. A construction failure (Blob proto not
            // installed — cannot happen in a page realm) drops
            // the frame rather than panicking the job.
            let data = if ws_state.borrow().binary_type == "arraybuffer" {
                make_array_buffer(&bytes, ctx).ok()
            } else {
                make_blob_object(Rc::new(bytes), String::new(), ctx, state)
                    .ok()
                    .map(BoaValue::from)
            };
            let Some(data) = data else {
                return;
            };
            dispatch_ws_event(ctx, state, &ws_obj, ws_state, "message", &[("data", data)]);
        }
        WsInbound::Closed {
            code,
            reason,
            was_clean,
        } => {
            if ws_state.borrow().ready_state == 3 {
                return;
            }
            {
                let mut s = ws_state.borrow_mut();
                s.ready_state = 3;
                s.outbound = None;
                s.inbound = None;
            }
            let extra = [
                ("code", BoaValue::from(f64::from(code))),
                ("reason", js_str(&reason)),
                ("wasClean", js_bool(was_clean)),
            ];
            dispatch_ws_event(ctx, state, &ws_obj, ws_state, "close", &extra);
        }
        WsInbound::Failed(_) => {
            if ws_state.borrow().ready_state == 3 {
                return;
            }
            {
                let mut s = ws_state.borrow_mut();
                s.ready_state = 3;
                s.outbound = None;
                s.inbound = None;
            }
            // Handshake / transport failure: `error` THEN
            // `close` (spec order), `close` with code 1006
            // (abnormal closure), not clean.
            dispatch_ws_event(ctx, state, &ws_obj, ws_state, "error", &[]);
            let extra = [
                ("code", BoaValue::from(1006.0)),
                ("reason", js_str("")),
                ("wasClean", js_bool(false)),
            ];
            dispatch_ws_event(ctx, state, &ws_obj, ws_state, "close", &extra);
        }
    }
}

/// Enqueue the delivery job for one inbound message (the same
/// vehicle `queueMicrotask` / the XHR delivery use:
/// `GenericJob` — `NativeJob` has no `Into<Job>` conversion in
/// Boa 0.22). The job never returns `Err`.
fn schedule_ws_delivery(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    ws_state: &Rc<RefCell<WsState>>,
    msg: WsInbound,
) {
    let state2 = state.clone();
    let ws_state2 = ws_state.clone();
    let realm = ctx.realm().clone();
    ctx.enqueue_job(
        boa_engine::job::GenericJob::new(
            move |ctx: &mut Context| {
                deliver_ws_inbound(ctx, &state2, &ws_state2, msg);
                state2.borrow_mut().host_jobs_run += 1;
                Ok(BoaValue::undefined())
            },
            realm,
        )
        .into(),
    );
}

/// M250: disconnect every live socket (offline emulation
/// going on): fail each CONNECTING/OPEN connection —
/// `error` then `close` 1006 via the normal delivery job,
/// outbound closed so the thread exits. Already-closing
/// sockets finish their own handshake.
pub(crate) fn disconnect_all_ws(ctx: &mut Context, state: &Rc<RefCell<HostState>>) {
    let live: Vec<Rc<RefCell<WsState>>> = state
        .borrow()
        .ws_poll
        .iter()
        .filter_map(|w| w.upgrade())
        .collect();
    for ws_state in live {
        let should_fail = {
            let mut s = ws_state.borrow_mut();
            if s.ready_state > 1 {
                false
            } else {
                if let Some(outbound) = s.outbound.take() {
                    let _ = outbound.try_send(WsOutbound::Close(None));
                }
                s.pending_outbound.clear();
                true
            }
        };
        if should_fail {
            schedule_ws_delivery(
                ctx,
                state,
                &ws_state,
                WsInbound::Failed("offline".to_string()),
            );
        }
    }
}

/// Poll every live socket's inbound channel (called from
/// `BoaRuntime::tick`, the M32 pump — driven by the shared
/// `EngineActor` loop on every 10 ms `recv_timeout`, so idle
/// pages receive messages with no new navigation). Each pending
/// message is enqueued as a delivery job; the jobs run on
/// `drain_jobs` at the end of the same tick. Never blocks:
/// `try_recv` only. Dead weak refs (collected JS objects) are
/// pruned from the registry.
pub(crate) fn poll_ws_inbound(ctx: &mut Context, state: &Rc<RefCell<HostState>>) {
    let live: Vec<Rc<RefCell<WsState>>> = {
        let mut borrowed = state.borrow_mut();
        let mut kept: Vec<Weak<RefCell<WsState>>> = Vec::new();
        let mut live: Vec<Rc<RefCell<WsState>>> = Vec::new();
        for weak in borrowed.ws_poll.drain(..) {
            if let Some(rc) = weak.upgrade() {
                kept.push(weak);
                live.push(rc);
            }
        }
        borrowed.ws_poll = kept;
        live
    };
    if live.is_empty() {
        return;
    }
    for ws_state in live {
        // M220: drain the bounded-channel overflow queue.
        {
            let mut s = ws_state.borrow_mut();
            if let Some(outbound) = s.outbound.clone() {
                while let Some(msg) = s.pending_outbound.pop_front() {
                    match outbound.try_send(msg) {
                        Ok(()) => {}
                        Err(WsTrySendError::Full(msg)) => {
                            s.pending_outbound.push_front(msg);
                            break;
                        }
                        Err(WsTrySendError::Closed(_)) => {
                            s.pending_outbound.clear();
                            break;
                        }
                    }
                }
            }
        }
        loop {
            let msg = {
                let mut s = ws_state.borrow_mut();
                match s.inbound.as_mut() {
                    Some(rx) => match rx.try_recv() {
                        Ok(msg) => Some(msg),
                        Err(_) => None,
                    },
                    None => None,
                }
            };
            let Some(msg) = msg else {
                break;
            };
            schedule_ws_delivery(ctx, state, &ws_state, msg);
        }
    }
}

/// Parse the `protocols` constructor argument: absent / `null` /
/// `undefined` → `[]`; a string → that one protocol; an array →
/// each element converted to string (WebIDL
/// `sequence<DOMString>`). Anything else → `TypeError`.
/// Duplicate or invalid tokens are rejected by the caller
/// (spec: `SyntaxError`).
fn parse_protocols(args: &[BoaValue], ctx: &mut Context) -> Result<Vec<String>, BoaError> {
    let Some(value) = args.get(1) else {
        return Ok(Vec::new());
    };
    if value.is_undefined() || value.is_null() {
        return Ok(Vec::new());
    }
    if value.is_string() {
        return Ok(vec![value.to_string(ctx)?.to_std_string_lossy()]);
    }
    let Some(obj) = value.as_object() else {
        return Err(type_error(
            "WebSocket protocols must be a string or an array of strings",
        ));
    };
    if !obj.is_array() {
        return Err(type_error(
            "WebSocket protocols must be a string or an array of strings",
        ));
    }
    let len = obj
        .get(js_string!("length"), ctx)?
        .as_number()
        .unwrap_or(0.0)
        .max(0.0) as usize;
    let mut out = Vec::new();
    for i in 0..len {
        let item = obj.get(i, ctx)?;
        out.push(item.to_string(ctx)?.to_std_string_lossy());
    }
    Ok(out)
}

/// The `WebSocket` prototype: methods, accessors, `on*`
/// handlers, and the readyState constants (also defined on the
/// constructor itself, per spec — both spellings work).
fn build_ws_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = JsObject::with_object_proto(ctx.intrinsics());

    set_method(&proto, ctx, state, "send", 1, |this, args, _state, ctx| {
        let ws_state = this_ws(this)?;
        let Some(data) = args.first() else {
            return Err(type_error("WebSocket.send requires an argument"));
        };
        // Spec overloads: DOMString / Blob / ArrayBuffer /
        // ArrayBufferView (typed arrays + DataView, view window
        // respected). Anything else keeps the honest TypeError
        // (no string coercion — `send(42)` threw in M82 too).
        let (msg, len) = if data.is_string() {
            let text = data.to_string(ctx)?.to_std_string_lossy();
            let len = text.len() as u64;
            (WsOutbound::Text(text), len)
        } else if let Some(blob) = blob_of(data) {
            let bytes = blob.bytes.as_ref().clone();
            let len = bytes.len() as u64;
            (WsOutbound::Binary(bytes), len)
        } else if let Some(bytes) =
            array_buffer_bytes(data).or_else(|| typed_array_bytes(data, ctx))
        {
            let len = bytes.len() as u64;
            (WsOutbound::Binary(bytes), len)
        } else {
            return Err(type_error(
                "WebSocket.send: argument must be a string, Blob, ArrayBuffer, or ArrayBufferView",
            ));
        };
        let (ready, outbound, buffered) = {
            let s = ws_state.borrow();
            (s.ready_state, s.outbound.clone(), s.buffered.clone())
        };
        if ready != 1 {
            return Err(invalid_state(ctx,
                "WebSocket.send: connection is not open",
            ));
        }
        let Some(outbound) = outbound else {
            return Err(invalid_state(ctx,
                "WebSocket.send: connection is not open",
            ));
        };
        // Count before enqueue so a synchronous
        // `bufferedAmount` read after `send()` includes this
        // payload; the thread subtracts once written. The
        // thread is gone only if a terminal message is already
        // queued (the state flips to CLOSED at the next tick);
        // a failed send is the same observable state — and the
        // count comes back off.
        buffered.fetch_add(len, std::sync::atomic::Ordering::SeqCst);
        // M220: bounded channel — a full channel queues in the
        // binding (drained on tick), it does not drop or block.
        let send_result = {
            let mut s = ws_state.borrow_mut();
            if s.pending_outbound.is_empty() {
                match outbound.try_send(msg) {
                    Ok(()) => Ok(()),
                    Err(WsTrySendError::Full(msg)) => {
                        s.pending_outbound.push_back(msg);
                        Ok(())
                    }
                    Err(WsTrySendError::Closed(_)) => Err(()),
                }
            } else {
                s.pending_outbound.push_back(msg);
                Ok(())
            }
        };
        if send_result.is_err() {
            let _ = buffered.try_update(
                std::sync::atomic::Ordering::SeqCst,
                std::sync::atomic::Ordering::SeqCst,
                |v| Some(v.saturating_sub(len)),
            );
            return Err(invalid_state(ctx,
                "WebSocket.send: connection is not open",
            ));
        }
        Ok(BoaValue::undefined())
    });

    set_method(&proto, ctx, state, "close", 2, |this, args, _state, ctx| {
        let (ws_obj, ws_state) = this_ws_obj(this)?;
        let _ = ws_obj;
        // `code`: absent / `undefined` → 1000. Anything else is
        // WebIDL-unsigned-short-converted; the range check below
        // is the spec's (1000 or 3000–4999, else
        // `InvalidAccessError`).
        let code: u16 = match args.first() {
            None => 1000,
            Some(v) if v.is_undefined() => 1000,
            Some(v) => {
                let n = v.as_number().unwrap_or(f64::NAN);
                if !n.is_finite() || n < 0.0 || n > 65535.0 {
                    return Err(invalid_access(ctx, format!(
                        "WebSocket.close: {n} is not a valid close code"
                    )));
                }
                n as u16
            }
        };
        if code != 1000 && !(3000..=4999).contains(&code) {
            return Err(invalid_access(ctx, format!(
                "WebSocket.close: {code} is not a valid close code"
            )));
        }
        let reason: String = match args.get(1) {
            None => String::new(),
            Some(v) if v.is_undefined() => String::new(),
            Some(v) => v
                .to_string(ctx)
                .map(|s| s.to_std_string_lossy())
                .unwrap_or_default(),
        };
        if reason.len() > 123 {
            return Err(syntax_error(
                "WebSocket.close: reason must be at most 123 UTF-8 bytes",
            ));
        }
        let (ready, outbound) = {
            let s = ws_state.borrow();
            (s.ready_state, s.outbound.clone())
        };
        // Spec: CLOSING / CLOSED → no-op. CONNECTING / OPEN →
        // CLOSING + the close frame (the thread answers with
        // the peer's close, or 1006 on a bare TCP close).
        if ready == 2 || ready == 3 {
            return Ok(BoaValue::undefined());
        }
        ws_state.borrow_mut().ready_state = 2;
        if let Some(outbound) = outbound {
            let msg = WsOutbound::Close(Some((code, reason)));
            let mut s = ws_state.borrow_mut();
            if s.pending_outbound.is_empty() {
                if let Err(WsTrySendError::Full(msg)) =
                    outbound.try_send(msg)
                {
                    s.pending_outbound.push_back(msg);
                }
            } else {
                s.pending_outbound.push_back(msg);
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
            let ws_state = this_ws(this)?;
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
            let existing: Vec<ListenerEntry> = ws_state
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
            let ref_id = crate::bindings::next_ref_id(state);
            store_in_refs(
                state,
                &format!("__cb_{ref_id}"),
                BoaValue::from(callback),
                ctx,
            );
            ws_state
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
            let ws_state = this_ws(this)?;
            let event_type = arg_string(args, 0, ctx)?;
            let Some(callback) = args.get(1).and_then(|v| v.as_object()) else {
                return Ok(BoaValue::undefined());
            };
            let (capture, _once, _passive, _abort_signal) = parse_listener_options(args.get(2), ctx)?;
            let candidates: Vec<ListenerEntry> = ws_state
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
                if let Some(entries) = ws_state.borrow_mut().listeners.get_mut(&event_type) {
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
            let (ws_obj, ws_state) = this_ws_obj(this)?;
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
            let result = dispatch_ws_event_state(
                ctx,
                state,
                &ws_obj,
                &ws_state,
                &event_state,
                &event_obj,
            );
            Ok(js_bool(result))
        },
    );

    // --- Accessors -------------------------------------------------
    let get = native_fn(ctx, "get readyState", 0, state, |this, _args, _state, _ctx| {
        let ws_state = this_ws(this)?;
        let s = ws_state.borrow();
        Ok(BoaValue::from(f64::from(s.ready_state)))
    });
    define_accessor(&proto, "readyState", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get url", 0, state, |this, _args, _state, _ctx| {
        let ws_state = this_ws(this)?;
        let s = ws_state.borrow();
        Ok(js_str(&s.url))
    });
    define_accessor(&proto, "url", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get protocol", 0, state, |this, _args, _state, _ctx| {
        let ws_state = this_ws(this)?;
        let s = ws_state.borrow();
        Ok(js_str(&s.protocol))
    });
    define_accessor(&proto, "protocol", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get extensions", 0, state, |this, _args, _state, _ctx| {
        let _ = this_ws(this)?;
        // Tier 1 negotiates no extensions (`permessage-deflate`
        // is NOT negotiated — stated, not silent).
        Ok(js_str(""))
    });
    define_accessor(&proto, "extensions", Some(get), None, ctx)?;

    let get = native_fn(
        ctx,
        "get bufferedAmount",
        0,
        state,
        |this, _args, _state, _ctx| {
            let ws_state = this_ws(this)?;
            // Bytes queued but not yet written to the socket
            // (M178 shared counter; text and binary alike).
            let n = ws_state
                .borrow()
                .buffered
                .load(std::sync::atomic::Ordering::SeqCst);
            Ok(BoaValue::from(n as f64))
        },
    );
    define_accessor(&proto, "bufferedAmount", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get binaryType", 0, state, |this, _args, _state, _ctx| {
        let ws_state = this_ws(this)?;
        let s = ws_state.borrow();
        Ok(js_str(&s.binary_type))
    });
    let set = native_fn(ctx, "set binaryType", 1, state, |this, args, _state, ctx| {
        let ws_state = this_ws(this)?;
        let value = arg_string(args, 0, ctx)?;
        // WebIDL enum assignment: an invalid value is IGNORED,
        // not an error (spec; M82 threw — fixed in M178, no
        // gate pinned the throw).
        if value == "blob" || value == "arraybuffer" {
            ws_state.borrow_mut().binary_type = value;
        }
        Ok(BoaValue::undefined())
    });
    define_accessor(&proto, "binaryType", Some(get), Some(set), ctx)?;

    // `on*` handler properties.
    for (prop, event_type) in [
        ("onopen", "open"),
        ("onmessage", "message"),
        ("onerror", "error"),
        ("onclose", "close"),
    ] {
        define_ws_on_handler(&proto, ctx, state, prop, event_type)?;
    }

    // ReadyState constants on the prototype (so `ws.CONNECTING`
    // works) — and again on the constructor below.
    for (name, value) in WS_CONSTANTS {
        define_data(
            &proto,
            name,
            BoaValue::from(f64::from(value)),
            true,
            true,
            true,
            ctx,
        )?;
    }
    Ok(proto)
}

/// One `on*` handler property pair (`onopen`, …).
fn define_ws_on_handler(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    prop: &str,
    event_type: &str,
) -> Result<(), JsError> {
    let event_type_owned = event_type.to_string();
    let get = native_fn(ctx, &format!("get {prop}"), 0, state, move |this, _args, state, ctx| {
        let ws_state = this_ws(this)?;
        let handler = ws_state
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
            let ws_state = this_ws(this)?;
            let value = args.first().cloned().unwrap_or(BoaValue::undefined());
            set_ws_on_handler(&ws_state, state, &event_type_owned, &value, ctx);
            Ok(BoaValue::undefined())
        },
    );
    define_accessor(proto, prop, Some(get), Some(set), ctx)
}

/// M203 A200-H8: live WebSockets per realm (each owns a
/// thread). Far above real pages (Chrome allows ~255 per
/// renderer), far below thread exhaustion.
const MAX_LIVE_WEBSOCKETS: usize = 128;

/// ReadyState constants: `WebSocket.CONNECTING` and
/// `ws.CONNECTING` (spec has both).
const WS_CONSTANTS: [(&str, u8); 4] = [
    ("CONNECTING", 0),
    ("OPEN", 1),
    ("CLOSING", 2),
    ("CLOSED", 3),
];

/// The `WebSocket` constructor function: `new WebSocket(url[,
/// protocols])` returns a fresh object carrying `WsData` + the
/// WS prototype, spawns the background thread, and returns
/// immediately with `readyState` CONNECTING. (A constructor that
/// returns an object uses that object, per spec — the `URL`
/// constructor pattern.)
fn build_ws_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsFunction, JsError> {
    let proto = build_ws_proto(ctx, state)?;
    store_in_refs(state, "__ws_proto", BoaValue::from(proto.clone()), ctx);

    let native = make_native(state, |_this, args, state, ctx| {
        let Some(url_arg) = args.first() else {
            return Err(type_error("WebSocket constructor requires a URL"));
        };
        if url_arg.is_undefined() || url_arg.is_null() {
            return Err(type_error("WebSocket constructor requires a URL"));
        }
        let url_raw = url_arg.to_string(ctx)?.to_std_string_lossy();
        let Some(resolved) = resolve_url_input(&url_raw, None, state) else {
            return Err(syntax_error("WebSocket: URL cannot be resolved"));
        };
        // Only `ws:` / `wss:` may be used (spec) — a resolved
        // `http:` URL is a `SyntaxError`, not a connection
        // attempt.
        if resolved.scheme != "ws" && resolved.scheme != "wss" {
            return Err(syntax_error(format!(
                "WebSocket: '{}' is not a ws: or wss: URL",
                resolved.scheme
            )));
        }
        let protocols = parse_protocols(args, ctx)?;
        // Duplicate / invalid tokens → `SyntaxError` (spec).
        let mut seen = std::collections::HashSet::new();
        for protocol in &protocols {
            if !is_valid_token(protocol) {
                return Err(syntax_error(format!(
                    "WebSocket: '{protocol}' is not a valid subprotocol"
                )));
            }
            if !seen.insert(protocol.clone()) {
                return Err(syntax_error(format!(
                    "WebSocket: duplicate subprotocol '{protocol}'"
                )));
            }
        }
        // M202: HSTS ws: -> wss: and CSP
        // upgrade-insecure-requests ws: -> wss:, applied
        // BEFORE the mixed-content / connect-src checks
        // (an upgraded socket is not mixed content).
        let mut resolved = resolved;
        if resolved.scheme == "ws" {
            let (uir, hsts_hook) = {
                let shared = state.borrow().shared.clone();
                let shared = shared.borrow();
                (
                    shared.policy.upgrade_insecure_requests(),
                    shared.hsts_hook.clone(),
                )
            };
            if uir || hsts_hook.is_some_and(|hook| hook(&resolved.host)) {
                if let Some(up) = veyra_core::upgraded_url(&resolved.to_display()) {
                    if let Ok(parsed) = parse_url(&up) {
                        resolved = parsed;
                    }
                }
            }
        }
        // M201 H4/H10 + M202: mixed content (https document
        // -> ws:) and Private Network Access (initiator
        // less private than the literal target) throw a
        // SYNCHRONOUS SecurityError from the constructor,
        // before any socket opens. (Browsers return the
        // object and fail async for mixed content; the sync
        // throw is Veyra's documented deviation, pinned by
        // gate check 16 — a page can catch it, nothing
        // connects.) A loopback target is potentially
        // trustworthy, so https -> ws://127.0.0.1 is NOT
        // mixed content (local dev); PNA below still guards
        // a public document reaching it. A hostname target
        // whose DNS answers private (rebinding) cannot be
        // judged synchronously without blocking the JS
        // thread on DNS — the socket thread resolves,
        // validates and pins, and refuses async there.
        let mut pna_ctx: Option<WsPnaContext> = None;
        if let Some(doc_url) = state.borrow().shared.borrow().document_url.clone() {
            if let Ok(doc) = parse_url(&doc_url) {
                let target_loopback = veyra_net::address_space_of_host(&resolved.host)
                    == Some(veyra_net::AddressSpace::Loopback);
                if doc.scheme == "https" && resolved.scheme == "ws" && !target_loopback {
                    return Err(throw_dom_exception(
                        ctx,
                        "SecurityError",
                        "WebSocket: mixed content blocked (https document, ws: target)",
                    ));
                }
                if !state
                    .borrow()
                    .shared
                    .borrow()
                    .policy
                    .allows_url("connect-src", &doc_url, &resolved.to_display())
                {
                    return Err(throw_dom_exception(
                        ctx,
                        "SecurityError",
                        "WebSocket: blocked by Content Security Policy",
                    ));
                }
                if !doc.host.is_empty() {
                    // Initiator hostname = assumed public
                    // (same rule as HTTP PNA).
                    let initiator_space =
                        veyra_net::address_space_of_host(&doc.host)
                            .unwrap_or(veyra_net::AddressSpace::Public);
                    if let Some(target_space) =
                        veyra_net::address_space_of_host(&resolved.host)
                    {
                        if target_space > initiator_space
                            && !doc.host.eq_ignore_ascii_case(&resolved.host)
                        {
                            return Err(throw_dom_exception(
                                ctx,
                                "SecurityError",
                                "WebSocket: private network access blocked",
                            ));
                        }
                    }
                    pna_ctx = Some(WsPnaContext {
                        space: initiator_space,
                        host: doc.host.clone(),
                    });
                }
            }
        }
        // M203 A200-H8: cap live sockets per realm — each
        // one owns a background thread + runtime, so a
        // constructor loop is a thread-exhaustion vector.
        // Dead/closed entries are pruned before counting;
        // beyond the cap the constructor throws honestly
        // instead of spawning.
        {
            let mut borrowed = state.borrow_mut();
            borrowed.ws_poll.retain(|weak| {
                weak.upgrade()
                    .is_some_and(|ws| ws.borrow().ready_state != 3)
            });
            if borrowed.ws_poll.len() >= MAX_LIVE_WEBSOCKETS {
                return Err(throw_dom_exception(
                    ctx,
                    "QuotaExceededError",
                    "WebSocket: too many live WebSocket connections",
                ));
            }
        }
        let origin = document_origin(state);
        // M220 A200-M7: handshake cookies from the host hook.
        let cookie = {
            let shared = state.borrow().shared.clone();
            let (hook, doc_url) = {
                let borrowed = shared.borrow();
                (borrowed.ws_cookie_hook.clone(), borrowed.document_url.clone())
            };
            hook.and_then(|h| h(&resolved.to_display(), doc_url.as_deref()))
        };
        let (outbound, inbound, buffered) = spawn_ws(
            &resolved.to_display(),
            &protocols,
            origin.as_deref(),
            pna_ctx,
            cookie,
        );
        let id = crate::bindings::next_ref_id(state);
        let ws_state = Rc::new(RefCell::new(WsState {
            id,
            ready_state: 0,
            url: resolved.to_display(),
            protocol: String::new(),
            binary_type: "blob".to_string(),
            listeners: std::collections::HashMap::new(),
            on_handlers: std::collections::HashMap::new(),
            outbound: Some(outbound),
            pending_outbound: std::collections::VecDeque::new(),
            inbound: Some(inbound),
            buffered,
        }));
        // Register the weak handle for the tick poll — the
        // registry never keeps the instance alive.
        state
            .borrow_mut()
            .ws_poll
            .push(Rc::downgrade(&ws_state));
        let proto = match get_from_refs(state, "__ws_proto", ctx).and_then(|v| v.as_object()) {
            Some(proto) => proto,
            None => {
                return Err(type_error("WebSocket prototype not installed"));
            }
        };
        let obj =
            ObjectInitializer::with_native_data_and_proto(WsData { state: ws_state }, proto, ctx)
                .build();
        store_in_refs(
            state,
            &format!("__ws_{id}"),
            BoaValue::from(obj.clone()),
            ctx,
        );
        Ok(BoaValue::from(obj))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("WebSocket")
        .length(1)
        .constructor(true)
        .build();
    // Point `WebSocket.prototype` at the methods object (and
    // its `constructor` back at the constructor), and define the
    // readyState constants on the constructor itself. A failed set
    // is ignored: instances still carry the right prototype; only
    // the `WebSocket.prototype.*` spelling would miss.
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let _ = ctor_obj.set(js_string!("prototype"), proto.clone(), false, ctx);
        for (name, value) in WS_CONSTANTS {
            let _ = define_data(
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

/// Install the `WebSocket` global (called from
/// `install_globals`, next to the `XMLHttpRequest` constructor).
pub(crate) fn install_web_socket(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let ctor = build_ws_constructor(ctx, state)?;
    ctx.global_object()
        .set(js_string!("WebSocket"), ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    Ok(())
}
