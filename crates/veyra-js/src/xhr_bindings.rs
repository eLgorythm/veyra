//! `XMLHttpRequest` (M81) — async only, over the `fetch()` host hook.
//!
//! Design (plan §1.3, the async-observability rule; M208
//! A200-H11): `send()` dispatches the main request through
//! the async hook when the host accepts it (result polled in
//! `BoaRuntime::tick`), else runs the `FetchHook` inline —
//! blocking, exactly like the `fetch()` fallback — and
//! captures the outcome; either way the state transitions
//! (2 → 3 → 4) and the events (`readystatechange`, `load` / `error`, `loadend`)
//! are enqueued onto the Boa job queue as ONE `GenericJob` and
//! fire on `drain_jobs`, never synchronously inside `send()`.
//! Immediately after `send()` returns, `readyState` is still 1
//! (OPENED). A driver `evaluate` afterwards sees 4, because the
//! engine drains jobs between evaluates (proven by the fetch
//! gates). The delivery job re-checks a per-instance `generation`
//! counter before each step, so `open()` / `abort()` from a
//! listener (or between `send()` and the drain) cancels the
//! queued outcome — the job then stops silently.
//!
//! State lives per instance in `XhrData { state:
//! Rc<RefCell<XhrState>> }` (plain Rust data, no GC-managed
//! pointer — the empty `Trace` impl is sound, like `ObserverData`).
//! Listeners live in that state as `ListenerEntry`s whose
//! callbacks are stored in `__veyra_refs` under `__cb_<ref>` (the
//! window-listener pattern, M24); the XHR object itself is stored
//! under `__xhr_<id>` (the `__mo_<id>` pattern) so the delivery
//! job can find it. `on*` handlers are entries in the same
//! listener map (the `window.onpopstate` pattern), so they fire in
//! registration order with `addEventListener` listeners. Events
//! are real `Event` objects (`wrap_event`); `event.target` /
//! `event.currentTarget` are the XHR via `EventState::target_xhr_id`
//! / `current_target_xhr_id` (M81 fields on `EventState` — XHR is
//! neither a node nor the window).
//!
//! Documented Tier 1 deviations (see also the eval doc): sync XHR
//! throws `InvalidAccessError` unconditionally — a deliberate
//! deviation, stated exactly: the spec throws only when
//! `timeout != 0` or `responseType != ""` (§3.5.1 step 9), so with
//! timeout 0 and responseType "" a sync XHR is allowed by the
//! spec (deprecated, not a throw); Veyra has no separate blocking
//! path for sync XHR, so it throws instead of pretending.
//! `timeout` is stored, never enforced; `withCredentials` is
//! stored (its setter throws `InvalidStateError` once sent or
//! past OPENED, per §3.5.4) and maps to credentials mode
//! `Include` on the cross-origin path (M140 mapping, live
//! since M151); `username` / `password` are stored
//! and ignored (never embedded in the URL); forbidden headers
//! are stripped on the cross-origin path only (M151 — the
//! `fetch()` rule; same-origin sends still do not filter, a
//! pre-existing gap); `getAllResponseHeaders` is hook order, not sorted;
//! `statusText` comes from the static reason-phrase table
//! (`reason_phrase`), never the wire; `responseType` other than
//! `""` / `"text"` / `"blob"` / `"arraybuffer"` throws
//! `InvalidStateError` (M83 unlocks the last two); `upload` is
//! `undefined`; `send()` accepts the `fetch()` body set (M83:
//! string / `FormData` / `URLSearchParams` / `Blob` /
//! `ArrayBuffer` / views — anything else throws `TypeError`);
//! a 404 is a `load`, not an `error` (M39 rule).
//! `abort()` follows spec §3.5.7 exactly: no-op before `send()`,
//! silent reset to UNSENT after DONE, request error steps with
//! `abort` + `loadend` once sent. `loadend` always pairs with
//! `load` / `error` / `abort` (§3.5.6, §3.7).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use boa_engine::{
    js_string, Context, JsError as BoaError, JsObject, JsValue as BoaValue,
};
use boa_engine::object::{builtins::JsFunction, FunctionObjectBuilder, ObjectInitializer};
use boa_engine::JsData;
use boa_gc::{custom_trace, Finalize, Trace};
use veyra_core::parse_url;

use crate::bindings::{
    arg_string, call_listener_callback, define_accessor, define_data, delete_from_refs,
    get_from_refs, js_bool, js_str, make_native, native_fn, parse_listener_options,
    reason_phrase, resolve_url_input, set_method, store_in_refs, syntax_error,
    this_event_state, throw_dom_exception, type_error, wrap_event, wrap_node, EventState,
};
use crate::headers::is_valid_token;
use crate::runtime::{boa_error_to_js, FetchResult, HostState, JsError, ListenerEntry};
use crate::CredentialsMode;

/// Mutable state of one `XMLHttpRequest` instance. Plain Rust data
/// only (listener callbacks live in `__veyra_refs` by ref id), so
/// the empty `Trace` on `XhrData` is sound.
#[derive(Debug, Default)]
pub(crate) struct XhrState {
    /// Ref id; the object lives in `__veyra_refs` as `__xhr_<id>`.
    pub id: u64,
    /// 0 UNSENT, 1 OPENED, 2 HEADERS_RECEIVED, 3 LOADING, 4 DONE.
    pub ready_state: u8,
    pub method: String,
    /// Resolved absolute URL (display form), fixed at `open()`.
    pub url: String,
    pub request_headers: Vec<(String, String)>,
    /// Stored (ignored — the hook has no auth parameter; never
    /// embedded in the URL).
    pub username: String,
    /// Stored (ignored — see `username`).
    pub password: String,
    pub status: u16,
    pub status_text: String,
    pub response_headers: Vec<(String, String)>,
    pub response_body: Vec<u8>,
    /// `FetchResult.final_url` — visible from state 2.
    pub response_url: String,
    /// `""` or `"text"` (anything else throws at the setter).
    pub response_type: String,
    /// Stored, never enforced (the synchronous hook cannot be
    /// interrupted).
    pub timeout_ms: u64,
    /// Stored, no-op (same-origin only).
    pub with_credentials: bool,
    /// `addEventListener` listeners + `on*` handlers, by type,
    /// in registration order.
    pub listeners: HashMap<String, Vec<ListenerEntry>>,
    /// Live `on*` handler per type (at most one, like
    /// `window_on_handlers`).
    pub on_handlers: HashMap<String, u64>,
    /// Bumped by `open()` and by a cancelling `abort()`; the
    /// delivery job stops when it no longer matches.
    pub generation: u64,
    /// Set by `send()`; cleared by completion / `open()` /
    /// a cancelling `abort()`. A second `send()` while set throws
    /// `InvalidStateError` (the spec's send flag).
    pub send_flag: bool,
    /// `upload` listeners + `on*` handlers, by type, in
    /// registration order (M169): the same shape as
    /// `listeners` / `on_handlers`, on the upload object.
    /// A set `on*` handler IS a registered listener (DOM), so
    /// both maps drive the upload-listener flag at `send()`.
    pub upload_listeners: HashMap<String, Vec<ListenerEntry>>,
    pub upload_on_handlers: HashMap<String, u64>,
    /// Spec `upload complete` flag (M169, XHR §3.5.6): set at
    /// `send()` — true when the request body is null — and set
    /// again when the delivery job runs the upload sequence.
    /// The abort arm and the error arm fire upload events only
    /// while it is false (the request error steps gate on it).
    pub upload_complete: bool,
    /// Request body length at `send()` time (0 for a null
    /// body); the `total` of every upload progress event.
    pub upload_total: u64,
    /// M241: `overrideMimeType()` value; wins over the
    /// response Content-Type for responseXML parsing.
    pub override_mime: Option<String>,
    /// M241: parsed responseXML document cache (outer None =
    /// not parsed yet; inner None = not XML / parse failed).
    pub response_xml: Option<Option<veyra_dom::NodeRef>>,
}

/// JS projection of an `XMLHttpRequest`. Holds only the shared
/// Rust state, so the empty `Trace` impl is sound.
#[derive(Debug)]
pub(crate) struct XhrData {
    pub state: Rc<RefCell<XhrState>>,
}

unsafe impl Trace for XhrData {
    custom_trace!(this, _mark, {});
}

impl Finalize for XhrData {}

impl JsData for XhrData {}

/// `InvalidStateError` as a real `DOMException` (M175 — the
/// pre-M175 spelling was a `TypeError` whose message carried
/// the name; the `node_dispatch` / `window_events` tests
/// match on the name now).
/// M241: the responseXML value: null before DONE, null for
/// non-XML mime (override wins over Content-Type), else the
/// parsed document (cached; identity stable across reads).
/// Deviation recorded: the HTML parser builds the tree (no
/// XML parser in the engine) — tags lowercase, well-formedness
/// is not enforced beyond a leading '<' and a document
/// element existing.
fn response_xml_value(
    xhr_state: &Rc<RefCell<XhrState>>,
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let cached = {
        let s = xhr_state.borrow();
        if s.ready_state != 4 {
            return Ok(BoaValue::null());
        }
        s.response_xml.clone()
    };
    let parsed = match cached {
        Some(parsed) => parsed,
        None => {
            let (mime, body) = {
                let s = xhr_state.borrow();
                let mime = s.override_mime.clone().unwrap_or_else(|| {
                    s.response_headers
                        .iter()
                        .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
                        .map(|(_, v)| v.clone())
                        .unwrap_or_default()
                });
                (mime, s.response_body.clone())
            };
            let essence = mime
                .split(';')
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            let is_xml = essence == "text/xml"
                || essence == "application/xml"
                || essence.ends_with("+xml");
            let parsed = if is_xml {
                let text = String::from_utf8_lossy(&body);
                let text = text.trim_start();
                // Strip an XML declaration; the HTML fragment
                // parser would turn it into a bogus comment.
                let text = if text.starts_with("<?xml") {
                    match text.find("?>") {
                        Some(end) => text[end + 2..].trim_start(),
                        None => text,
                    }
                } else {
                    text
                };
                if text.starts_with('<') {
                    // Fragment-parse so documentElement is the
                    // XML root, not a synthesized <html>.
                    let nodes = veyra_html::parse_fragment(text, "div");
                    if nodes.iter().any(|n| n.borrow().is_element()) {
                        let doc = veyra_dom::Node::plain_document();
                        for node in nodes {
                            let _ = veyra_dom::append_child(&doc, node);
                        }
                        Some(doc)
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            };
            xhr_state.borrow_mut().response_xml = Some(parsed.clone());
            parsed
        }
    };
    match parsed {
        Some(doc) => Ok(BoaValue::from(wrap_node(&doc, ctx, state))),
        None => Ok(BoaValue::null()),
    }
}

fn invalid_state(ctx: &mut Context, message: impl Into<String>) -> BoaError {
    throw_dom_exception(ctx, "InvalidStateError", &message.into())
}

/// Same convention for `InvalidAccessError` (sync XHR).
fn invalid_access(ctx: &mut Context, message: impl Into<String>) -> BoaError {
    throw_dom_exception(ctx, "InvalidAccessError", &message.into())
}

/// Same convention for `SecurityError` (forbidden methods).
fn security_error(ctx: &mut Context, message: impl Into<String>) -> BoaError {
    throw_dom_exception(ctx, "SecurityError", &message.into())
}

/// `this` must be an `XMLHttpRequest` wrapper.
fn this_xhr(this: &BoaValue) -> Result<Rc<RefCell<XhrState>>, BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-XMLHttpRequest object"));
    };
    let Some(data) = obj.downcast_ref::<XhrData>() else {
        return Err(type_error("method called on a non-XMLHttpRequest object"));
    };
    Ok(data.state.clone())
}

/// `this` as both the wrapper object (for event dispatch) and the
/// shared state.
fn this_xhr_obj(this: &BoaValue) -> Result<(JsObject, Rc<RefCell<XhrState>>), BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-XMLHttpRequest object"));
    };
    let state = this_xhr(this)?;
    Ok((obj, state))
}

/// The spec upper-cases the nine standard methods; anything else
/// keeps the caller's casing. `CONNECT` / `TRACE` / `TRACK` are
/// then rejected by `open()` (SecurityError, spec §3.5.1 step 3).
fn normalize_method(method: &str) -> String {
    match method.to_ascii_uppercase().as_str() {
        "CONNECT" | "DELETE" | "GET" | "HEAD" | "OPTIONS" | "POST" | "PUT" | "TRACE"
        | "TRACK" => method.to_ascii_uppercase(),
        _ => method.to_string(),
    }
}

/// Dispatch one event at an XHR: a real `Event` object whose
/// `target` / `currentTarget` are the XHR (via the M81
/// `EventState` fields), listeners snapshotted before invoking
/// (additions during the dispatch do not run in it), `once`
/// listeners removed after, a throwing listener recorded as a
/// script error without stopping the rest (the window/node
/// dispatch pattern). `currentTarget` is cleared when the
/// dispatch ends; `target` stays set (spec).
fn dispatch_xhr_event(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    xhr_obj: &JsObject,
    xhr_state: &Rc<RefCell<XhrState>>,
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
    dispatch_xhr_event_state(ctx, state, xhr_obj, xhr_state, &event_state, &event_obj);
}

/// Dispatch an already-constructed event at an XHR
/// (`dispatchEvent`): the same listener walk as
/// `dispatch_xhr_event`, but over the caller's `EventState`.
/// Returns `false` when the event was cancelable and its default
/// was prevented (`dispatchEvent` semantics).
fn dispatch_xhr_event_state(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    xhr_obj: &JsObject,
    xhr_state: &Rc<RefCell<XhrState>>,
    event_state: &Rc<RefCell<EventState>>,
    event_obj: &JsObject,
) -> bool {
    let id = xhr_state.borrow().id;
    {
        let mut borrowed = event_state.borrow_mut();
        borrowed.target_xhr_id = Some(id);
        borrowed.current_target_xhr_id = Some(id);
        borrowed.begin_target_dispatch();
    }
    let event_type = event_state.borrow().event_type.clone();
    let entries: Vec<ListenerEntry> = xhr_state
        .borrow()
        .listeners
        .get(&event_type)
        .cloned()
        .unwrap_or_default();
    let this = BoaValue::from(xhr_obj.clone());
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
        if let Some(list) = xhr_state.borrow_mut().listeners.get_mut(&event_type) {
            list.retain(|e| !once_fired.contains(&e.ref_id));
        }
        for id in &once_fired {
            delete_from_refs(state, &format!("__cb_{id}"), ctx);
        }
    }
    let mut borrowed = event_state.borrow_mut();
    borrowed.current_target_xhr_id = None;
    borrowed.end_target_dispatch();
    !(borrowed.cancelable && borrowed.default_prevented)
}

/// Set (or clear) an `on*` handler: the handler is an entry in
/// the same listener map as `addEventListener` (the
/// `window.onpopstate` pattern), so it fires in registration
/// order with them; setting it replaces the previous one, and
/// setting `null` / a non-function clears it. The getter returns
/// the callback or `null`.
fn set_xhr_on_handler(
    xhr_state: &Rc<RefCell<XhrState>>,
    state: &Rc<RefCell<HostState>>,
    event_type: &str,
    value: &BoaValue,
    ctx: &mut Context,
) {
    let old = xhr_state
        .borrow_mut()
        .on_handlers
        .remove(event_type);
    if let Some(ref_id) = old {
        if let Some(list) = xhr_state.borrow_mut().listeners.get_mut(event_type) {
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
    let ref_id = crate::bindings::next_ref_id(state);
    store_in_refs(
        state,
        &format!("__cb_{ref_id}"),
        BoaValue::from(obj.clone()),
        ctx,
    );
    xhr_state
        .borrow_mut()
        .on_handlers
        .insert(event_type.to_string(), ref_id);
    xhr_state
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

// ---------------------------------------------------------------------
// `XMLHttpRequestUpload` (M169)
// ---------------------------------------------------------------------

/// JS projection of an `XMLHttpRequestUpload`. Holds the SAME
/// shared `XhrState` as its owning XHR (one state, two objects),
/// so the empty `Trace` impl is sound.
#[derive(Debug)]
pub(crate) struct UploadData {
    pub state: Rc<RefCell<XhrState>>,
}

unsafe impl Trace for UploadData {
    custom_trace!(this, _mark, {});
}
impl Finalize for UploadData {}
impl JsData for UploadData {}

fn this_upload(this: &BoaValue) -> Result<Rc<RefCell<XhrState>>, BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error(
            "method called on a non-XMLHttpRequestUpload object",
        ));
    };
    let Some(data) = obj.downcast_ref::<UploadData>() else {
        return Err(type_error(
            "method called on a non-XMLHttpRequestUpload object",
        ));
    };
    Ok(data.state.clone())
}

fn this_upload_obj(this: &BoaValue) -> Result<(JsObject, Rc<RefCell<XhrState>>), BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error(
            "method called on a non-XMLHttpRequestUpload object",
        ));
    };
    let Some(data) = obj.downcast_ref::<UploadData>() else {
        return Err(type_error(
            "method called on a non-XMLHttpRequestUpload object",
        ));
    };
    Ok((obj.clone(), data.state.clone()))
}

/// Upload events for a successful outcome, in dispatch order
/// (M169, XHR §3.5.6 `send()` + `processRequestEndOfBody`): a
/// non-null body fires `loadstart` first — the null-body case
/// sets `upload complete` at `send()` and skips it — and both
/// end with `progress` → `load` → `loadend`. No listeners, no
/// events. (One `progress`: Veyra's blocking `send()` has a
/// single body chunk, so the chunk callback and the
/// end-of-body callback collapse into one event — see eval §5.)
fn upload_success_events(has_listeners: bool, body_is_null: bool) -> Vec<&'static str> {
    if !has_listeners {
        return Vec::new();
    }
    if body_is_null {
        vec!["progress", "load", "loadend"]
    } else {
        vec!["loadstart", "progress", "load", "loadend"]
    }
}

/// Upload events for a network-error outcome, in dispatch order
/// (M169, XHR §3.5.6 request error steps): only while `upload
/// complete` is false — i.e. a non-null body — and only `error`
/// + `loadend` after the `loadstart` that fired at `send()`
/// time; a null body fires no upload events at all. (No
/// `progress`: it comes only from chunk transmission, which
/// never happens for a failed request in Veyra's blocking
/// model — see eval §5.)
fn upload_error_events(has_listeners: bool, body_is_null: bool) -> Vec<&'static str> {
    if !has_listeners || body_is_null {
        return Vec::new();
    }
    vec!["loadstart", "error", "loadend"]
}

/// The upload-listener flag (M169, XHR §3.5.6 `send()`: "one
/// or more event listeners are registered on this's upload
/// object"): any `addEventListener` entry OR any set `on*`
/// handler — a handler property IS a registered listener
/// (DOM). Evaluated at `send()` time; drives both the upload
/// sequence and the CORS `force_preflight` flag.
fn upload_has_listeners(state: &XhrState) -> bool {
    state.upload_listeners.values().any(|v| !v.is_empty()) || !state.upload_on_handlers.is_empty()
}

/// Dispatch an already-constructed event at an XHR's upload
/// object: the same listener walk as
/// `dispatch_xhr_event_state`, but over the upload listener
/// map and with `target` / `currentTarget` the upload object
/// (via the M169 `EventState` fields). Returns `false` when
/// the event was cancelable and its default was prevented
/// (`dispatchEvent` semantics).
fn dispatch_upload_event_state(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    upload_obj: &JsObject,
    xhr_state: &Rc<RefCell<XhrState>>,
    event_state: &Rc<RefCell<EventState>>,
    event_obj: &JsObject,
) -> bool {
    let id = xhr_state.borrow().id;
    {
        let mut borrowed = event_state.borrow_mut();
        borrowed.target_upload_id = Some(id);
        borrowed.current_target_upload_id = Some(id);
        borrowed.begin_target_dispatch();
    }
    let event_type = event_state.borrow().event_type.clone();
    let entries: Vec<ListenerEntry> = xhr_state
        .borrow()
        .upload_listeners
        .get(&event_type)
        .cloned()
        .unwrap_or_default();
    let this = BoaValue::from(upload_obj.clone());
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
        if let Some(list) = xhr_state
            .borrow_mut()
            .upload_listeners
            .get_mut(&event_type)
        {
            list.retain(|e| !once_fired.contains(&e.ref_id));
        }
        for id in &once_fired {
            delete_from_refs(state, &format!("__cb_{id}"), ctx);
        }
    }
    let mut borrowed = event_state.borrow_mut();
    borrowed.current_target_upload_id = None;
    borrowed.end_target_dispatch();
    !(borrowed.cancelable && borrowed.default_prevented)
}

/// Dispatch one upload progress event at an XHR's upload
/// object: a real `ProgressEvent` whose `target` /
/// `currentTarget` are the upload object, listeners
/// snapshotted before invoking, `once` removed after, a
/// throwing listener recorded as a script error. `loaded` /
/// `total` follow the spec's "fire a progress event" rule
/// (see `progress_event_values`).
fn dispatch_upload_progress_event(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    upload_obj: &JsObject,
    xhr_state: &Rc<RefCell<XhrState>>,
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
    let event_obj = crate::bindings::wrap_progress_event(event_state.clone(), loaded, total, ctx, state);
    dispatch_upload_event_state(ctx, state, upload_obj, xhr_state, &event_state, &event_obj);
}

/// Fire the upload sequence for a successful outcome, in the
/// delivery job, BEFORE the response transitions (M169, XHR
/// §3.5.6 `processRequestEndOfBody`). Returns `false` when the
/// object was reset / cancelled (generation mismatch) — the
/// delivery job must stop without firing anything further
/// (same contract as `xhr_transition`).
fn upload_sequence_success(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    upload_obj: &JsObject,
    xhr_state: &Rc<RefCell<XhrState>>,
    generation: u64,
) -> bool {
    let (has_listeners, body_is_null, total) = {
        let s = xhr_state.borrow();
        if s.generation != generation {
            return false;
        }
        (
            upload_has_listeners(&s),
            s.upload_complete,
            s.upload_total,
        )
    };
    // `upload_complete` is true exactly when the body was null
    // (set at `send()` time).
    for event in upload_success_events(has_listeners, body_is_null) {
        let (loaded, ev_total) = match event {
            "loadstart" => (0, total),
            _ => (total, total),
        };
        dispatch_upload_progress_event(ctx, state, upload_obj, xhr_state, event, loaded, ev_total);
        if xhr_state.borrow().generation != generation {
            return false;
        }
    }
    xhr_state.borrow_mut().upload_complete = true;
    true
}

/// Fire the upload sequence for a network-error outcome, in
/// the delivery job, BEFORE the xhr error transition (M169,
/// XHR §3.5.6 request error steps: `loadstart` first, then
/// `error` + `loadend`, each with 0 and 0). Same generation
/// contract as `upload_sequence_success`.
fn upload_sequence_error(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    upload_obj: &JsObject,
    xhr_state: &Rc<RefCell<XhrState>>,
    generation: u64,
) -> bool {
    let (has_listeners, body_is_null, total) = {
        let s = xhr_state.borrow();
        if s.generation != generation {
            return false;
        }
        (
            upload_has_listeners(&s),
            s.upload_complete,
            s.upload_total,
        )
    };
    for event in upload_error_events(has_listeners, body_is_null) {
        let (loaded, ev_total) = match event {
            "loadstart" => (0, total),
            _ => (0, 0),
        };
        dispatch_upload_progress_event(ctx, state, upload_obj, xhr_state, event, loaded, ev_total);
        if xhr_state.borrow().generation != generation {
            return false;
        }
    }
    xhr_state.borrow_mut().upload_complete = true;
    true
}

/// Set (or clear) an `on*` handler on the upload object: the
/// same shape as `set_xhr_on_handler`, over the upload maps.
fn set_upload_on_handler(
    xhr_state: &Rc<RefCell<XhrState>>,
    state: &Rc<RefCell<HostState>>,
    event_type: &str,
    value: &BoaValue,
    ctx: &mut Context,
) {
    let old = xhr_state.borrow_mut().upload_on_handlers.remove(event_type);
    if let Some(ref_id) = old {
        if let Some(list) = xhr_state
            .borrow_mut()
            .upload_listeners
            .get_mut(event_type)
        {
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
    let ref_id = crate::bindings::next_ref_id(state);
    store_in_refs(
        state,
        &format!("__cb_{ref_id}"),
        BoaValue::from(obj.clone()),
        ctx,
    );
    xhr_state
        .borrow_mut()
        .upload_on_handlers
        .insert(event_type.to_string(), ref_id);
    xhr_state
        .borrow_mut()
        .upload_listeners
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

/// `XMLHttpRequestUpload.prototype` (M169): the
/// `XMLHttpRequestEventTarget` surface — `addEventListener` /
/// `removeEventListener` / `dispatchEvent` plus the seven
/// `on*` handler properties (`loadstart`, `progress`, `abort`,
/// `error`, `load`, `timeout`, `loadend`; no
/// `readystatechange` — the upload object is not an XHR).
/// The methods mirror the XHR ones; the only difference is
/// the listener map and the dispatch target.
fn build_upload_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = JsObject::with_object_proto(ctx.intrinsics());

    set_method(
        &proto,
        ctx,
        state,
        "addEventListener",
        2,
        |this, args, state, ctx| {
            let xhr_state = this_upload(this)?;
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
            let existing: Vec<ListenerEntry> = xhr_state
                .borrow()
                .upload_listeners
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
            xhr_state
                .borrow_mut()
                .upload_listeners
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
            let xhr_state = this_upload(this)?;
            let event_type = arg_string(args, 0, ctx)?;
            let Some(callback) = args.get(1).and_then(|v| v.as_object()) else {
                return Ok(BoaValue::undefined());
            };
            let (capture, _once, _passive, _abort_signal) = parse_listener_options(args.get(2), ctx)?;
            let candidates: Vec<ListenerEntry> = xhr_state
                .borrow()
                .upload_listeners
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
                if let Some(entries) = xhr_state
                    .borrow_mut()
                    .upload_listeners
                    .get_mut(&event_type)
                {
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
            let (upload_obj, xhr_state) = this_upload_obj(this)?;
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
            let result = dispatch_upload_event_state(
                ctx,
                state,
                &upload_obj,
                &xhr_state,
                &event_state,
                &event_obj,
            );
            Ok(js_bool(result))
        },
    );

    // The seven `on*` handler properties (the
    // `XMLHttpRequestEventTarget` event-handler table).
    for event_type in [
        "loadstart", "progress", "abort", "error", "load", "timeout", "loadend",
    ] {
        define_upload_on_handler(ctx, state, &proto, event_type)?;
    }
    Ok(proto)
}

/// One `on*` handler property on the upload prototype:
/// the getter returns the stored callback or `null`; the
/// setter replaces / clears it (same shape as
/// `define_xhr_on_handler`).
fn define_upload_on_handler(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    proto: &JsObject,
    event_type: &str,
) -> Result<(), JsError> {
    let ty = event_type.to_string();
    let get = native_fn(
        ctx,
        &format!("get on{event_type}"),
        0,
        state,
        move |this, _args, state, ctx| {
            let xhr_state = this_upload(this)?;
            let ref_id = xhr_state.borrow().upload_on_handlers.get(&ty).copied();
            match ref_id {
                Some(id) => Ok(get_from_refs(state, &format!("__cb_{id}"), ctx)
                    .unwrap_or(BoaValue::null())),
                None => Ok(BoaValue::null()),
            }
        },
    );
    let ty = event_type.to_string();
    let set = native_fn(
        ctx,
        &format!("set on{event_type}"),
        1,
        state,
        move |this, args, state, ctx| {
            let xhr_state = this_upload(this)?;
            let value = args.first().cloned().unwrap_or(BoaValue::undefined());
            set_upload_on_handler(&xhr_state, state, &ty, &value, ctx);
            Ok(BoaValue::undefined())
        },
    );
    define_accessor(&proto, &format!("on{event_type}"), Some(get), Some(set), ctx)?;
    Ok(())
}

/// Apply one queued transition and dispatch `readystatechange`
/// for it. Returns `false` when the object was reset (`open()`)
/// or cancelled (`abort()`) during the dispatch — the generation
/// no longer matches, and the delivery job must stop without
/// firing anything further.
///
/// `result` is `Some` for step 2 (headers / status become
/// visible) and step 3 (body becomes visible); step 4 carries
/// nothing new.
fn xhr_transition(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    xhr_obj: &JsObject,
    xhr_state: &Rc<RefCell<XhrState>>,
    generation: u64,
    step: u8,
    result: Option<&FetchResult>,
) -> bool {
    {
        let mut s = xhr_state.borrow_mut();
        if s.generation != generation {
            return false;
        }
        match step {
            2 => {
                let result = result.expect("step 2 carries the FetchResult");
                s.status = result.status;
                s.status_text = reason_phrase(result.status).to_string();
                s.response_headers = result.headers.clone();
                s.response_url = result.final_url.clone();
                s.ready_state = 2;
            }
            3 => {
                let result = result.expect("step 3 carries the FetchResult");
                s.response_body = result.body.clone();
                s.ready_state = 3;
            }
            4 => {
                s.ready_state = 4;
                s.send_flag = false;
            }
            _ => unreachable!("xhr_transition step is 2, 3 or 4"),
        }
    }
    dispatch_xhr_event(ctx, state, xhr_obj, xhr_state, "readystatechange");
    // A listener may have reset (open) or cancelled (abort) the
    // object during that dispatch; the generation check is the
    // only thing that may still let the delivery continue.
    xhr_state.borrow().generation == generation
}

/// The network-error terminal step: DONE + `readystatechange`,
/// status 0, empty body. Returns `false` when the object was
/// reset/cancelled during the dispatch (same contract as
/// `xhr_transition`).
fn xhr_transition_error(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    xhr_obj: &JsObject,
    xhr_state: &Rc<RefCell<XhrState>>,
    generation: u64,
) -> bool {
    {
        let mut s = xhr_state.borrow_mut();
        if s.generation != generation {
            return false;
        }
        s.ready_state = 4;
        s.send_flag = false;
        s.status = 0;
        s.status_text.clear();
        s.response_headers.clear();
        s.response_body.clear();
        s.response_url.clear();
    }
    dispatch_xhr_event(ctx, state, xhr_obj, xhr_state, "readystatechange");
    xhr_state.borrow().generation == generation
}

/// Run one queued outcome to completion (the delivery job's
/// body). Never returns `Err` — a throwing listener is recorded
/// as a script error inside `dispatch_xhr_event`, and the job
/// must not bail and starve later jobs.
fn deliver_xhr_outcome(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    xhr_state: &Rc<RefCell<XhrState>>,
    generation: u64,
    outcome: Result<FetchResult, String>,
) {
    let Some(xhr_obj) = get_from_refs(state, &format!("__xhr_{}", xhr_state.borrow().id), ctx)
        .and_then(|v| v.as_object())
    else {
        return;
    };
    // M169: the upload object exists only if the page touched
    // `xhr.upload` — and listeners can only be registered
    // through it, so without it there is no upload sequence to
    // run (the arms below still mark `upload_complete`).
    let upload_obj = get_from_refs(
        state,
        &format!("__xhr_upload_{}", xhr_state.borrow().id),
        ctx,
    )
    .and_then(|v| v.as_object());
    match outcome {
        Ok(result) => {
            // M169: the upload sequence fires in the delivery
            // job, BEFORE the response transitions (XHR §3.5.6
            // `processRequestEndOfBody`).
            if let Some(upload_obj) = &upload_obj {
                if !upload_sequence_success(ctx, state, upload_obj, xhr_state, generation) {
                    return;
                }
            } else {
                xhr_state.borrow_mut().upload_complete = true;
            }
            if !xhr_transition(ctx, state, &xhr_obj, xhr_state, generation, 2, Some(&result)) {
                return;
            }
            if !xhr_transition(ctx, state, &xhr_obj, xhr_state, generation, 3, Some(&result)) {
                return;
            }
            if !xhr_transition(ctx, state, &xhr_obj, xhr_state, generation, 4, None) {
                return;
            }
            dispatch_xhr_event(ctx, state, &xhr_obj, xhr_state, "load");
            dispatch_xhr_event(ctx, state, &xhr_obj, xhr_state, "loadend");
        }
        Err(_) => {
            // M169: the error upload sequence fires in the
            // delivery job, BEFORE the xhr error transition
            // (XHR §3.5.6 request error steps).
            if let Some(upload_obj) = &upload_obj {
                if !upload_sequence_error(ctx, state, upload_obj, xhr_state, generation) {
                    return;
                }
            } else {
                xhr_state.borrow_mut().upload_complete = true;
            }
            if !xhr_transition_error(ctx, state, &xhr_obj, xhr_state, generation) {
                return;
            }
            dispatch_xhr_event(ctx, state, &xhr_obj, xhr_state, "error");
            dispatch_xhr_event(ctx, state, &xhr_obj, xhr_state, "loadend");
        }
    }
}

/// Enqueue the delivery job for one `send()` outcome (the same
/// vehicle `queueMicrotask` / the observer delivery use:
/// `GenericJob` — `NativeJob` has no `Into<Job>` conversion in
/// Boa 0.22). The job never returns `Err`.
pub(crate) fn schedule_xhr_delivery(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    xhr_state: &Rc<RefCell<XhrState>>,
    generation: u64,
    outcome: Result<FetchResult, String>,
) {
    let state2 = state.clone();
    let xhr_state2 = xhr_state.clone();
    let realm = ctx.realm().clone();
    ctx.enqueue_job(
        boa_engine::job::GenericJob::new(
            move |ctx: &mut Context| {
                deliver_xhr_outcome(ctx, &state2, &xhr_state2, generation, outcome);
                state2.borrow_mut().host_jobs_run += 1;
                Ok(BoaValue::undefined())
            },
            realm,
        )
        .into(),
    );
}

/// The `XMLHttpRequest` prototype: methods, accessors, `on*`
/// handlers, and the readyState constants (also defined on the
/// constructor itself, per spec — both spellings work).
fn build_xhr_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = JsObject::with_object_proto(ctx.intrinsics());

    set_method(&proto, ctx, state, "open", 2, |this, args, state, ctx| {
        let (xhr_obj, xhr_state) = this_xhr_obj(this)?;
        let method_raw = arg_string(args, 0, ctx)?;
        if !is_valid_token(&method_raw) {
            return Err(syntax_error(format!(
                "XMLHttpRequest.open: '{method_raw}' is not a valid method"
            )));
        }
        let method = normalize_method(&method_raw);
        // Spec §3.5.1 step 3: CONNECT / TRACE / TRACK are
        // forbidden — SecurityError (the normalization above
        // upper-cased them, so a lowercase spelling throws too).
        if method == "CONNECT" || method == "TRACE" || method == "TRACK" {
            return Err(security_error(ctx, format!(
                "XMLHttpRequest.open: '{method}' is a forbidden method"
            )));
        }
        let url_raw = arg_string(args, 1, ctx)?;
        let Some(mut resolved) = resolve_url_input(&url_raw, None, state) else {
            return Err(syntax_error(
                "XMLHttpRequest.open: URL cannot be resolved",
            ));
        };
        // `async`: absent / `undefined` → true; anything else is
        // WebIDL-boolean-converted. `false` throws
        // `InvalidAccessError` — ALWAYS, in Tier 1. That is a
        // deliberate deviation from the spec, stated exactly:
        // the spec throws only when `timeout != 0` or
        // `responseType != ""` (§3.5.1 step 9); with timeout 0
        // and responseType "" a sync XHR in a Window is allowed
        // by the spec (deprecated, not recommended, but not a
        // throw). Veyra has no separate blocking path for sync
        // XHR, so it throws unconditionally instead of
        // pretending. Sync is a follow-up, not Tier 1.
        let is_async = match args.get(2) {
            None => true,
            Some(v) if v.is_undefined() => true,
            Some(v) => v.to_boolean(),
        };
        if !is_async {
            return Err(invalid_access(ctx, 
                "XMLHttpRequest.open: synchronous XMLHttpRequest is not supported",
            ));
        }
        // M202: upgrade-insecure-requests.
        if state
            .borrow()
            .shared
            .borrow()
            .policy
            .upgrade_insecure_requests()
            && resolved.scheme == "http"
        {
            if let Some(up) = veyra_core::upgraded_url(&resolved.to_display()) {
                if let Ok(parsed) = veyra_core::parse_url(&up) {
                    resolved = parsed;
                }
            }
        }
        let username = match args.get(3) {
            Some(v) if !v.is_undefined() && !v.is_null() => {
                v.to_string(ctx)?.to_std_string_lossy()
            }
            _ => String::new(),
        };
        let password = match args.get(4) {
            Some(v) if !v.is_undefined() && !v.is_null() => {
                v.to_string(ctx)?.to_std_string_lossy()
            }
            _ => String::new(),
        };
        {
            let mut s = xhr_state.borrow_mut();
            // Re-opening resets the object (spec): any queued
            // outcome is cancelled via the generation bump, the
            // response is cleared, the request starts over.
            s.generation += 1;
            s.send_flag = false;
            s.method = method;
            s.url = resolved.to_display();
            s.request_headers.clear();
            s.username = username;
            s.password = password;
            s.status = 0;
            s.status_text.clear();
            s.response_headers.clear();
            s.response_body.clear();
            s.response_url.clear();
            s.override_mime = None;
            s.response_xml = None;
            s.ready_state = 1;
        }
        // The OPENED transition fires synchronously from `open()`
        // (spec) — only the send-time transitions are deferred.
        dispatch_xhr_event(ctx, state, &xhr_obj, &xhr_state, "readystatechange");
        Ok(BoaValue::undefined())
    });

    set_method(
        &proto,
        ctx,
        state,
        "setRequestHeader",
        2,
        |this, args, _state, ctx| {
            let xhr_state = this_xhr(this)?;
            let (ready, sent) = {
                let s = xhr_state.borrow();
                (s.ready_state, s.send_flag)
            };
            if ready != 1 || sent {
                return Err(invalid_state(ctx, 
                    "XMLHttpRequest.setRequestHeader: request is not open",
                ));
            }
            let name = arg_string(args, 0, ctx)?;
            let value = arg_string(args, 1, ctx)?;
            if !is_valid_token(&name) {
                return Err(syntax_error(format!(
                    "XMLHttpRequest.setRequestHeader: '{name}' is not a valid header name"
                )));
            }
            if value.contains(['\r', '\n', '\0']) {
                return Err(syntax_error(
                    "XMLHttpRequest.setRequestHeader: header value contains an invalid character",
                ));
            }
            // M152: XHR §3.5.2 step 5 — a forbidden
            // request-header is silently NOT stored (return, no
            // throw). M168: the predicate is over the (name,
            // value) PAIR (Fetch §2.2.2 step 3) — an
            // `X-HTTP-Method-Override: TRACE` is not stored
            // while `...: DELETE` is. AFTER the SyntaxError
            // checks above (spec order: an invalid token
            // still throws even if the name would also be
            // forbidden). The send()-time
            // `strip_forbidden_headers` stays as
            // defense-in-depth (unreachable for author
            // headers now, but harmless).
            if crate::cors::is_forbidden_request_header(&name, &value) {
                return Ok(BoaValue::undefined());
            }
            let mut s = xhr_state.borrow_mut();
            if let Some((_, v)) = s
                .request_headers
                .iter_mut()
                .find(|(k, _)| k.eq_ignore_ascii_case(&name))
            {
                v.push_str(", ");
                v.push_str(&value);
            } else {
                s.request_headers.push((name, value));
            }
            Ok(BoaValue::undefined())
        },
    );

    set_method(&proto, ctx, state, "send", 1, |this, args, state, ctx| {
        let xhr_state = this_xhr(this)?;
        let (ready, sent) = {
            let s = xhr_state.borrow();
            (s.ready_state, s.send_flag)
        };
        if ready != 1 || sent {
            return Err(invalid_state(ctx, 
                "XMLHttpRequest.send: request is not open or already sent",
            ));
        }
        // M83: bodies may be strings, `FormData`,
        // `URLSearchParams`, `Blob`s, `ArrayBuffer`s and views
        // (the `fetch()` set — `crate::shared_body`);
        // anything else throws `TypeError` (the M81 rule,
        // unchanged).
        let (body, body_content_type) = match args.first() {
            None => (None, None),
            Some(v) => match crate::shared_body::extract_request_body(v, ctx, state)? {
                Some((bytes, content_type)) => (Some(bytes), content_type),
                None => (None, None),
            },
        };
        let (method, url, mut headers, with_credentials) = {
            let s = xhr_state.borrow();
            (
                s.method.clone(),
                s.url.clone(),
                s.request_headers.clone(),
                s.with_credentials,
            )
        };
        // GET / HEAD with a body: the body is dropped (spec).
        let body = if method == "GET" || method == "HEAD" {
            None
        } else {
            body
        };
        // M169: the upload state at `send()` time (XHR §3.5.6
        // `send()`): `upload complete` is true exactly when the
        // body is null (GET/HEAD, or `send()` with no argument),
        // and `total` is the body length. The upload-listener
        // flag is evaluated here, at `send()` time — it drives
        // the CORS `force_preflight` flag below.
        let has_upload_listeners = upload_has_listeners(&xhr_state.borrow());
        {
            let mut s = xhr_state.borrow_mut();
            s.upload_complete = body.is_none();
            s.upload_total = body.as_ref().map(|b| b.len() as u64).unwrap_or(0);
        }
        // M83: a body with a default content-type gets it when
        // the caller did not set one via `setRequestHeader`
        // (spec — the same rule as `fetch()`; shared helper in
        // `crate::shared_body`). This also covers string
        // bodies, which M81 sent without a default
        // `Content-Type` (a bundled spec fix, noted in the eval).
        crate::shared_body::apply_default_content_type(
            &mut headers,
            body.as_deref(),
            body_content_type,
            "Content-Type",
        );
        // Same-origin (scheme + host + effective port) against
        // the document URL — the fetch rule (M8). No document URL
        // means no origin to match, so every request fails closed.
        let doc_url = state.borrow().shared.borrow().document_url.clone();
        let same_origin = match &doc_url {
            Some(doc) => parse_url(doc)
                .map(|d| {
                    parse_url(&url)
                        .map(|u| {
                            d.scheme == u.scheme
                                && d.host == u.host
                                && d.effective_port() == u.effective_port()
                        })
                        .unwrap_or(false)
                })
                .unwrap_or(false),
            None => false,
        };
        // The serialized document origin for the CORS check and
        // the preflight (M151); `None` without a document URL.
        let origin = match &doc_url {
            Some(doc) => parse_url(doc).ok().map(|d| d.serialize_origin()),
            None => None,
        };
        // M208: the main request runs async when the host
        // accepts it (poll in tick); otherwise the hook runs
        // INLINE (blocking, like fetch) and the outcome is
        // captured. Either way the transitions are enqueued
        // and `send()` returns with `readyState` still 1.
        // M140: `withCredentials` true → Include, else
        // SameOrigin (the XHR default).
        let credentials_mode = if with_credentials {
            CredentialsMode::Include
        } else {
            CredentialsMode::SameOrigin
        };
        // Clone the hook into an owned binding first: a
        // `match` scrutinee's temporaries live for the whole
        // match, and the cross-origin arm below borrows the
        // shared state again (preflight cache) — borrowing it
        // off the scrutinee would panic the RefCell.
        let hook = state.borrow().shared.borrow().fetch_hook.clone();
        // M198: `blob:` URLs resolve against the document's
        // blob registry (the fetch rule): GET/HEAD only,
        // unknown/revoked is a network error outcome.
        let csp_blocked = doc_url.as_ref().is_some_and(|doc| {
            let policy = state.borrow().shared.borrow().policy.clone();
            !policy.allows_url("connect-src", doc, &url)
                // M202 block-all-mixed-content (incl. loopback).
                || (policy.block_all_mixed_content()
                    && doc.starts_with("https://")
                    && url.starts_with("http://"))
        });
        // M208 (A200-H11): cross-origin preflight still runs
        // synchronously through the sync hook (honest
        // remainder, same as fetch); only the main request
        // goes async. The preflight/strip steps run here so
        // both the async dispatch and the sync fallback share
        // them exactly once.
        let offline = state.borrow().shared.borrow().offline.get()
            && (url.starts_with("http://") || url.starts_with("https://"));
        let network = !csp_blocked && !offline && !url.starts_with("blob:");
        let mut cors_info: Option<(String, bool)> = None;
        let mut preflight_error: Option<String> = None;
        if network && hook.is_some() && !same_origin {
            // M151 (Tier 3): cross-origin XHR goes through
            // real CORS (XHR §3.5.6 `send()` step 6 — mode
            // `"cors"`, credentials `Include` iff
            // `withCredentials`). Forbidden headers are
            // stripped first (the `fetch()` rule — a
            // caller-set `Origin` must never reach the wire;
            // M152 `setRequestHeader` already rejects them,
            // so this is defense-in-depth). `Origin` itself
            // is added by the client on the tainted hop
            // (M142), not here.
            crate::cors::strip_forbidden_headers(&mut headers);
            match &origin {
                Some(origin) => {
                    let hook_ref = hook.as_ref().expect("checked is_some");
                    let preflight = {
                        let state_ref = state.borrow();
                        let mut shared = state_ref.shared.borrow_mut();
                        crate::cors::maybe_preflight(
                            hook_ref,
                            &mut shared.preflight_cache,
                            origin,
                            &url,
                            &method,
                            &headers,
                            with_credentials,
                            // M169: ANY upload listener forces
                            // a preflight (XHR §3.5.6 `send()`).
                            has_upload_listeners,
                        )
                    };
                    match preflight {
                        Ok(()) => {
                            cors_info = Some((origin.clone(), with_credentials));
                        }
                        Err(message) => preflight_error = Some(message),
                    }
                }
                None => {
                    preflight_error =
                        Some("cross-origin request not supported".to_string());
                }
            }
        }
        // M208 async dispatch: network path only (blob/CSP
        // outcomes stay immediate, exactly as before). A
        // `None` from the async hook falls through to the
        // synchronous outcome below. On acceptance the
        // send flag is set and `send()` returns with
        // `readyState` still 1; `poll_async_fetch` (tick)
        // applies the CORS check/filter and schedules the
        // delivery — an `abort()`/`open()` generation bump
        // in between drops the entry silently.
        if network && hook.is_some() && preflight_error.is_none() {
            let async_hook =
                state.borrow().shared.borrow().async_fetch_hook.clone();
            if let Some(async_hook) = async_hook {
                let request = crate::runtime::AsyncFetchRequest {
                    url: url.clone(),
                    method: method.clone(),
                    headers: headers.clone(),
                    body: body.clone(),
                    credentials: credentials_mode,
                };
                if let Some(rx) = async_hook(request) {
                    let generation = {
                        let mut s = xhr_state.borrow_mut();
                        s.send_flag = true;
                        s.generation
                    };
                    crate::bindings::register_pending_async(
                        state,
                        crate::bindings::PendingAsync::Xhr {
                            xhr_state: xhr_state.clone(),
                            generation,
                            rx,
                            cors: cors_info,
                        },
                    );
                    return Ok(BoaValue::undefined());
                }
            }
        }
        let outcome = if offline {
            Err("Failed to load".to_string())
        } else if csp_blocked {
            Err("Failed to load: blocked by Content Security Policy".to_string())
        } else if url.starts_with("blob:") {
            if method != "GET" && method != "HEAD" {
                Err("Failed to load".to_string())
            } else {
                match crate::blob_bindings::lookup_blob_url(state, &url) {
                    Some((bytes, type_)) => {
                        let mut headers = Vec::new();
                        if !type_.is_empty() {
                            headers.push(("content-type".to_string(), type_));
                        }
                        headers
                            .push(("content-length".to_string(), bytes.len().to_string()));
                        Ok(FetchResult {
                            status: 200,
                            headers,
                            body: if method == "HEAD" {
                                Vec::new()
                            } else {
                                bytes.as_ref().clone()
                            },
                            final_url: url.clone(),
                            redirected: false,
                        })
                    }
                    None => Err("Failed to load".to_string()),
                }
            }
        } else {
            match hook {
            Some(hook) => {
                if let Some(message) = preflight_error {
                    Err(message)
                } else if same_origin {
                    hook(&url, &method, &headers, body.as_deref(), credentials_mode)
                } else {
                    // The §4.10 check runs on the final
                    // response; the stored headers are
                    // CORS-filtered, so the getters read the
                    // filtered list with zero delivery-code
                    // changes. A failure is an `Err`, which
                    // the delivery job turns into `error` +
                    // `loadend` with status 0.
                    match hook(&url, &method, &headers, body.as_deref(), credentials_mode) {
                        Ok(result) => {
                            let (origin, with_credentials) =
                                cors_info.expect("preflight ok sets cors_info");
                            match crate::cors::cors_check(
                                &origin,
                                with_credentials,
                                &result.headers,
                            ) {
                                Ok(()) => Ok(FetchResult {
                                    headers: crate::cors::filter_response_headers(
                                        &result.headers,
                                        with_credentials,
                                    ),
                                    ..result
                                }),
                                Err(message) => Err(message),
                            }
                        }
                        Err(message) => Err(message),
                    }
                }
            }
            None => Err("fetch is not available: no fetch hook installed".to_string()),
            }
        };
        let generation = {
            let mut s = xhr_state.borrow_mut();
            s.send_flag = true;
            s.generation
        };
        schedule_xhr_delivery(ctx, state, &xhr_state, generation, outcome);
        Ok(BoaValue::undefined())
    });

    set_method(&proto, ctx, state, "abort", 0, |this, _args, state, ctx| {
        let (xhr_obj, xhr_state) = this_xhr_obj(this)?;
        let (ready, sent) = {
            let s = xhr_state.borrow();
            (s.ready_state, s.send_flag)
        };
        // Spec §3.5.7 (parent-verified against the living
        // standard 2026-11-13 — the M81 plan's first draft had
        // the first two arms wrong):
        match ready {
            0 => {
                // UNSENT: no-op.
                Ok(BoaValue::undefined())
            }
            1 if !sent => {
                // OPENED, `send()` not yet invoked: NO-OP — the
                // state stays OPENED and no event fires.
                Ok(BoaValue::undefined())
            }
            4 => {
                // DONE: back to UNSENT, response becomes a
                // network error — silently, with NO
                // `readystatechange` event.
                {
                    let mut s = xhr_state.borrow_mut();
                    s.ready_state = 0;
                    s.status = 0;
                    s.status_text.clear();
                    s.response_headers.clear();
                    s.response_body.clear();
                    s.response_url.clear();
                }
                Ok(BoaValue::undefined())
            }
            _ => {
                // OPENED with `send()` invoked (1), or
                // mid-delivery from inside a listener (2 / 3):
                // the request error steps with `abort` — cancel
                // the queued outcome via the generation bump, go
                // to DONE, fire `readystatechange` + `abort` +
                // `loadend`; `load` / `error` do NOT fire.
                {
                    let mut s = xhr_state.borrow_mut();
                    s.generation += 1;
                    s.send_flag = false;
                    s.ready_state = 4;
                    s.status = 0;
                    s.status_text.clear();
                    s.response_headers.clear();
                    s.response_body.clear();
                    s.response_url.clear();
                }
                dispatch_xhr_event(ctx, state, &xhr_obj, &xhr_state, "readystatechange");
                // M169: the request error steps with `abort`
                // (XHR §3.5.6) — while `upload complete` is
                // false, fire upload `abort` + `loadend` (0, 0)
                // before the xhr events. The delivery job never
                // ran, so this is the only place they can fire;
                // when it already ran (readyState 2/3 listeners)
                // `upload_complete` is true and nothing fires
                // here. `loadstart` does NOT fire first: in
                // Veyra's model it fires in the delivery job,
                // which the generation bump just cancelled (see
                // eval §6).
                if !xhr_state.borrow().upload_complete {
                    if let Some(upload_obj) = get_from_refs(
                        state,
                        &format!("__xhr_upload_{}", xhr_state.borrow().id),
                        ctx,
                    )
                    .and_then(|v| v.as_object())
                    {
                        dispatch_upload_progress_event(
                            ctx, state, &upload_obj, &xhr_state, "abort", 0, 0,
                        );
                        dispatch_upload_progress_event(
                            ctx, state, &upload_obj, &xhr_state, "loadend", 0, 0,
                        );
                    }
                    xhr_state.borrow_mut().upload_complete = true;
                }
                dispatch_xhr_event(ctx, state, &xhr_obj, &xhr_state, "abort");
                dispatch_xhr_event(ctx, state, &xhr_obj, &xhr_state, "loadend");
                Ok(BoaValue::undefined())
            }
        }
    });

    set_method(
        &proto,
        ctx,
        state,
        "getResponseHeader",
        1,
        |this, args, _state, ctx| {
            let xhr_state = this_xhr(this)?;
            let name = arg_string(args, 0, ctx)?;
            let s = xhr_state.borrow();
            if s.ready_state < 2 {
                return Ok(BoaValue::null());
            }
            if name.eq_ignore_ascii_case("set-cookie")
                || name.eq_ignore_ascii_case("set-cookie2")
            {
                return Ok(BoaValue::null());
            }
            let values: Vec<&str> = s
                .response_headers
                .iter()
                .filter(|(k, _)| k.eq_ignore_ascii_case(&name))
                .map(|(_, v)| v.as_str())
                .collect();
            if values.is_empty() {
                Ok(BoaValue::null())
            } else {
                Ok(js_str(&values.join(", ")))
            }
        },
    );

    set_method(
        &proto,
        ctx,
        state,
        "getAllResponseHeaders",
        0,
        |this, _args, _state, _ctx| {
            let xhr_state = this_xhr(this)?;
            let s = xhr_state.borrow();
            if s.ready_state < 2 {
                return Ok(js_str(""));
            }
            // Hook order (the loader lower-cases names already —
            // `http::HeaderName::as_str`); the spec sorts by name,
            // which Tier 1 does not do (documented deviation).
            let mut out = String::new();
            for (k, v) in &s.response_headers {
                // M200 A200-H1: Set-Cookie never reaches JS.
                if k.eq_ignore_ascii_case("set-cookie")
                    || k.eq_ignore_ascii_case("set-cookie2") { continue; }
                out.push_str(k);
                out.push_str(": ");
                out.push_str(v);
                out.push_str("\r\n");
            }
            Ok(js_str(&out))
        },
    );

    set_method(
        &proto,
        ctx,
        state,
        "addEventListener",
        2,
        |this, args, state, ctx| {
            let xhr_state = this_xhr(this)?;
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
            let existing: Vec<ListenerEntry> = xhr_state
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
            xhr_state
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
            let xhr_state = this_xhr(this)?;
            let event_type = arg_string(args, 0, ctx)?;
            let Some(callback) = args.get(1).and_then(|v| v.as_object()) else {
                return Ok(BoaValue::undefined());
            };
            let (capture, _once, _passive, _abort_signal) = parse_listener_options(args.get(2), ctx)?;
            let candidates: Vec<ListenerEntry> = xhr_state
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
                if let Some(entries) = xhr_state.borrow_mut().listeners.get_mut(&event_type) {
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
            let (xhr_obj, xhr_state) = this_xhr_obj(this)?;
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
            let result = dispatch_xhr_event_state(
                ctx,
                state,
                &xhr_obj,
                &xhr_state,
                &event_state,
                &event_obj,
            );
            Ok(js_bool(result))
        },
    );

    // --- Accessors -------------------------------------------------
    let get = native_fn(ctx, "get readyState", 0, state, |this, _args, _state, _ctx| {
        let xhr_state = this_xhr(this)?;
        let s = xhr_state.borrow();
        Ok(BoaValue::from(f64::from(s.ready_state)))
    });
    define_accessor(&proto, "readyState", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get status", 0, state, |this, _args, _state, _ctx| {
        let xhr_state = this_xhr(this)?;
        let s = xhr_state.borrow();
        Ok(BoaValue::from(f64::from(s.status)))
    });
    define_accessor(&proto, "status", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get statusText", 0, state, |this, _args, _state, _ctx| {
        let xhr_state = this_xhr(this)?;
        let s = xhr_state.borrow();
        if s.ready_state < 2 {
            Ok(js_str(""))
        } else {
            Ok(js_str(&s.status_text))
        }
    });
    define_accessor(&proto, "statusText", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get responseText", 0, state, |this, _args, _state, ctx| {
        let xhr_state = this_xhr(this)?;
        let s = xhr_state.borrow();
        // `responseType` other than "" / "text" is unreachable in
        // Tier 1 (the setter throws first); the check is here so
        // the getter stays spec-shaped if Tier 2 widens it.
        if s.response_type != "" && s.response_type != "text" {
            return Err(invalid_state(ctx, 
                "XMLHttpRequest.responseText: responseType is not \"\" or \"text\"",
            ));
        }
        if s.ready_state < 3 {
            return Ok(js_str(""));
        }
        Ok(js_str(&String::from_utf8_lossy(&s.response_body)))
    });
    define_accessor(&proto, "responseText", Some(get), None, ctx)?;

    // M241: overrideMimeType(mime) — throws InvalidStateError
    // once loading/done (spec); otherwise records the mime
    // that wins over Content-Type for responseXML.
    set_method(
        &proto,
        ctx,
        state,
        "overrideMimeType",
        1,
        |this, args, _state, ctx| {
            let xhr_state = this_xhr(this)?;
            let mime = arg_string(args, 0, ctx)?;
            let mut s = xhr_state.borrow_mut();
            if s.ready_state == 3 || s.ready_state == 4 {
                return Err(invalid_state(
                    ctx,
                    "XMLHttpRequest.overrideMimeType: cannot override once loading or done",
                ));
            }
            s.override_mime = Some(mime);
            s.response_xml = None;
            Ok(BoaValue::undefined())
        },
    );

    // M241: responseXML — parsed Document for XML responses
    // (override mime wins), null otherwise / before DONE.
    // Throws InvalidStateError for non-document responseType.
    let get = native_fn(ctx, "get responseXML", 0, state, |this, _args, state, ctx| {
        let xhr_state = this_xhr(this)?;
        {
            let s = xhr_state.borrow();
            if s.response_type != "" && s.response_type != "document" {
                return Err(invalid_state(
                    ctx,
                    "XMLHttpRequest.responseXML: responseType is not \"\" or \"document\"",
                ));
            }
        }
        response_xml_value(&xhr_state, state, ctx)
    });
    define_accessor(&proto, "responseXML", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get response", 0, state, |this, _args, state, ctx| {
        let xhr_state = this_xhr(this)?;
        let s = xhr_state.borrow();
        match s.response_type.as_str() {
            "" | "text" => {
                if s.ready_state < 3 {
                    return Ok(js_str(""));
                }
                Ok(js_str(&String::from_utf8_lossy(&s.response_body)))
            }
            // M83: `blob` / `arraybuffer` responses are `null`
            // until DONE (spec); the blob carries the response
            // `Content-Type` as its type.
            "blob" => {
                if s.ready_state < 4 {
                    return Ok(BoaValue::null());
                }
                let content_type = s
                    .response_headers
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
                    .map(|(_, v)| crate::blob_bindings::sanitize_blob_type(v))
                    .unwrap_or_default();
                let bytes = Rc::new(s.response_body.clone());
                Ok(BoaValue::from(
                    crate::blob_bindings::make_blob_object(bytes, content_type, ctx, state)?,
                ))
            }
            "arraybuffer" => {
                if s.ready_state < 4 {
                    return Ok(BoaValue::null());
                }
                crate::blob_bindings::make_array_buffer(&s.response_body, ctx)
            }
            // M241: "document" — the responseXML document or
            // null (spec: response mirrors responseXML).
            "document" => {
                drop(s);
                response_xml_value(&xhr_state, state, ctx)
            }
            _ => Err(invalid_state(ctx,
                "XMLHttpRequest.response: responseType is not supported",
            )),
        }
    });
    define_accessor(&proto, "response", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get responseURL", 0, state, |this, _args, _state, _ctx| {
        let xhr_state = this_xhr(this)?;
        let s = xhr_state.borrow();
        if s.ready_state < 2 {
            Ok(js_str(""))
        } else {
            Ok(js_str(&s.response_url))
        }
    });
    define_accessor(&proto, "responseURL", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get responseType", 0, state, |this, _args, _state, _ctx| {
        let xhr_state = this_xhr(this)?;
        let s = xhr_state.borrow();
        Ok(js_str(&s.response_type))
    });
    let set = native_fn(ctx, "set responseType", 1, state, |this, args, _state, ctx| {
        let xhr_state = this_xhr(this)?;
        let value = arg_string(args, 0, ctx)?;
        {
            let s = xhr_state.borrow();
            if s.ready_state == 3 || s.ready_state == 4 {
                return Err(invalid_state(ctx, 
                    "XMLHttpRequest.responseType: cannot change responseType once loading or done",
                ));
            }
        }
        if value != "" && value != "text" && value != "blob" && value != "arraybuffer" && value != "document" {
            return Err(invalid_state(ctx, format!(
                "XMLHttpRequest.responseType: '{value}' is not supported"
            )));
        }
        xhr_state.borrow_mut().response_type = value;
        Ok(BoaValue::undefined())
    });
    define_accessor(&proto, "responseType", Some(get), Some(set), ctx)?;

    let get = native_fn(ctx, "get timeout", 0, state, |this, _args, _state, _ctx| {
        let xhr_state = this_xhr(this)?;
        let s = xhr_state.borrow();
        Ok(BoaValue::from(s.timeout_ms as f64))
    });
    let set = native_fn(ctx, "set timeout", 1, state, |this, args, _state, _ctx| {
        let xhr_state = this_xhr(this)?;
        let value = args
            .first()
            .and_then(|v| v.as_number())
            .unwrap_or(0.0)
            .max(0.0) as u64;
        xhr_state.borrow_mut().timeout_ms = value;
        Ok(BoaValue::undefined())
    });
    define_accessor(&proto, "timeout", Some(get), Some(set), ctx)?;

    let get = native_fn(
        ctx,
        "get withCredentials",
        0,
        state,
        |this, _args, _state, _ctx| {
            let xhr_state = this_xhr(this)?;
        let s = xhr_state.borrow();
            Ok(js_bool(s.with_credentials))
        },
    );
    let set = native_fn(
        ctx,
        "set withCredentials",
        1,
        state,
        |this, args, _state, ctx| {
            let xhr_state = this_xhr(this)?;
            // Spec §3.5.4: throws `InvalidStateError` when the
            // state is not UNSENT / OPENED, or `send()` was
            // already invoked.
            let (ready, sent) = {
                let s = xhr_state.borrow();
                (s.ready_state, s.send_flag)
            };
            if (ready != 0 && ready != 1) || sent {
                return Err(invalid_state(ctx, 
                    "XMLHttpRequest.withCredentials: cannot change withCredentials once sent or past OPENED",
                ));
            }
            let value = args.first().map(|v| v.to_boolean()).unwrap_or(false);
            xhr_state.borrow_mut().with_credentials = value;
            Ok(BoaValue::undefined())
        },
    );
    define_accessor(&proto, "withCredentials", Some(get), Some(set), ctx)?;

    // `upload`: NOT implemented in Tier 1 — the property exists
    // and reads `undefined`, so `xhr.upload.addEventListener`
    // throws `TypeError` (honest absence, per the plan).
    let get = native_fn(ctx, "get upload", 0, state, |this, _args, state, ctx| {
        let xhr_state = this_xhr(this)?;
        // M169: `[SameObject]` — the upload object is created
        // lazily on first access and stored in `__veyra_refs`
        // (`__xhr_upload_<id>`), so every access returns the
        // same object. It shares the XHR's `XhrState`.
        let id = xhr_state.borrow().id;
        // NOTE: `get_from_refs` returns `Some(undefined)` for
        // a MISSING key (a property read on the refs object
        // never errors) — the stored object must be told apart
        // from the absent one explicitly.
        if let Some(v) = get_from_refs(state, &format!("__xhr_upload_{id}"), ctx) {
            if !v.is_undefined() {
                return Ok(v);
            }
        }
        let proto = match get_from_refs(state, "__xhr_upload_proto", ctx)
            .and_then(|v| v.as_object())
        {
            Some(proto) => proto,
            None => {
                return Err(type_error(
                    "XMLHttpRequestUpload prototype not installed",
                ));
            }
        };
        let obj = ObjectInitializer::with_native_data_and_proto(
            UploadData {
                state: xhr_state.clone(),
            },
            proto,
            ctx,
        )
        .build();
        store_in_refs(
            state,
            &format!("__xhr_upload_{id}"),
            BoaValue::from(obj.clone()),
            ctx,
        );
        Ok(BoaValue::from(obj))
    });
    define_accessor(&proto, "upload", Some(get), None, ctx)?;

    // `on*` handler properties.
    for (prop, event_type) in [
        ("onreadystatechange", "readystatechange"),
        ("onload", "load"),
        ("onerror", "error"),
        ("onabort", "abort"),
        ("ontimeout", "timeout"),
        ("onloadstart", "loadstart"),
        ("onprogress", "progress"),
        ("onloadend", "loadend"),
    ] {
        define_xhr_on_handler(&proto, ctx, state, prop, event_type)?;
    }

    // ReadyState constants on the prototype (so `xhr.UNSENT`
    // works) — and again on the constructor below.
    for (name, value) in XHR_CONSTANTS {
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

/// One `on*` handler property pair (`onreadystatechange`, …).
fn define_xhr_on_handler(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    prop: &str,
    event_type: &str,
) -> Result<(), JsError> {
    let event_type_owned = event_type.to_string();
    let get = native_fn(ctx, &format!("get {prop}"), 0, state, move |this, _args, state, ctx| {
        let xhr_state = this_xhr(this)?;
        let handler = xhr_state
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
            let xhr_state = this_xhr(this)?;
            let value = args.first().cloned().unwrap_or(BoaValue::undefined());
            set_xhr_on_handler(&xhr_state, state, &event_type_owned, &value, ctx);
            Ok(BoaValue::undefined())
        },
    );
    define_accessor(proto, prop, Some(get), Some(set), ctx)
}

/// ReadyState constants: `XMLHttpRequest.UNSENT` and
/// `xhr.UNSENT` (spec has both).
const XHR_CONSTANTS: [(&str, u8); 5] = [
    ("UNSENT", 0),
    ("OPENED", 1),
    ("HEADERS_RECEIVED", 2),
    ("LOADING", 3),
    ("DONE", 4),
];

/// The `XMLHttpRequest` constructor function: `new
/// XMLHttpRequest()` returns a fresh object carrying `XhrData` +
/// the XHR prototype. (A constructor that returns an object uses
/// that object, per spec — the `URL` constructor pattern.)
fn build_xhr_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsFunction, JsError> {
    let proto = build_xhr_proto(ctx, state)?;
    store_in_refs(state, "__xhr_proto", BoaValue::from(proto.clone()), ctx);

    let native = make_native(state, |_this, _args, state, ctx| {
        let id = crate::bindings::next_ref_id(state);
        let xhr_state = Rc::new(RefCell::new(XhrState {
            id,
            ..Default::default()
        }));
        let proto = match get_from_refs(state, "__xhr_proto", ctx).and_then(|v| v.as_object()) {
            Some(proto) => proto,
            None => {
                return Err(type_error(
                    "XMLHttpRequest prototype not installed",
                ));
            }
        };
        let obj =
            ObjectInitializer::with_native_data_and_proto(XhrData { state: xhr_state }, proto, ctx)
                .build();
        store_in_refs(
            state,
            &format!("__xhr_{id}"),
            BoaValue::from(obj.clone()),
            ctx,
        );
        Ok(BoaValue::from(obj))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("XMLHttpRequest")
        .length(0)
        .constructor(true)
        .build();
    // Point `XMLHttpRequest.prototype` at the methods object (and
    // its `constructor` back at the constructor), and define the
    // readyState constants on the constructor itself. A failed set
    // is ignored: instances still carry the right prototype; only
    // the `XMLHttpRequest.prototype.*` spelling would miss.
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let _ = ctor_obj.set(js_string!("prototype"), proto.clone(), false, ctx);
        for (name, value) in XHR_CONSTANTS {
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

/// Install the `XMLHttpRequest` global (called from
/// `install_globals`, next to the `URL` / `MutationObserver`
/// constructors).
pub(crate) fn install_xml_http_request(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    // M169: the upload prototype + abstract constructor
    // (`new XMLHttpRequestUpload()` throws `Illegal
    // constructor` — it has no constructor in the IDL).
    let upload_proto = build_upload_proto(ctx, state)?;
    store_in_refs(
        state,
        "__xhr_upload_proto",
        BoaValue::from(upload_proto.clone()),
        ctx,
    );
    let upload_ctor = crate::bindings::build_abstract_constructor(
        ctx,
        state,
        "XMLHttpRequestUpload",
        &upload_proto,
    )?;
    ctx.global_object()
        .set(
            js_string!("XMLHttpRequestUpload"),
            upload_ctor,
            false,
            ctx,
        )
        .map_err(|e| boa_error_to_js(&e, None))?;
    let ctor = build_xhr_constructor(ctx, state)?;
    ctx.global_object()
        .set(js_string!("XMLHttpRequest"), ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    Ok(())
}

/// Unit tests (M169): the pure upload-sequence helpers. The
/// module is `#[cfg(feature = "js")]` (lib.rs), so these are
/// js-gated like the rest of the file — the stub battery stays
/// at 75.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_values_zero_total_is_not_computable() {
        assert_eq!(
            crate::bindings::progress_event_values(0, 0),
            (0, 0, false)
        );
    }

    #[test]
    fn progress_values_nonzero_total_is_computable() {
        assert_eq!(
            crate::bindings::progress_event_values(5, 10),
            (5, 10, true)
        );
        assert_eq!(
            crate::bindings::progress_event_values(10, 10),
            (10, 10, true)
        );
    }

    #[test]
    fn upload_success_events_with_body() {
        assert_eq!(
            upload_success_events(true, false),
            vec!["loadstart", "progress", "load", "loadend"]
        );
    }

    #[test]
    fn upload_success_events_null_body_skips_loadstart() {
        assert_eq!(
            upload_success_events(true, true),
            vec!["progress", "load", "loadend"]
        );
    }

    #[test]
    fn upload_success_events_no_listeners() {
        assert!(upload_success_events(false, false).is_empty());
        assert!(upload_success_events(false, true).is_empty());
    }

    #[test]
    fn upload_error_events_with_body() {
        assert_eq!(
            upload_error_events(true, false),
            vec!["loadstart", "error", "loadend"]
        );
    }

    #[test]
    fn upload_error_events_null_body_is_silent() {
        assert!(upload_error_events(true, true).is_empty());
        assert!(upload_error_events(false, false).is_empty());
    }

    #[test]
    fn upload_has_listeners_counts_handlers_and_listeners() {
        let mut s = XhrState::default();
        assert!(!upload_has_listeners(&s));
        s.upload_listeners
            .entry("progress".to_string())
            .or_default()
            .push(ListenerEntry {
                ref_id: 1,
                capture: false,
                once: false,
                passive: false,
                abort_signal: None,
            });
        assert!(upload_has_listeners(&s));
        s.upload_listeners.clear();
        assert!(!upload_has_listeners(&s));
        s.upload_on_handlers.insert("load".to_string(), 2);
        assert!(upload_has_listeners(&s));
    }
}
