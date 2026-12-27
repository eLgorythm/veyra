//! `EventSource` (M254, audit M247 queue #4 remainder) —
//! Server-Sent Events Tier 1, window + worker.
//!
//! Shape mirrors WebSocket M82: one background thread per
//! connection in `veyra-net` (`sse_client::spawn_sse`), a
//! bounded inbound channel polled from `BoaRuntime::tick`,
//! one `GenericJob` per inbound message, no event fires
//! synchronously. Reconnect lives on the connection thread
//! (retry delay + `Last-Event-ID` via shared control), so an
//! idle page reconnects with no engine-thread timer — the
//! plan's stop clause, gate-proven.
//!
//! Spec validation is here: 204 / non-200 / non-
//! `text/event-stream` / CORS failure fail the connection
//! permanently (error + CLOSED, no reconnect — HTML spec;
//! the plan draft said retry for non-200, corrected to
//! spec). Transport drops/EOF are error + CONNECTING +
//! thread-side reconnect. `close()` is CLOSED with no
//! further events. Offline emulation (M250) aborts the
//! stream and holds reconnect until online.
//!
//! Install is a lazy accessor (M253 streams pattern): realm
//! install pays one getter, known-fast pin untouched.
//!
//! Honest remainders: cookie header is decided at
//! construction and reused on reconnect (jar not
//! re-evaluated per reconnect); hostname-rebinding PNA
//! pinning not done (literal-target check only, WS shape);
//! bfcache eligibility with an open stream unchanged.

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::atomic::Ordering;
use std::sync::mpsc as std_mpsc;

use boa_engine::object::builtins::{JsArray, JsFunction};
use boa_engine::object::{FunctionObjectBuilder, ObjectInitializer};
use boa_engine::{js_string, Context, JsData, JsError as BoaError, JsObject, JsValue as BoaValue};
use boa_gc::{custom_trace, Finalize, Trace};
use veyra_core::parse_url;
use veyra_net::sse_client::{spawn_sse, SseControl, SseInbound};

use crate::bindings::{
    arg_string, call_listener_callback, define_accessor, define_accessor_full, define_data,
    delete_from_refs, get_from_refs, js_bool, js_str, make_native, native_fn,
    parse_listener_options, resolve_url_input, set_method, store_in_refs, syntax_error,
    this_event_state, throw_dom_exception, type_error, wrap_event, wrap_event_with_proto,
    EventState,
};
use crate::runtime::{boa_error_to_js, HostState, JsError, ListenerEntry};

// ---------------------------------------------------------------- parser

/// One dispatched SSE event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SseEvent {
    pub event_type: String,
    pub data: String,
    pub last_event_id: String,
}

/// Pure incremental `text/event-stream` parser (HTML spec
/// §9.2.6): UTF-8 decode with incomplete-tail holdback, BOM
/// stripped once, CR/LF/CRLF lines, `data`/`event`/`id`/
/// `retry` fields, comments ignored, dispatch on blank line
/// only when the data buffer is non-empty. `last_event_id`
/// and `retry_ms` persist across reconnects (the parser
/// lives in the instance state, not the connection).
#[derive(Debug, Default)]
pub(crate) struct SseParser {
    pending_bytes: Vec<u8>,
    bom_checked: bool,
    line: String,
    /// A trailing CR held back: it may be half of a CRLF
    /// split across chunks.
    held_cr: bool,
    data_buf: String,
    event_type_buf: String,
    pub last_event_id: String,
    pub retry_ms: Option<u64>,
}

impl SseParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed one chunk; returns events dispatched by it.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<SseEvent> {
        self.pending_bytes.extend_from_slice(bytes);
        let text = self.decode_pending();
        let mut events = Vec::new();
        for ch in text.chars() {
            if self.held_cr {
                self.held_cr = false;
                self.end_line(&mut events);
                if ch == '\n' {
                    continue;
                }
            }
            match ch {
                '\r' => self.held_cr = true,
                '\n' => self.end_line(&mut events),
                _ => self.line.push(ch),
            }
        }
        events
    }

    fn decode_pending(&mut self) -> String {
        let mut out = String::new();
        loop {
            match std::str::from_utf8(&self.pending_bytes) {
                Ok(s) => {
                    out.push_str(s);
                    self.pending_bytes.clear();
                    break;
                }
                Err(e) => {
                    let valid = e.valid_up_to();
                    if valid > 0 {
                        out.push_str(
                            std::str::from_utf8(&self.pending_bytes[..valid])
                                .expect("valid_up_to prefix is UTF-8"),
                        );
                        self.pending_bytes.drain(..valid);
                        continue;
                    }
                    match e.error_len() {
                        // Incomplete sequence at the tail: hold
                        // it for the next chunk.
                        None => break,
                        // Invalid byte(s): replacement char,
                        // spec UTF-8 decode error handling.
                        Some(n) => {
                            out.push('\u{fffd}');
                            self.pending_bytes.drain(..n);
                        }
                    }
                }
            }
        }
        if !self.bom_checked {
            if let Some(rest) = out.strip_prefix('\u{feff}') {
                let rest = rest.to_string();
                self.bom_checked = true;
                return rest;
            }
            if !out.is_empty() {
                self.bom_checked = true;
            }
        }
        out
    }

    fn end_line(&mut self, events: &mut Vec<SseEvent>) {
        let line = std::mem::take(&mut self.line);
        if line.is_empty() {
            self.dispatch(events);
            return;
        }
        if line.starts_with(':') {
            return; // comment
        }
        let (field, value) = match line.split_once(':') {
            Some((f, v)) => (f, v.strip_prefix(' ').unwrap_or(v)),
            None => (line.as_str(), ""),
        };
        match field {
            "data" => {
                self.data_buf.push_str(value);
                self.data_buf.push('\n');
            }
            "event" => self.event_type_buf = value.to_string(),
            "id" => {
                if !value.contains('\0') {
                    self.last_event_id = value.to_string();
                }
            }
            "retry" => {
                if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) {
                    if let Ok(n) = value.parse::<u64>() {
                        self.retry_ms = Some(n);
                    }
                }
            }
            _ => {} // unknown field ignored (spec)
        }
    }

    fn dispatch(&mut self, events: &mut Vec<SseEvent>) {
        if self.data_buf.is_empty() {
            self.event_type_buf.clear();
            return;
        }
        let mut data = std::mem::take(&mut self.data_buf);
        if data.ends_with('\n') {
            data.pop();
        }
        let event_type = if self.event_type_buf.is_empty() {
            "message".to_string()
        } else {
            std::mem::take(&mut self.event_type_buf)
        };
        self.event_type_buf.clear();
        events.push(SseEvent {
            event_type,
            data,
            last_event_id: self.last_event_id.clone(),
        });
    }
}

// ---------------------------------------------------------------- state

pub(crate) struct EsState {
    pub id: u64,
    /// 0 CONNECTING, 1 OPEN, 2 CLOSED.
    pub ready_state: u8,
    pub url: String,
    pub with_credentials: bool,
    pub listeners: std::collections::HashMap<String, Vec<ListenerEntry>>,
    pub on_handlers: std::collections::HashMap<String, u64>,
    pub inbound: Option<std_mpsc::Receiver<SseInbound>>,
    pub control: std::sync::Arc<SseControl>,
    pub parser: SseParser,
    /// Serialized origin of the final response URL, for
    /// MessageEvent.origin (set on each successful open).
    pub event_origin: String,
    /// Document URL at construction (CORS check per open).
    pub doc_url: Option<String>,
}

impl Drop for EsState {
    fn drop(&mut self) {
        // Realm teardown / collection: stop the thread.
        self.control.closed.store(true, Ordering::SeqCst);
    }
}

pub(crate) struct EsData {
    pub state: Rc<RefCell<EsState>>,
}

impl std::fmt::Debug for EsData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EsData").finish_non_exhaustive()
    }
}

unsafe impl Trace for EsData {
    custom_trace!(this, _mark, {});
}
impl Finalize for EsData {}
impl JsData for EsData {}

fn this_es(this: &BoaValue) -> Result<Rc<RefCell<EsState>>, BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-EventSource object"));
    };
    let Some(data) = obj.downcast_ref::<EsData>() else {
        return Err(type_error("method called on a non-EventSource object"));
    };
    Ok(data.state.clone())
}

fn this_es_obj(this: &BoaValue) -> Result<(JsObject, Rc<RefCell<EsState>>), BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-EventSource object"));
    };
    let state = this_es(this)?;
    Ok((obj, state))
}

// ---------------------------------------------------------------- dispatch

fn dispatch_es_event_state(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    es_obj: &JsObject,
    es_state: &Rc<RefCell<EsState>>,
    event_state: &Rc<RefCell<EventState>>,
    event_obj: &JsObject,
) -> bool {
    let id = es_state.borrow().id;
    {
        let mut borrowed = event_state.borrow_mut();
        borrowed.target_es_id = Some(id);
        borrowed.current_target_es_id = Some(id);
        borrowed.begin_target_dispatch();
    }
    let event_type = event_state.borrow().event_type.clone();
    let entries: Vec<ListenerEntry> = es_state
        .borrow()
        .listeners
        .get(&event_type)
        .cloned()
        .unwrap_or_default();
    let this = BoaValue::from(es_obj.clone());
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
        if let Some(list) = es_state.borrow_mut().listeners.get_mut(&event_type) {
            list.retain(|e| !once_fired.contains(&e.ref_id));
        }
        for id in &once_fired {
            delete_from_refs(state, &format!("__cb_{id}"), ctx);
        }
    }
    let mut borrowed = event_state.borrow_mut();
    borrowed.current_target_es_id = None;
    borrowed.end_target_dispatch();
    !(borrowed.cancelable && borrowed.default_prevented)
}

fn fire_simple(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    es_obj: &JsObject,
    es_state: &Rc<RefCell<EsState>>,
    event_type: &str,
) {
    let event_state = Rc::new(RefCell::new(EventState::new(
        event_type.to_string(),
        false,
        false,
        false,
    )));
    event_state.borrow_mut().is_trusted = true;
    let event_obj = wrap_event(event_state.clone(), ctx, state);
    dispatch_es_event_state(ctx, state, es_obj, es_state, &event_state, &event_obj);
}

fn fire_message(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    es_obj: &JsObject,
    es_state: &Rc<RefCell<EsState>>,
    event: &SseEvent,
) {
    let event_state = Rc::new(RefCell::new(EventState::new(
        event.event_type.clone(),
        false,
        false,
        false,
    )));
    event_state.borrow_mut().is_trusted = true;
    let proto = get_from_refs(state, "__message_event_proto", ctx)
        .and_then(|v| v.as_object())
        .unwrap_or_else(|| JsObject::with_object_proto(ctx.intrinsics()));
    let event_obj = wrap_event_with_proto(event_state.clone(), &proto, ctx);
    let origin = es_state.borrow().event_origin.clone();
    let _ = event_obj.set(js_string!("data"), js_str(&event.data), false, ctx);
    let _ = event_obj.set(js_string!("origin"), js_str(&origin), false, ctx);
    let _ = event_obj.set(js_string!("source"), BoaValue::null(), false, ctx);
    let _ = event_obj.set(
        js_string!("lastEventId"),
        js_str(&event.last_event_id),
        false,
        ctx,
    );
    let _ = event_obj.set(
        js_string!("ports"),
        BoaValue::from(JsArray::from_iter(Vec::<BoaValue>::new(), ctx)),
        false,
        ctx,
    );
    dispatch_es_event_state(ctx, state, es_obj, es_state, &event_state, &event_obj);
}

fn set_on_handler(
    es_state: &Rc<RefCell<EsState>>,
    state: &Rc<RefCell<HostState>>,
    event_type: &str,
    value: &BoaValue,
    ctx: &mut Context,
) {
    let old = es_state.borrow_mut().on_handlers.remove(event_type);
    if let Some(ref_id) = old {
        if let Some(list) = es_state.borrow_mut().listeners.get_mut(event_type) {
            list.retain(|e| e.ref_id != ref_id);
        }
        delete_from_refs(state, &format!("__cb_{ref_id}"), ctx);
    }
    let Some(obj) = value.as_object() else { return };
    if JsFunction::from_object(obj.clone()).is_none() {
        return;
    }
    let ref_id = crate::bindings::next_ref_id(state);
    store_in_refs(state, &format!("__cb_{ref_id}"), BoaValue::from(obj), ctx);
    es_state
        .borrow_mut()
        .on_handlers
        .insert(event_type.to_string(), ref_id);
    es_state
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

// ---------------------------------------------------------------- delivery

fn content_type_essence(headers: &[(String, String)]) -> String {
    headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
        .map(|(_, v)| {
            v.split(';')
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase()
        })
        .unwrap_or_default()
}

fn deliver(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    es_state: &Rc<RefCell<EsState>>,
    msg: SseInbound,
) {
    let Some(es_obj) =
        get_from_refs(state, &format!("__es_{}", es_state.borrow().id), ctx)
            .and_then(|v| v.as_object())
    else {
        return;
    };
    if es_state.borrow().ready_state == 2 {
        return;
    }
    match msg {
        SseInbound::Opened {
            status,
            headers,
            final_url,
            hops,
        } => {
            let (doc_url, with_credentials) = {
                let s = es_state.borrow();
                (s.doc_url.clone(), s.with_credentials)
            };
            let cors_ok = match &doc_url {
                Some(doc) => {
                    let mode = if with_credentials {
                        crate::CredentialsMode::Include
                    } else {
                        crate::CredentialsMode::SameOrigin
                    };
                    crate::cors::cors_check_module_fetch(
                        doc,
                        mode,
                        &hops,
                        &final_url,
                        &headers,
                    )
                    .is_ok()
                }
                None => true,
            };
            let ok = status == 200
                && content_type_essence(&headers) == "text/event-stream"
                && cors_ok;
            if !ok {
                // Permanent failure (spec fail-the-connection):
                // 204, non-200, wrong content-type, CORS.
                {
                    let mut s = es_state.borrow_mut();
                    s.ready_state = 2;
                    s.control.closed.store(true, Ordering::SeqCst);
                    s.inbound = None;
                }
                fire_simple(ctx, state, &es_obj, es_state, "error");
                return;
            }
            {
                let mut s = es_state.borrow_mut();
                s.ready_state = 1;
                s.event_origin = parse_url(&final_url)
                    .map(|u| u.serialize_origin())
                    .unwrap_or_default();
            }
            fire_simple(ctx, state, &es_obj, es_state, "open");
        }
        SseInbound::Chunk(bytes) => {
            if es_state.borrow().ready_state != 1 {
                return;
            }
            let events = {
                let mut s = es_state.borrow_mut();
                let events = s.parser.feed(&bytes);
                if let Some(retry) = s.parser.retry_ms {
                    s.control.retry_ms.store(retry, Ordering::SeqCst);
                }
                if let Ok(mut guard) = s.control.last_event_id.lock() {
                    *guard = s.parser.last_event_id.clone();
                }
                events
            };
            for event in &events {
                if es_state.borrow().ready_state != 1 {
                    break;
                }
                fire_message(ctx, state, &es_obj, es_state, event);
            }
        }
        SseInbound::Dropped(_) => {
            es_state.borrow_mut().ready_state = 0;
            fire_simple(ctx, state, &es_obj, es_state, "error");
        }
    }
}

fn schedule_delivery(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    es_state: &Rc<RefCell<EsState>>,
    msg: SseInbound,
) {
    let state2 = state.clone();
    let es_state2 = es_state.clone();
    let realm = ctx.realm().clone();
    ctx.enqueue_job(
        boa_engine::job::GenericJob::new(
            move |ctx: &mut Context| {
                deliver(ctx, &state2, &es_state2, msg);
                state2.borrow_mut().host_jobs_run += 1;
                Ok(BoaValue::undefined())
            },
            realm,
        )
        .into(),
    );
}

/// Tick poll (WS shape): drain each live instance's channel
/// into delivery jobs; overflow flag becomes error +
/// CONNECTING when the Dropped itself did not fit.
pub(crate) fn poll_sse_inbound(ctx: &mut Context, state: &Rc<RefCell<HostState>>) {
    let live: Vec<Rc<RefCell<EsState>>> = {
        let mut borrowed = state.borrow_mut();
        let mut kept: Vec<Weak<RefCell<EsState>>> = Vec::new();
        let mut live: Vec<Rc<RefCell<EsState>>> = Vec::new();
        for weak in borrowed.es_poll.drain(..) {
            if let Some(rc) = weak.upgrade() {
                kept.push(weak);
                live.push(rc);
            }
        }
        borrowed.es_poll = kept;
        live
    };
    for es_state in live {
        loop {
            let msg = {
                let mut s = es_state.borrow_mut();
                match s.inbound.as_mut() {
                    Some(rx) => rx.try_recv().ok(),
                    None => None,
                }
            };
            let Some(msg) = msg else { break };
            schedule_delivery(ctx, state, &es_state, msg);
        }
        let overflowed = es_state
            .borrow()
            .control
            .overflow
            .swap(false, Ordering::SeqCst);
        if overflowed && es_state.borrow().ready_state == 1 {
            schedule_delivery(
                ctx,
                state,
                &es_state,
                SseInbound::Dropped("inbound overflow".to_string()),
            );
        }
    }
}

/// Offline emulation toggle (M250 shape): going offline
/// aborts live streams (thread sends Dropped → error +
/// CONNECTING) and holds reconnect; coming back online
/// releases the hold and the thread reconnects.
pub(crate) fn set_sse_offline(state: &Rc<RefCell<HostState>>, offline: bool) {
    let live: Vec<Rc<RefCell<EsState>>> = state
        .borrow()
        .es_poll
        .iter()
        .filter_map(|w| w.upgrade())
        .collect();
    for es_state in live {
        es_state
            .borrow()
            .control
            .offline
            .store(offline, Ordering::SeqCst);
    }
}

// ---------------------------------------------------------------- proto/ctor

const ES_CONSTANTS: [(&str, u8); 3] = [("CONNECTING", 0), ("OPEN", 1), ("CLOSED", 2)];
const MAX_LIVE_EVENT_SOURCES: usize = 128;

fn build_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = JsObject::with_object_proto(ctx.intrinsics());

    set_method(&proto, ctx, state, "close", 0, |this, _args, _state, _ctx| {
        let es_state = this_es(this)?;
        let mut s = es_state.borrow_mut();
        s.ready_state = 2;
        s.control.closed.store(true, Ordering::SeqCst);
        s.inbound = None;
        Ok(BoaValue::undefined())
    });

    set_method(
        &proto,
        ctx,
        state,
        "addEventListener",
        2,
        |this, args, state, ctx| {
            let es_state = this_es(this)?;
            let event_type = arg_string(args, 0, ctx)?;
            let Some(callback) = args.get(1).and_then(|v| v.as_object()) else {
                return Ok(BoaValue::undefined());
            };
            if JsFunction::from_object(callback.clone()).is_none() {
                return Ok(BoaValue::undefined());
            }
            let (capture, once, passive, abort_signal) =
                parse_listener_options(args.get(2), ctx)?;
            if abort_signal.as_ref().is_some_and(|s| s.borrow().aborted) {
                return Ok(BoaValue::undefined());
            }
            let existing: Vec<ListenerEntry> = es_state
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
            es_state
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
            let es_state = this_es(this)?;
            let event_type = arg_string(args, 0, ctx)?;
            let Some(callback) = args.get(1).and_then(|v| v.as_object()) else {
                return Ok(BoaValue::undefined());
            };
            let (capture, _once, _passive, _abort) =
                parse_listener_options(args.get(2), ctx)?;
            let candidates: Vec<ListenerEntry> = es_state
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
                if let Some(entries) = es_state.borrow_mut().listeners.get_mut(&event_type) {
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
            let (es_obj, es_state) = this_es_obj(this)?;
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
                dispatch_es_event_state(ctx, state, &es_obj, &es_state, &event_state, &event_obj);
            Ok(js_bool(result))
        },
    );

    let get = native_fn(ctx, "get readyState", 0, state, |this, _a, _s, _c| {
        Ok(BoaValue::from(f64::from(this_es(this)?.borrow().ready_state)))
    });
    define_accessor(&proto, "readyState", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get url", 0, state, |this, _a, _s, _c| {
        Ok(js_str(&this_es(this)?.borrow().url))
    });
    define_accessor(&proto, "url", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get withCredentials", 0, state, |this, _a, _s, _c| {
        Ok(js_bool(this_es(this)?.borrow().with_credentials))
    });
    define_accessor(&proto, "withCredentials", Some(get), None, ctx)?;

    for (prop, event_type) in [
        ("onopen", "open"),
        ("onmessage", "message"),
        ("onerror", "error"),
    ] {
        let owned = event_type.to_string();
        let get = native_fn(ctx, &format!("get {prop}"), 0, state, move |this, _a, state, ctx| {
            let es_state = this_es(this)?;
            let handler = es_state.borrow().on_handlers.get(&owned).copied();
            match handler {
                Some(ref_id) => Ok(get_from_refs(state, &format!("__cb_{ref_id}"), ctx)
                    .unwrap_or(BoaValue::null())),
                None => Ok(BoaValue::null()),
            }
        });
        let owned = event_type.to_string();
        let set = native_fn(
            ctx,
            &format!("set {prop}"),
            1,
            state,
            move |this, args, state, ctx| {
                let es_state = this_es(this)?;
                let value = args.first().cloned().unwrap_or(BoaValue::undefined());
                set_on_handler(&es_state, state, &owned, &value, ctx);
                Ok(BoaValue::undefined())
            },
        );
        define_accessor(&proto, prop, Some(get), Some(set), ctx)?;
    }

    for (name, value) in ES_CONSTANTS {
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

fn build_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsFunction, JsError> {
    let proto = build_proto(ctx, state)?;
    store_in_refs(state, "__es_proto", BoaValue::from(proto.clone()), ctx);

    let native = make_native(state, |_this, args, state, ctx| {
        let Some(url_arg) = args.first() else {
            return Err(type_error("EventSource constructor requires a URL"));
        };
        if url_arg.is_undefined() || url_arg.is_null() {
            return Err(type_error("EventSource constructor requires a URL"));
        }
        let url_raw = url_arg.to_string(ctx)?.to_std_string_lossy();
        let Some(resolved) = resolve_url_input(&url_raw, None, state) else {
            return Err(syntax_error("EventSource: URL cannot be resolved"));
        };
        if resolved.scheme != "http" && resolved.scheme != "https" {
            return Err(syntax_error(format!(
                "EventSource: '{}' is not an http: or https: URL",
                resolved.scheme
            )));
        }
        let with_credentials = match args.get(1).and_then(|v| v.as_object()) {
            Some(init) => init
                .get(js_string!("withCredentials"), ctx)
                .map(|v| v.to_boolean())
                .unwrap_or(false),
            None => false,
        };
        let doc_url = state.borrow().shared.borrow().document_url.clone();
        if let Some(doc) = doc_url.as_deref().and_then(|u| parse_url(u).ok()) {
            let target_loopback = veyra_net::address_space_of_host(&resolved.host)
                == Some(veyra_net::AddressSpace::Loopback);
            if doc.scheme == "https" && resolved.scheme == "http" && !target_loopback {
                return Err(throw_dom_exception(
                    ctx,
                    "SecurityError",
                    "EventSource: mixed content blocked (https document, http: target)",
                ));
            }
            if let Some(doc_str) = &doc_url {
                if !state
                    .borrow()
                    .shared
                    .borrow()
                    .policy
                    .allows_url("connect-src", doc_str, &resolved.to_display())
                {
                    return Err(throw_dom_exception(
                        ctx,
                        "SecurityError",
                        "EventSource: blocked by Content Security Policy",
                    ));
                }
            }
            if !doc.host.is_empty() {
                let initiator_space = veyra_net::address_space_of_host(&doc.host)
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
                            "EventSource: private network access blocked",
                        ));
                    }
                }
            }
        }
        {
            let mut borrowed = state.borrow_mut();
            borrowed.es_poll.retain(|weak| {
                weak.upgrade()
                    .is_some_and(|es| es.borrow().ready_state != 2)
            });
            if borrowed.es_poll.len() >= MAX_LIVE_EVENT_SOURCES {
                return Err(throw_dom_exception(
                    ctx,
                    "QuotaExceededError",
                    "EventSource: too many live EventSource connections",
                ));
            }
        }
        let same_origin = doc_url
            .as_deref()
            .and_then(|u| parse_url(u).ok())
            .map(|doc| {
                doc.scheme.eq_ignore_ascii_case(&resolved.scheme)
                    && doc.host.eq_ignore_ascii_case(&resolved.host)
                    && doc.effective_port() == resolved.effective_port()
            })
            .unwrap_or(false);
        let origin = doc_url
            .as_deref()
            .and_then(|u| parse_url(u).ok())
            .filter(|doc| !doc.host.is_empty())
            .map(|doc| doc.serialize_origin());
        // Cookies: same-origin always, cross-origin only
        // withCredentials (credentials mode include).
        let cookie = if same_origin || with_credentials {
            let shared = state.borrow().shared.clone();
            let hook = shared.borrow().ws_cookie_hook.clone();
            hook.and_then(|h| h(&resolved.to_display(), doc_url.as_deref()))
        } else {
            None
        };
        let control = SseControl::new();
        if state.borrow().shared.borrow().offline.get() {
            control.offline.store(true, Ordering::SeqCst);
        }
        let inbound = spawn_sse(&resolved.to_display(), origin, cookie, control.clone());
        let id = crate::bindings::next_ref_id(state);
        let es_state = Rc::new(RefCell::new(EsState {
            id,
            ready_state: 0,
            url: resolved.to_display(),
            with_credentials,
            listeners: std::collections::HashMap::new(),
            on_handlers: std::collections::HashMap::new(),
            inbound: Some(inbound),
            control,
            parser: SseParser::new(),
            event_origin: String::new(),
            doc_url,
        }));
        state
            .borrow_mut()
            .es_poll
            .push(Rc::downgrade(&es_state));
        let proto = match get_from_refs(state, "__es_proto", ctx).and_then(|v| v.as_object()) {
            Some(proto) => proto,
            None => return Err(type_error("EventSource prototype not installed")),
        };
        let obj =
            ObjectInitializer::with_native_data_and_proto(EsData { state: es_state }, proto, ctx)
                .build();
        store_in_refs(state, &format!("__es_{id}"), BoaValue::from(obj.clone()), ctx);
        Ok(BoaValue::from(obj))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("EventSource")
        .length(1)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let _ = ctor_obj.set(js_string!("prototype"), proto.clone(), false, ctx);
        for (name, value) in ES_CONSTANTS {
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

/// Lazy accessor install (M253 pattern): first get builds
/// the constructor and replaces the accessor with a data
/// property. Window + worker.
pub(crate) fn install_event_source_lazy(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let global = ctx.global_object();
    let get = native_fn(ctx, "get EventSource", 0, state, |_this, _args, state, ctx| {
        if let Some(existing) =
            get_from_refs(state, "__es_ctor", ctx).filter(|v| v.as_object().is_some())
        {
            return Ok(existing);
        }
        let ctor = build_constructor(ctx, state)
            .map_err(|e| type_error(format!("EventSource install failed: {e:?}")))?;
        let value = BoaValue::from(ctor);
        store_in_refs(state, "__es_ctor", value.clone(), ctx);
        let global = ctx.global_object();
        let _ = global.set(js_string!("EventSource"), value.clone(), false, ctx);
        Ok(value)
    });
    define_accessor_full(&global, "EventSource", Some(get), None, false, true, ctx)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::SseParser;

    #[test]
    fn parser_basic_named_comment_retry_id() {
        let mut p = SseParser::new();
        let ev = p.feed(b": comment\nevent: tick\nid: 42\ndata: hello\ndata: world\n\n");
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].event_type, "tick");
        assert_eq!(ev[0].data, "hello\nworld");
        assert_eq!(ev[0].last_event_id, "42");
        let ev = p.feed(b"retry: 250\ndata: x\n\n");
        assert_eq!(p.retry_ms, Some(250));
        assert_eq!(ev[0].event_type, "message");
        assert_eq!(ev[0].last_event_id, "42", "id persists");
    }

    #[test]
    fn parser_crlf_cr_split_and_bom() {
        let mut p = SseParser::new();
        assert!(p.feed(b"\xef\xbb\xbfdata: a\r").is_empty());
        let ev = p.feed(b"\n\r\n");
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].data, "a");
        let ev = p.feed(b"data: b\r\r\n");
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].data, "b");
    }

    #[test]
    fn parser_empty_data_no_dispatch_and_field_rules() {
        let mut p = SseParser::new();
        assert!(p.feed(b"event: nope\n\n").is_empty());
        assert!(p.feed(b"id: 7\n\n").is_empty());
        assert_eq!(p.last_event_id, "7");
        let ev = p.feed(b"data\n\n");
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].data, "");
        assert_eq!(ev[0].event_type, "message", "event buf reset");
        // id with NUL ignored; retry non-digit ignored.
        p.feed(b"id: a\0b\nretry: 12x\ndata: y\n\n");
        assert_eq!(p.last_event_id, "7");
        assert_eq!(p.retry_ms, None);
    }

    #[test]
    fn parser_utf8_split_across_chunks() {
        let mut p = SseParser::new();
        let full = "data: héllo\n\n".as_bytes();
        let (a, b) = full.split_at(8); // inside é
        assert!(p.feed(a).is_empty());
        let ev = p.feed(b);
        assert_eq!(ev[0].data, "héllo");
    }
}
