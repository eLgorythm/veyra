//! JavaScript-visible bindings: `window`, `document`, `console`,
//! timers, `location`, DOM wrappers, events, `fetch` + `URL`,
//! `MutationObserver` (M23), `requestAnimationFrame` +
//! `performance` (M35).
//!
//! The exposed global surface is FIXED (see `install_globals`):
//! `document`, `console`, `setTimeout`, `setInterval`,
//! `clearTimeout`, `clearInterval`, `queueMicrotask`, `location`
//! (read-only `{ href }`), `window` (the global object itself),
//! `fetch` (same-origin only, M8), `URL` (minimal constructor,
//! M8), `MutationObserver` (M23), `Event` / `CustomEvent` and
//! `window.addEventListener` / `removeEventListener` /
//! `dispatchEvent` (M24), `requestAnimationFrame` /
//! `cancelAnimationFrame` and `performance` (`{ now(),
//! timeOrigin }`, M35), `MouseEvent` / `window.getComputedStyle`
//! / `document.defaultView` / `Element.checkVisibility` /
//! `document.elementFromPoint` / `elementsFromPoint` (M37),
//! `KeyboardEvent` / `InputEvent` / `document.activeElement` /
//! `document.hasFocus()` / `Node.getRootNode()` /
//! `HTMLElement.focus()` / `blur()` / input `value` model
//! (M38), `Touch` / `TouchEvent` / `navigator`
//! (`{ maxTouchPoints }` only, M40), `localStorage` /
//! `sessionStorage` (M49), `Element` / `HTMLElement` /
//! `HTML*Element` + `document.createRange()` / `Range` (M54).
//! Deliberately ABSENT: `Notification` and hardware APIs
//! with no honest backing (share, mediaDevices,
//! serviceWorker, bluetooth…; geolocation exists since
//! M250 but only ever answers from an emulation override
//! or an honest error), and any
//! host-OS access (`fs`, `process`, `require`, `Buffer`).
//! Pages calling those names get a `ReferenceError`.
//!
//! ## `fetch()` honesty
//!
//! `fetch()` is synchronous under the hood (the host hook runs
//! inline, blocking the engine) and async to JS: it returns a
//! genuine `Promise` (via `Promise.resolve` / `Promise.reject`),
//! so `.then` / `await` reactions run on `drain_jobs` like any
//! other microtask. There are no concurrent in-flight fetches in
//! M8. Only `GET` and same-origin URLs are accepted; anything else
//! rejects with a `TypeError`. No CORS is implemented or claimed.
//!
//! ## GC safety
//!
//! `make_native` is the ONLY place in the crate that calls
//! `NativeFunction::from_closure` (unsafe: Boa's GC does not trace
//! closure bodies). The closure it builds captures exactly one
//! thing — `Rc<RefCell<HostState>>` — which holds no GC-managed
//! pointer (see `lib.rs`). Callbacks, listeners and wrappers are
//! never captured; they live as properties of the `__veyra_refs`
//! object and are looked up by numeric id inside the call.
//!
//! ## Argument conversion (simplified, documented)
//!
//! Missing arguments convert to `""` (WebIDL would convert
//! `undefined` to `"undefined"`); JS strings reach Rust via
//! `to_std_string_lossy`, so lone surrogates become U+FFFD.
//! `addEventListener` options accept a boolean (capture) or an
//! object (`{ capture, once }`).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use boa_engine::{
    js_string, Context, JsError as BoaError, JsNativeError, JsObject, JsString,
    JsValue as BoaValue, NativeFunction,
};
use boa_engine::object::{
    builtins::{JsArray, JsFunction, JsProxy},
    FunctionObjectBuilder, ObjectInitializer,
};
use boa_engine::property::{Attribute, PropertyDescriptor, PropertyKey};
use boa_engine::JsData;
use boa_gc::{custom_trace, Finalize, Trace};

use veyra_core::{encode_fragment, parse_url, VeyraUrl, VEYRA_USER_AGENT};
use veyra_css::CssValue;
use veyra_dom::{
    append_child, clone_node, composed_parent, descendants_inclusive, document_title, get_element_by_id,
    get_elements_by_tag_name, inner_html, insert_before, next_sibling, outer_html, parent_node,
    previous_sibling, remove_child, replace_child, root_of, shadow_host, text_content, DomError,
    Namespace, Node, NodeKind, NodeRef, ShadowMode,
};
use veyra_html::parse_fragment;
use veyra_style::{matches_selector_str, PropertyId};

use crate::collection_bindings::{
    cached_collection, fresh_collection, static_node_list, CollectionFilter, CollectionKind,
};
use crate::headers::{make_headers_object, HeadersData, HeadersGuard};
use crate::inner_text::computed_prop_string;
use crate::inner_text::inner_text;
use crate::storage::{origin_of, StorageKind, Store};

use crate::observer::{MutationEvent, MutationKind, MutationRecord};
use crate::runtime::{
    boa_error_to_js, AsyncFetchRequest, ConsoleEntry, ConsoleLevel, FetchResult, HistoryAction,
    HostState, ImageState,
    JsError, ListenerEntry, NavigateAction, Timer, TimerKind, TouchPoint,
};
use crate::CredentialsMode;

/// JS projection of a DOM node. Holds only a `NodeRef` (plain Rust);
/// the empty `Trace` impl is sound because no field is GC-managed.
#[derive(Debug)]
pub(crate) struct NodeData {
    pub node: NodeRef,
}

unsafe impl Trace for NodeData {
    custom_trace!(this, _mark, {});
}

impl Finalize for NodeData {}

impl JsData for NodeData {}

/// Mutable state of one dispatched JS `Event` object, shared
/// between the JS object (`EventData`) and the Rust dispatch walk
/// (`events.rs`). Holds only plain Rust data, so the empty `Trace`
/// impl is sound.
///
/// Window as a target (M24): window is not a node, so it cannot
/// live in `target` / `current_target` (`Option<NodeRef>`). The
/// `*_is_window` flags say the corresponding field IS the window
/// (the global object); when set, the `Option` is `None` and the
/// `target` / `currentTarget` accessors return the global object.
#[derive(Debug)]
pub(crate) struct EventState {
    pub event_type: String,
    pub bubbles: bool,
    pub cancelable: bool,
    pub default_prevented: bool,
    pub propagation_stopped: bool,
    /// M187: `stopImmediatePropagation` flag — distinct from
    /// `propagation_stopped`: the latter lets remaining
    /// listeners on the SAME object run (DOM Standard inner
    /// invoke), the former skips them too.
    pub immediate_propagation_stopped: bool,
    /// M187: DOM `eventPhase` (0 NONE, 1 CAPTURING, 2 AT_TARGET,
    /// 3 BUBBLING); 0 outside dispatch.
    pub event_phase: u8,
    /// M187: true for UA-dispatched events, false for
    /// script-constructed ones (even when script dispatches).
    pub is_trusted: bool,
    /// M187: `timeStamp`, ms since a process time origin
    /// captured at first event construction (close to the
    /// realm `performance` origin; monotonic, never negative).
    pub time_stamp: f64,
    /// M187: >0 while a passive listener for THIS event is on
    /// the stack; `preventDefault` is then a no-op.
    pub passive_depth: u32,
    /// M187: composedPath target for non-node dispatches with
    /// no id field (IndexedDB); cleared after dispatch.
    pub composed_path_target: Option<BoaValue>,
    pub target: Option<NodeRef>,
    pub current_target: Option<NodeRef>,
    /// `target` is the window (global object), not a node.
    pub target_is_window: bool,
    /// `current_target` is the window (global object), not a node.
    pub current_target_is_window: bool,
    /// `target` is an `XMLHttpRequest` (M81): XHR is not a node
    /// and not the window, so it cannot live in `target` /
    /// `current_target` (`Option<NodeRef>`). The id looks the
    /// object up in `__veyra_refs` (`__xhr_<id>`, like
    /// `__mo_<id>`). Stays set after the dispatch (spec: `target`
    /// is the target of the last dispatch).
    pub target_xhr_id: Option<u64>,
    /// Same, for `currentTarget` — cleared when the dispatch ends
    /// (spec: `currentTarget` is null after dispatch; `target`
    /// stays set).
    pub current_target_xhr_id: Option<u64>,
    /// `target` is a `WebSocket` (M82): same shape as the XHR
    /// fields — WS is not a node and not the window. The id
    /// looks the object up in `__veyra_refs` (`__ws_<id>`).
    pub target_ws_id: Option<u64>,
    /// Same, for `currentTarget` — cleared when the dispatch ends.
    pub current_target_ws_id: Option<u64>,
    /// `target` is an `EventSource` (M254): same shape; the
    /// id looks the object up in `__veyra_refs` (`__es_<id>`).
    pub target_es_id: Option<u64>,
    pub current_target_es_id: Option<u64>,
    /// `target` is an `AbortSignal` (M83): same shape as the
    /// XHR fields. The id looks the object up in `__veyra_refs`
    /// (`__abort_signal_<id>`).
    pub target_abort_signal_id: Option<u64>,
    /// Same, for `currentTarget` — cleared when the dispatch ends.
    pub current_target_abort_signal_id: Option<u64>,
    /// `target` is a `FileReader` (M83): same shape. The id
    /// looks the object up in `__veyra_refs`
    /// (`__filereader_<id>`).
    pub target_filereader_id: Option<u64>,
    /// Same, for `currentTarget` — cleared when the dispatch ends.
    pub current_target_filereader_id: Option<u64>,
    /// `target` is a `Worker` (M120): same shape as the XHR /
    /// WS fields — a Worker is not a node and not the window.
    /// The id looks the object up in `__veyra_refs`
    /// (`__worker_<id>`).
    pub target_worker_id: Option<u64>,
    /// Same, for `currentTarget` — cleared when the dispatch ends.
    pub current_target_worker_id: Option<u64>,
    /// `target` is an `XMLHttpRequestUpload` (M169): same shape
    /// as the XHR fields — the upload object is not a node and
    /// not the window. The id is the OWNING XHR's id (the
    /// upload object shares the XHR's `XhrState`); it looks the
    /// object up in `__veyra_refs` (`__xhr_upload_<id>`).
    pub target_upload_id: Option<u64>,
    /// Same, for `currentTarget` — cleared when the dispatch ends.
    pub current_target_upload_id: Option<u64>,
    /// `target` is a `MessagePort` (M193): same shape — the
    /// id looks the wrapper up in `__veyra_refs` (`__port_<id>`).
    pub target_port_id: Option<u64>,
    /// Same, for `currentTarget` — cleared when the dispatch ends.
    pub current_target_port_id: Option<u64>,
    /// `target` is a `MediaQueryList` (M232): refs `__mql_<id>`.
    pub target_mql_id: Option<u64>,
    /// Same, for `currentTarget`.
    pub current_target_mql_id: Option<u64>,
    /// `target` is a plain `EventTarget` (M234): refs
    /// `__event_target_<id>`.
    pub target_event_target_id: Option<u64>,
    /// Same, for `currentTarget`.
    pub current_target_event_target_id: Option<u64>,
    /// `composed` init flag (M24; observed since M180 — the
    /// dispatch path crosses shadow boundaries only when set).
    pub composed: bool,
    /// The dispatch path (M180), target first, set by the walk
    /// for `composedPath()` and cleared by `finish` (spec:
    /// `composedPath()` is empty outside dispatch).
    pub path: Vec<NodeRef>,
    /// The path reaches the window (its top is the document).
    pub path_includes_window: bool,
    /// True while this event is being dispatched; re-dispatching
    /// it then throws InvalidStateError (M24).
    pub dispatching: bool,
    /// M128: the `window.onerror` report for an `error` event
    /// dispatched by `call_window_onerror` — `None` for every
    /// other event. When present, `run_window_phase` calls the
    /// live window `onerror` entry with the five arguments
    /// `(message, filename, lineno, colno, error)` instead of
    /// the event object, and a `true` return cancels the event.
    /// The `error` value is the thrown JS value when one exists,
    /// else `undefined` (never fabricated). Lives only for the
    /// duration of the dispatch — the same synchronous pass as
    /// the `eval` completion value, not a retention mechanism.
    pub error_report: Option<ErrorReport>,
    /// `MouseEvent` coordinates / button state (M37). Plain
    /// `Event` / `CustomEvent` instances carry the defaults
    /// (0 / 0 / null) and never expose them — only the
    /// `MouseEvent.prototype` accessors read these fields, so a
    /// plain event's `clientX` stays `undefined`, as in Chrome.
    pub mouse_client_x: f64,
    pub mouse_client_y: f64,
    pub mouse_screen_x: f64,
    pub mouse_screen_y: f64,
    pub mouse_button: i32,
    pub mouse_buttons: u32,
    pub mouse_detail: f64,
    pub mouse_related_target: Option<NodeRef>,
    /// `MouseEvent` modifier / movement / offset / page state
    /// (M235). `mouse_offset_*` / `mouse_page_*` are `None`
    /// when the init dict did not carry them: the accessors
    /// then derive offset from the dispatch target's border
    /// box (layout hook) and page from client + document
    /// scroll, falling back to the client coordinates.
    pub mouse_ctrl: bool,
    pub mouse_shift: bool,
    pub mouse_alt: bool,
    pub mouse_meta: bool,
    pub mouse_movement_x: f64,
    pub mouse_movement_y: f64,
    pub mouse_offset_x: Option<f64>,
    pub mouse_offset_y: Option<f64>,
    pub mouse_page_x: Option<f64>,
    pub mouse_page_y: Option<f64>,
    /// `KeyboardEvent` key / code / modifier state (M38). Only
    /// the `KeyboardEvent.prototype` accessors read these fields
    /// — a plain event's `key` stays `undefined`, as in Chrome.
    pub keyboard_key: String,
    pub keyboard_code: String,
    pub keyboard_key_code: i32,
    pub keyboard_char_code: i32,
    pub keyboard_location: i32,
    pub keyboard_repeat: bool,
    pub keyboard_ctrl: bool,
    pub keyboard_shift: bool,
    pub keyboard_alt: bool,
    pub keyboard_meta: bool,
    /// `InputEvent` payload (M38). `input_data` is `None` → the
    /// `data` accessor reads `null` (deletions and
    /// `insertLineBreak` carry no data). Only the
    /// `InputEvent.prototype` accessors read these fields.
    pub input_data: Option<String>,
    pub input_type: String,
    pub input_composing: bool,
    /// `TouchEvent` touch lists + modifier flags (M40). Plain
    /// data (`TouchPoint` holds no GC-managed pointer), read
    /// only by the `TouchEvent.prototype` accessors, which build
    /// fresh `Touch` objects from them on every read. A plain
    /// event's `touches` stays `undefined`, as in Chrome.
    pub touch_touches: Vec<TouchPoint>,
    pub touch_target_touches: Vec<TouchPoint>,
    pub touch_changed_touches: Vec<TouchPoint>,
    pub touch_alt_key: bool,
    pub touch_ctrl_key: bool,
    pub touch_meta_key: bool,
    pub touch_shift_key: bool,
}

/// M128: the payload of a `window.onerror` report (WHATWG HTML
/// §8.1.4.6 "report an exception"). `lineno`/`colno` are 1-based,
/// exactly as Boa reports them. `error` is the thrown JS value
/// when one exists, else `undefined`.
#[derive(Debug, Clone)]
pub(crate) struct ErrorReport {
    pub message: String,
    pub filename: String,
    pub lineno: u32,
    pub colno: u32,
    pub error: BoaValue,
}

/// M187: process time origin for `Event.timeStamp`.
fn event_time_stamp_ms() -> f64 {
    use std::sync::OnceLock;
    use std::time::Instant;
    static ORIGIN: OnceLock<Instant> = OnceLock::new();
    ORIGIN.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.0
}

impl EventState {
    /// M187: begin a target-only (non-node) dispatch: phase
    /// AT_TARGET, stop flags cleared (re-dispatch starts clean).
    pub(crate) fn begin_target_dispatch(&mut self) {
        self.dispatching = true;
        self.event_phase = 2;
        self.propagation_stopped = false;
        self.immediate_propagation_stopped = false;
    }
    /// M187: end a target-only dispatch.
    pub(crate) fn end_target_dispatch(&mut self) {
        self.dispatching = false;
        self.event_phase = 0;
        self.composed_path_target = None;
    }
    /// Fresh state for a not-yet-dispatched event. The single
    /// construction point (M37): the mouse fields default to
    /// zero / null here, and only the `MouseEvent` constructor
    /// and `BoaRuntime::dispatch_mouse_event` override them.
    /// The keyboard / input fields (M38) follow the same rule.
    pub(crate) fn new(
        event_type: String,
        bubbles: bool,
        cancelable: bool,
        composed: bool,
    ) -> Self {
        EventState {
            event_type,
            bubbles,
            cancelable,
            default_prevented: false,
            propagation_stopped: false,
            immediate_propagation_stopped: false,
            event_phase: 0,
            is_trusted: false,
            time_stamp: event_time_stamp_ms(),
            passive_depth: 0,
            composed_path_target: None,
            target: None,
            current_target: None,
            target_is_window: false,
            current_target_is_window: false,
            target_xhr_id: None,
            current_target_xhr_id: None,
            target_ws_id: None,
            current_target_ws_id: None,
            target_es_id: None,
            current_target_es_id: None,
            target_abort_signal_id: None,
            current_target_abort_signal_id: None,
            target_filereader_id: None,
            current_target_filereader_id: None,
            target_worker_id: None,
            current_target_worker_id: None,
            target_upload_id: None,
            current_target_upload_id: None,
            target_port_id: None,
            current_target_port_id: None,
            target_mql_id: None,
            current_target_mql_id: None,
            target_event_target_id: None,
            current_target_event_target_id: None,
            composed,
            path: Vec::new(),
            path_includes_window: false,
            dispatching: false,
            error_report: None,
            mouse_client_x: 0.0,
            mouse_client_y: 0.0,
            mouse_screen_x: 0.0,
            mouse_screen_y: 0.0,
            mouse_button: 0,
            mouse_buttons: 0,
            mouse_detail: 0.0,
            mouse_related_target: None,
            mouse_ctrl: false,
            mouse_shift: false,
            mouse_alt: false,
            mouse_meta: false,
            mouse_movement_x: 0.0,
            mouse_movement_y: 0.0,
            mouse_offset_x: None,
            mouse_offset_y: None,
            mouse_page_x: None,
            mouse_page_y: None,
            keyboard_key: String::new(),
            keyboard_code: String::new(),
            keyboard_key_code: 0,
            keyboard_char_code: 0,
            keyboard_location: 0,
            keyboard_repeat: false,
            keyboard_ctrl: false,
            keyboard_shift: false,
            keyboard_alt: false,
            keyboard_meta: false,
            input_data: None,
            input_type: String::new(),
            input_composing: false,
            touch_touches: Vec::new(),
            touch_target_touches: Vec::new(),
            touch_changed_touches: Vec::new(),
            touch_alt_key: false,
            touch_ctrl_key: false,
            touch_meta_key: false,
            touch_shift_key: false,
        }
    }
}

#[derive(Debug)]
pub(crate) struct EventData {
    pub state: Rc<RefCell<EventState>>,
}

unsafe impl Trace for EventData {
    custom_trace!(this, _mark, {});
}

impl Finalize for EventData {}

impl JsData for EventData {}

/// JS projection of a `MutationObserver` (M23). Holds only the Rust
/// observer id; the callback lives in `__veyra_refs` under
/// `__cb_<ref>` and the observer object itself under `__mo_<id>`,
/// so the empty `Trace` impl is sound.
#[derive(Debug)]
pub(crate) struct ObserverData {
    pub id: u64,
}

unsafe impl Trace for ObserverData {
    custom_trace!(this, _mark, {});
}

impl Finalize for ObserverData {}

impl JsData for ObserverData {}

/// JS projection of a `VeyraUrl` (the minimal `URL` object, M8).
/// The URL is shared (`Rc`) so `URL.searchParams` can mutate
/// the query live (M83 §0.3) — the params object holds the same
/// `Rc`. Holds only plain Rust data, so the empty `Trace` impl
/// is sound.
#[derive(Debug)]
pub(crate) struct UrlData {
    pub url: Rc<RefCell<VeyraUrl>>,
    /// Ref id; the live params object (if any) is cached in
    /// `__veyra_refs` as `__urlsearchparams_<id>`.
    pub id: u64,
}

unsafe impl Trace for UrlData {
    custom_trace!(this, _mark, {});
}

impl Finalize for UrlData {}

impl JsData for UrlData {}

/// JS projection of a `fetch()` response body (M8). Holds only
/// plain Rust data, so the empty `Trace` impl is sound.
#[derive(Debug)]
/// Native state of a `Response` object. M152: besides the body
/// it now carries the scalar fields + header list `clone()` needs
/// (option (a) in the M152 plan — `ResponseData` is the native
/// home for response state, so `clone()` never re-reads JS
/// properties). The `headers` data property on the object is a
/// fresh `Headers` wrapper built from this list per call.
/// M167: the body is `Option<Vec<u8>>` (`None` = null body, per
/// Fetch §5.3 — a null body resolves empty WITHOUT disturbing)
/// and `used` is the disturbed flag (`bodyUsed`): `Cell` so the
/// consume helper can mark it through a shared `&ResponseData`.
pub(crate) struct ResponseData {
    pub body: Option<Vec<u8>>,
    /// The disturbed flag — `true` once `text()` / `json()` has
    /// consumed a non-null body. A null body never sets it.
    pub used: Cell<bool>,
    /// M253: refs id of the cached `body` ReadableStream
    /// (0 = not created; stream over buffered bytes).
    pub body_stream: Cell<u64>,
    /// The projected status (0 for an opaque filtered response).
    pub status: u16,
    /// M170: the projected `statusText`. Fetch responses
    /// derive it from the reason-phrase table
    /// (`build_response_object` with `status_text: None`);
    /// constructed responses carry the explicit
    /// `init.statusText` (default `""` — NOT the reason
    /// phrase: `new Response(null, {status: 200}).statusText
    /// === ""`). `clone()` preserves it.
    pub status_text: String,
    /// The projected `url` ("" for opaque).
    pub url: String,
    /// The projected `type` ("basic" | "cors" | "opaque").
    pub response_type: String,
    /// M152: `Response.redirected` (Fetch §5.5) — false for
    /// opaque (its URL list is « »).
    pub redirected: bool,
    /// The projected header list (already CORS-filtered for a
    /// `cors` response; empty for opaque).
    pub headers: Vec<(String, String)>,
    /// M170: the guard of the `headers` object
    /// (`Immutable` for fetch responses + `error()` /
    /// `redirect()`, `Response` for constructed ones) —
    /// `clone()` preserves it.
    pub headers_guard: HeadersGuard,
}

unsafe impl Trace for ResponseData {
    custom_trace!(this, _mark, {});
}

impl Finalize for ResponseData {}

impl JsData for ResponseData {}

// M166: `HeadersData` moved to `crate::headers` (the `Headers`
// class lives there now, with its guard).

// ---------------------------------------------------------------------------
// Native-function construction (the single `from_closure` choke point)
// ---------------------------------------------------------------------------

/// Build a `NativeFunction` whose closure captures ONLY the shared
/// `HostState`.
///
/// # Safety
///
/// `NativeFunction::from_closure` is `unsafe` because Boa's GC does
/// not trace closure bodies: a closure capturing a GC-managed value
/// (`JsValue`/`JsObject`/`JsString`) could use it after collection.
/// The closure built here captures exactly one value,
/// `Rc<RefCell<HostState>>`, which contains no GC-managed pointer
/// (`HostState::refs` holds clones of objects reachable from the JS
/// global, i.e. traced by the GC from its own roots; everything
/// else in it is plain Rust data). This function is one of three
/// places in the crate that calls `from_closure` (the others are
/// `make_native_id`, which additionally captures a plain `u64`,
/// and the `import.meta.resolve` binding in `loader.rs`, which
/// captures only a plain `Option<String>`).
pub(crate) fn make_native<F>(state: &Rc<RefCell<HostState>>, f: F) -> NativeFunction
where
    F: Fn(&BoaValue, &[BoaValue], &Rc<RefCell<HostState>>, &mut Context) -> Result<BoaValue, BoaError>
        + 'static,
{
    let state = state.clone();
    let closure = move |this: &BoaValue, args: &[BoaValue], ctx: &mut Context| {
        // M251: custom-element reactions drain synchronously
        // after the native call that caused them.
        if state.borrow().ce_active.get() {
            let prev = crate::custom_elements::install_sink(&state);
            let result = f(this, args, &state, ctx);
            crate::custom_elements::process_all(&state, ctx);
            crate::custom_elements::restore_sink(prev);
            result
        } else {
            f(this, args, &state, ctx)
        }
    };
    // SAFETY: see the doc comment above — the closure captures only
    // `Rc<RefCell<HostState>>`, which holds no GC-managed values.
    unsafe { NativeFunction::from_closure(closure) }
}

/// Build a `NativeFunction` whose closure captures the shared
/// `HostState` plus one plain `u64` id (used by the deferred-
/// promise executor, which needs to know its resolver id).
///
/// # Safety
///
/// Same invariant as `make_native`: a `u64` is plain data, not
/// a GC-managed value, so the closure still captures nothing
/// the GC could collect.
pub(crate) fn make_native_id<F>(state: &Rc<RefCell<HostState>>, id: u64, f: F) -> NativeFunction
where
    F: Fn(&BoaValue, &[BoaValue], &Rc<RefCell<HostState>>, u64, &mut Context) -> Result<BoaValue, BoaError>
        + 'static,
{
    let state = state.clone();
    let closure = move |this: &BoaValue, args: &[BoaValue], ctx: &mut Context| {
        if state.borrow().ce_active.get() {
            let prev = crate::custom_elements::install_sink(&state);
            let result = f(this, args, &state, id, ctx);
            crate::custom_elements::process_all(&state, ctx);
            crate::custom_elements::restore_sink(prev);
            result
        } else {
            f(this, args, &state, id, ctx)
        }
    };
    // SAFETY: see `make_native` — the closure captures only
    // `Rc<RefCell<HostState>>` and a plain `u64`.
    unsafe { NativeFunction::from_closure(closure) }
}



/// M244: per-thread cache of JsString for install-time names.
/// Install creates ~2.4k native functions and ~1.9k property
/// keys per realm, almost all from a bounded set of static
/// names; `JsString::from(&str)` allocates+copies each time.
/// Strings are immutable and equality is by value, so sharing
/// one JsString across realms is unobservable. Bounded: names
/// longer than 64 bytes or a full cache bypass it (dynamic
/// keys like `__cb_<id>` stay uncached once full).
pub(crate) fn cached_js_string(name: &str) -> JsString {
    use std::collections::HashMap;
    use std::hash::{BuildHasherDefault, Hasher};
    // FxHash-style hasher: SipHash in debug costs more than
    // the allocation this cache saves.
    #[derive(Default)]
    struct FastHasher(u64);
    impl Hasher for FastHasher {
        fn write(&mut self, bytes: &[u8]) {
            for &b in bytes {
                self.0 = (self.0.rotate_left(5) ^ b as u64).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
            }
        }
        fn finish(&self) -> u64 {
            self.0
        }
    }
    thread_local! {
        static CACHE: RefCell<HashMap<Box<str>, JsString, BuildHasherDefault<FastHasher>>> =
            RefCell::new(HashMap::default());
    }
    if name.len() > 64 {
        return JsString::from(name);
    }
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(s) = cache.get(name) {
            return s.clone();
        }
        let s = JsString::from(name);
        if cache.len() < 8192 {
            cache.insert(name.into(), s.clone());
        }
        s
    })
}

/// M244 install profiler: env-gated (`VEYRA_PROFILE_INSTALL=1`),
/// zero cost when off beyond one cached atomic load per call.
pub(crate) fn prof_install(label: &str, t: &mut std::time::Instant) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static ON: AtomicBool = AtomicBool::new(false);
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| {
        ON.store(
            std::env::var_os("VEYRA_PROFILE_INSTALL").is_some(),
            Ordering::Relaxed,
        );
    });
    if ON.load(Ordering::Relaxed) {
        eprintln!("[prof-install] {label}: {:.2}ms", t.elapsed().as_secs_f64() * 1e3);
    }
    *t = std::time::Instant::now();
}

/// Build a named `JsFunction` from a binding closure.
pub(crate) fn native_fn<F>(ctx: &mut Context, name: &str, length: usize, state: &Rc<RefCell<HostState>>, f: F) -> JsFunction
where
    F: Fn(&BoaValue, &[BoaValue], &Rc<RefCell<HostState>>, &mut Context) -> Result<BoaValue, BoaError>
        + 'static,
{
    FunctionObjectBuilder::new(ctx.realm(), make_native(state, f))
        .name(cached_js_string(name))
        .length(length)
        .build()
}

/// Build a named `JsFunction` from a binding closure that also
/// captures one plain `u64` id (M179: the frame id a
/// `contentWindow.location` accessor addresses).
pub(crate) fn native_fn_id<F>(
    ctx: &mut Context,
    name: &str,
    length: usize,
    state: &Rc<RefCell<HostState>>,
    id: u64,
    f: F,
) -> JsFunction
where
    F: Fn(&BoaValue, &[BoaValue], &Rc<RefCell<HostState>>, u64, &mut Context) -> Result<BoaValue, BoaError>
        + 'static,
{
    FunctionObjectBuilder::new(ctx.realm(), make_native_id(state, id, f))
        .name(cached_js_string(name))
        .length(length)
        .build()
}

/// Add a method to an object. Failures are impossible on the fresh
/// ordinary objects built here, so they are ignored deliberately.
pub(crate) fn set_method(
    obj: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    name: &str,
    length: usize,
    f: impl Fn(&BoaValue, &[BoaValue], &Rc<RefCell<HostState>>, &mut Context) -> Result<BoaValue, BoaError>
        + 'static,
) {
    let func = native_fn(ctx, name, length, state, f);
    // M244: direct insert with the exact descriptor
    // `obj.set` creates for a fresh key (writable,
    // enumerable, configurable) — install targets are fresh
    // host protos, so OrdinarySet's proto-chain setter walk
    // is pure overhead here.
    let desc = PropertyDescriptor::builder()
        .value(BoaValue::from(func))
        .writable(true)
        .enumerable(true)
        .configurable(true)
        .build();
    obj.insert_property(cached_js_string(name), desc);
}

/// Define an accessor property (`get` and/or `set`).
pub(crate) fn define_accessor(
    obj: &JsObject,
    name: &str,
    get: Option<JsFunction>,
    set: Option<JsFunction>,
    _ctx: &mut Context,
) -> Result<(), JsError> {
    // Both accessor fields must be PRESENT (undefined when
    // absent): insert_property stores the descriptor as-is,
    // unlike define_property_or_throw which completes it —
    // a missing [[set]] field panics Boa on assignment to a
    // get-only accessor (modern-probe, M244 regression run).
    let desc = PropertyDescriptor::builder()
        .get(get.map(BoaValue::from).unwrap_or_else(BoaValue::undefined))
        .set(set.map(BoaValue::from).unwrap_or_else(BoaValue::undefined))
        .enumerable(true)
        .configurable(true)
        .build();
    // M244: direct insert; install targets are fresh host
    // objects (see set_method). Descriptor is unchanged.
    obj.insert_property(cached_js_string(name), desc);
    Ok(())
}

/// Define an accessor property with explicit
/// enumerability / configurability (M162: the form
/// indexed properties are enumerable + non-configurable
/// like Chrome's, the named ones non-enumerable +
/// configurable — `define_accessor`'s fixed
/// enumerable+configurable pair cannot express either).
pub(crate) fn define_accessor_full(
    obj: &JsObject,
    name: &str,
    get: Option<JsFunction>,
    set: Option<JsFunction>,
    enumerable: bool,
    configurable: bool,
    _ctx: &mut Context,
) -> Result<(), JsError> {
    let desc = PropertyDescriptor::builder()
        .get(get.map(BoaValue::from).unwrap_or_else(BoaValue::undefined))
        .set(set.map(BoaValue::from).unwrap_or_else(BoaValue::undefined))
        .enumerable(enumerable)
        .configurable(configurable)
        .build();
    obj.insert_property(cached_js_string(name), desc);
    Ok(())
}

/// Define a data property.
pub(crate) fn define_data(
    obj: &JsObject,
    name: &str,
    value: BoaValue,
    writable: bool,
    enumerable: bool,
    configurable: bool,
    _ctx: &mut Context,
) -> Result<(), JsError> {
    let desc = PropertyDescriptor::builder()
        .value(value)
        .writable(writable)
        .enumerable(enumerable)
        .configurable(configurable)
        .build();
    obj.insert_property(cached_js_string(name), desc);
    Ok(())
}

/// Set a reflected content attribute (M162, WHATWG
/// "reflect"): an empty value REMOVES the attribute,
/// anything else sets it. Records the MutationObserver
/// attributes record when the value actually changes (the
/// `input.type`-setter pattern) and marks the document
/// mutated. The older reflections (`form.action` /
/// `method` / `enctype`) set unconditionally without a
/// record — pre-existing, not changed here.
fn set_reflected_attribute(
    node: &NodeRef,
    name: &str,
    value: &str,
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) {
    let old_value = node.borrow().get_attribute(name).map(|v| v.to_string());
    if value.is_empty() {
        node.borrow_mut().remove_attribute(name);
    } else {
        node.borrow_mut().set_attribute(name, value);
    }
    mark_mutated(state);
    let new_value = node.borrow().get_attribute(name).map(|v| v.to_string());
    if old_value != new_value {
        record_dom_mutation(
            state,
            ctx,
            MutationEvent::Attributes {
                target: node.clone(),
                name: name.to_string(),
                old_value,
            },
        );
    }
}

// ---------------------------------------------------------------------------
// Errors and argument conversion
// ---------------------------------------------------------------------------

pub(crate) fn type_error(message: impl Into<String>) -> BoaError {
    BoaError::from_native(JsNativeError::typ().with_message(message.into()))
}

pub(crate) fn syntax_error(message: impl Into<String>) -> BoaError {
    BoaError::from_native(JsNativeError::syntax().with_message(message.into()))
}

/// A `RangeError` (M170: `Response` status outside 200–599,
/// `Response.redirect` with a non-redirect status).
pub(crate) fn range_error(message: impl Into<String>) -> BoaError {
    BoaError::from_native(JsNativeError::range().with_message(message.into()))
}

/// Whether a constructor's native function was invoked
/// with `new` (M170): a plain call has `this` = the global
/// object (sloppy) or `undefined` (strict); a `new` call
/// has a fresh instance. Boa's `constructor(true)` flag
/// does NOT enforce this for native functions — only class
/// constructors get the "cannot be invoked without 'new'"
/// error — so the `Request` / `Response` constructors
/// check it themselves.
pub(crate) fn called_with_new(this: &BoaValue, ctx: &mut Context) -> bool {
    if this.is_undefined() {
        return false;
    }
    match this.as_object() {
        Some(obj) => obj != ctx.global_object(),
        None => false,
    }
}

/// Build a real `Error` object with an own `name` (the M83
/// `abort_error` shape; module-local copy of the crypto/canvas
/// helper — M86 needs it for `createElementNS` errors).
/// `pub(crate)` (M147): the media `play()` rejection needs
/// the same named error as its promise reason.
///
/// M175: a DOMException name routes to a real `DOMException`
/// instance instead (see `is_dom_exception_name`) — every
/// DOMException-named throw in the engine is a real
/// `DOMException` now, not a named `Error`. Pure-JS names
/// (`TypeError`, `RangeError`, `SyntaxError`, …) keep the
/// old shape.
pub(crate) fn named_error(ctx: &mut Context, name: &str, message: &str) -> Result<BoaValue, BoaError> {
    if is_dom_exception_name(name) {
        return construct_dom_exception(ctx, name, message);
    }
    let error_ctor = ctx.intrinsics().constructors().error().constructor();
    let Some(func) = JsFunction::from_object(error_ctor) else {
        return Err(type_error("Error constructor missing"));
    };
    let obj = func.construct(&[js_str(message)], None, ctx)?;
    let _ = obj.set(js_string!("name"), js_str(name), false, ctx);
    Ok(BoaValue::from(obj))
}

/// Throw a named `Error` (via `from_opaque`, so the thrown
/// value's `.name` reads as the spec name).
pub(crate) fn throw_named(ctx: &mut Context, name: &str, message: &str) -> BoaError {
    match named_error(ctx, name, message) {
        Ok(value) => BoaError::from_opaque(value),
        Err(e) => e,
    }
}

/// The legacy `code` for a `DOMException` name (WebIDL §4.4
/// names table), or 0 when the name has no entry. The table
/// is the constructor's `code` source too — `code` is never
/// stored, it is computed from `name` on every read.
pub(crate) fn dom_exception_code(name: &str) -> u16 {
    match name {
        "IndexSizeError" => 1,
        "DOMStringSizeError" => 2,
        "HierarchyRequestError" => 3,
        "WrongDocumentError" => 4,
        "InvalidCharacterError" => 5,
        "NoDataAllowedError" => 6,
        "NoModificationAllowedError" => 7,
        "NotFoundError" => 8,
        "NotSupportedError" => 9,
        "InUseAttributeError" => 10,
        "InvalidStateError" => 11,
        "SyntaxError" => 12,
        "InvalidModificationError" => 13,
        "NamespaceError" => 14,
        "InvalidAccessError" => 15,
        "ValidationError" => 16,
        "TypeMismatchError" => 17,
        "SecurityError" => 18,
        "NetworkError" => 19,
        "AbortError" => 20,
        "URLMismatchError" => 21,
        "QuotaExceededError" => 22,
        "TimeoutError" => 23,
        "InvalidNodeTypeError" => 24,
        "DataCloneError" => 25,
        _ => 0,
    }
}

/// The 25 legacy `*_ERR` constants (`DOMException.INDEX_SIZE_ERR`
/// etc.), in table order.
pub(crate) const DOM_EXCEPTION_CONSTANTS: [(&str, u16); 25] = [
    ("INDEX_SIZE_ERR", 1),
    ("DOMSTRING_SIZE_ERR", 2),
    ("HIERARCHY_REQUEST_ERR", 3),
    ("WRONG_DOCUMENT_ERR", 4),
    ("INVALID_CHARACTER_ERR", 5),
    ("NO_DATA_ALLOWED_ERR", 6),
    ("NO_MODIFICATION_ALLOWED_ERR", 7),
    ("NOT_FOUND_ERR", 8),
    ("NOT_SUPPORTED_ERR", 9),
    ("INUSE_ATTRIBUTE_ERR", 10),
    ("INVALID_STATE_ERR", 11),
    ("SYNTAX_ERR", 12),
    ("INVALID_MODIFICATION_ERR", 13),
    ("NAMESPACE_ERR", 14),
    ("INVALID_ACCESS_ERR", 15),
    ("VALIDATION_ERR", 16),
    ("TYPE_MISMATCH_ERR", 17),
    ("SECURITY_ERR", 18),
    ("NETWORK_ERR", 19),
    ("ABORT_ERR", 20),
    ("URL_MISMATCH_ERR", 21),
    ("QUOTA_EXCEEDED_ERR", 22),
    ("TIMEOUT_ERR", 23),
    ("INVALID_NODE_TYPE_ERR", 24),
    ("DATA_CLONE_ERR", 25),
];

/// Whether `name` is a `DOMException` name — i.e. a throw
/// with this name must be a real `DOMException`, not a named
/// `Error`. The 25 legacy names plus the non-legacy names
/// the engine throws (`DataError`, `ConstraintError`,
/// `VersionError`, `ReadOnlyError`, `OperationError` — all
/// valid `DOMException` names with legacy code 0).
///
/// `SyntaxError` is deliberately NOT in this set even though
/// it is legacy-table row 12: it is also a JS built-in, and
/// every `SyntaxError` throw site in the engine (location
/// URL parsing, XPath parse/evaluate failures) is a pure-JS
/// throw — the plan pins that shape, and the M174 gate pins
/// the `assign("http://")` name. `new DOMException("m",
/// "SyntaxError")` still reports `code` 12 (that path uses
/// `dom_exception_code`, not this set).
pub(crate) fn is_dom_exception_name(name: &str) -> bool {
    matches!(
        name,
        "IndexSizeError"
            | "DOMStringSizeError"
            | "HierarchyRequestError"
            | "WrongDocumentError"
            | "InvalidCharacterError"
            | "NoDataAllowedError"
            | "NoModificationAllowedError"
            | "NotFoundError"
            | "NotSupportedError"
            | "InUseAttributeError"
            | "InvalidStateError"
            | "InvalidModificationError"
            | "NamespaceError"
            | "InvalidAccessError"
            | "ValidationError"
            | "TypeMismatchError"
            | "SecurityError"
            | "NetworkError"
            | "AbortError"
            | "URLMismatchError"
            | "QuotaExceededError"
            | "TimeoutError"
            | "InvalidNodeTypeError"
            | "DataCloneError"
            | "DataError"
            | "ConstraintError"
            | "VersionError"
            | "ReadOnlyError"
            | "OperationError"
            | "NotAllowedError"
    )
}

/// Build a real `DOMException` instance with the given
/// name/message (M175, WebIDL §4.4). The prototype is looked
/// up from the realm's global `DOMException` at call time —
/// never captured in a `make_native` closure (M169 rule) and
/// never threaded through helper signatures that lack `ctx`:
/// the global is installed by `install_globals` /
/// `install_worker_globals` before any binding can throw.
/// The instance is a plain object on `DOMException.prototype`
/// (NOT on `Error.prototype` — a `DOMException` is not an
/// `Error`, `instanceof Error === false`); `name`/`message`
/// live as the non-enumerable own properties the prototype
/// getters read, plus a `__dom_exception` brand the getters
/// check. `code` is computed from `name` by the getter, never
/// stored.
///
/// Falls back to the pre-M175 named `Error` when the global
/// lookup fails (a realm without `DOMException` installed, or
/// a page-overwritten global) — the name and message still
/// travel, only `instanceof DOMException` is lost. A throw
/// must never fail because the exception object could not be
/// built.
pub(crate) fn construct_dom_exception(
    ctx: &mut Context,
    name: &str,
    message: &str,
) -> Result<BoaValue, BoaError> {
    let proto = ctx
        .global_object()
        .get(js_string!("DOMException"), ctx)
        .ok()
        .and_then(|v| v.as_object())
        .and_then(|ctor| ctor.get(js_string!("prototype"), ctx).ok())
        .and_then(|v| v.as_object());
    let Some(proto) = proto else {
        return named_error_fallback(ctx, name, message);
    };
    let obj = JsObject::from_proto_and_data(Some(proto), ());
    let _ = define_data(&obj, "__name", js_str(name), true, false, true, ctx);
    let _ = define_data(&obj, "__message", js_str(message), true, false, true, ctx);
    let _ = define_data(&obj, "__dom_exception", js_bool(true), true, false, true, ctx);
    Ok(BoaValue::from(obj))
}

/// The pre-M175 named-`Error` shape, kept as the
/// `construct_dom_exception` fallback only (never called
/// directly by bindings — use `named_error` / `throw_named`).
fn named_error_fallback(
    ctx: &mut Context,
    name: &str,
    message: &str,
) -> Result<BoaValue, BoaError> {
    let error_ctor = ctx.intrinsics().constructors().error().constructor();
    let Some(func) = JsFunction::from_object(error_ctor) else {
        return Err(type_error("Error constructor missing"));
    };
    let obj = func.construct(&[js_str(message)], None, ctx)?;
    let _ = obj.set(js_string!("name"), js_str(name), false, ctx);
    Ok(BoaValue::from(obj))
}

/// Throw a real `DOMException` (via `from_opaque`, so the
/// thrown value reads as the spec name with the spec
/// `message`, and `instanceof DOMException === true` while
/// `instanceof Error === false`). The one shared helper for
/// every DOMException-named throw site (M175 §1.4).
pub(crate) fn throw_dom_exception(
    ctx: &mut Context,
    name: &str,
    message: &str,
) -> BoaError {
    match construct_dom_exception(ctx, name, message) {
        Ok(value) => BoaError::from_opaque(value),
        Err(e) => e,
    }
}

pub(crate) fn dom_err(err: DomError) -> BoaError {
    type_error(format!("DOM operation failed: {err}"))
}

/// `this` must be a DOM wrapper. `pub(crate)` (M58):
/// `TreeWalker.createTreeWalker` validates `this` the same way.
pub(crate) fn this_node(this: &BoaValue) -> Result<NodeRef, BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-DOM object"));
    };
    let Some(data) = obj.downcast_ref::<NodeData>() else {
        return Err(type_error("method called on a non-DOM object"));
    };
    Ok(data.node.clone())
}

/// `this` must be a JS `Event` object.
pub(crate) fn this_event_state(this: &BoaValue) -> Result<Rc<RefCell<EventState>>, BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-Event object"));
    };
    let Some(data) = obj.downcast_ref::<EventData>() else {
        return Err(type_error("method called on a non-Event object"));
    };
    Ok(data.state.clone())
}

/// Argument `i` as a string; a missing argument converts to `""`
/// (simplified WebIDL — see module docs).
pub(crate) fn arg_string(args: &[BoaValue], i: usize, ctx: &mut Context) -> Result<String, BoaError> {
    match args.get(i) {
        Some(value) => Ok(value
            .to_string(ctx)?
            .to_std_string_lossy()),
        None => Ok(String::new()),
    }
}

/// Argument `i` must be a DOM wrapper.
pub(crate) fn arg_node(args: &[BoaValue], i: usize) -> Result<NodeRef, BoaError> {
    let Some(obj) = args.get(i).and_then(|v| v.as_object()) else {
        return Err(type_error("argument is not a DOM node"));
    };
    let Some(data) = obj.downcast_ref::<NodeData>() else {
        return Err(type_error("argument is not a DOM node"));
    };
    Ok(data.node.clone())
}

/// Argument `i` as a DOM wrapper, or `None` for a missing / `null` /
/// `undefined` argument. A present non-node argument is a TypeError.
/// `pub(crate)` in M103: the `document.evaluate` binding in
/// `xpath_bindings` needs the same nullable-node handling.
pub(crate) fn arg_node_or_null(args: &[BoaValue], i: usize) -> Result<Option<NodeRef>, BoaError> {
    match args.get(i) {
        None => Ok(None),
        Some(value) if value.is_null() || value.is_undefined() => Ok(None),
        Some(value) => {
            let Some(obj) = value.as_object() else {
                return Err(type_error("argument is not a DOM node"));
            };
            let Some(data) = obj.downcast_ref::<NodeData>() else {
                return Err(type_error("argument is not a DOM node"));
            };
            Ok(Some(data.node.clone()))
        }
    }
}

/// M241: `[LegacyNullToEmptyString]` argument conversion —
/// null/undefined become "" (textContent/innerHTML/innerText
/// setters), everything else stringifies normally.
pub(crate) fn arg_string_null_empty(
    args: &[BoaValue],
    i: usize,
    ctx: &mut Context,
) -> Result<String, BoaError> {
    match args.get(i) {
        Some(v) if v.is_null() || v.is_undefined() => Ok(String::new()),
        _ => arg_string(args, i, ctx),
    }
}

pub(crate) fn js_str(value: &str) -> BoaValue {
    BoaValue::from(JsString::from(value))
}

pub(crate) fn js_bool(value: bool) -> BoaValue {
    BoaValue::from(value)
}

/// A JS value as a DOM node, or `None` when it is not a node
/// wrapper (M37: `MouseEventInit.relatedTarget` — a non-node
/// value is ignored per spec, not an error).
pub(crate) fn value_to_node(value: &BoaValue) -> Option<NodeRef> {
    let obj = value.as_object()?;
    let data = obj.downcast_ref::<NodeData>()?;
    Some(data.node.clone())
}

/// A numeric property of an init dict, ToNumber-converted
/// (M37: `MouseEventInit` coordinates / button / detail).
/// Absent / `undefined` / `null` → `default`; a present value
/// is converted (a `NaN` stays a `NaN`, as in Chrome); a
/// throwing conversion falls back to `default`. The earlier
/// version returned `NaN` for an absent member —
/// `ToNumber(undefined)` is `NaN`, not an error — so the
/// `screenX` → `clientX` default never fired (caught by
/// `mouse_event_screen_defaults_to_client`).
pub(crate) fn init_number(obj: &JsObject, name: &str, ctx: &mut Context, default: f64) -> f64 {
    match obj.get(JsString::from(name), ctx) {
        Ok(v) if !v.is_undefined() && !v.is_null() => v.to_number(ctx).unwrap_or(default),
        _ => default,
    }
}

/// Mark the document dirty: `Engine` polls this after every JS
/// entry point and invalidates style/layout/paint/compositor.
/// `pub(crate)` (M95): `style_bindings` marks the same way.
/// M252: bump only the forced-reflow generation (the
/// style hook cache key), NOT `mutated`: marking the
/// document mutated from a value/selection/custom-validity
/// write broke popup-from-iframe (M214 gate) — the
/// engine's post-JS invalidation path is for DOM
/// mutations, and a control-state write is not one. The
/// generation bump alone restyles synchronously on the
/// next style read, which is all :valid needs.
pub(crate) fn bump_style_generation(state: &Rc<RefCell<HostState>>) {
    // M260: style generation only — a control-state write
    // restyles on the next style read but never forces the
    // layout hook's full restyle+layout flush.
    let shared = state.borrow().shared.clone();
    let shared = shared.borrow();
    shared
        .style_generation
        .set(shared.style_generation.get().wrapping_add(1));
}

pub(crate) fn mark_mutated(state: &Rc<RefCell<HostState>>) {
    let shared = state.borrow().shared.clone();
    let mut shared = shared.borrow_mut();
    shared.mutated = true;
    // M232: forced-reflow generation (layout hook); M260:
    // a DOM mutation also moves the style generation.
    shared
        .mutation_generation
        .set(shared.mutation_generation.get().wrapping_add(1));
    shared
        .style_generation
        .set(shared.style_generation.get().wrapping_add(1));
    // M265: a real DOM/style-source change — the CSS
    // animation/transition synchronizer diffs on this.
    shared
        .dom_change_generation
        .set(shared.dom_change_generation.get().wrapping_add(1));
}

/// M265: an animation-overlay frame update. Like
/// `mark_mutated` for layout/style invalidation, but it is
/// NOT a DOM change: it must not retrigger the CSS
/// animation/transition synchronizer (that would diff
/// against its own overlay every frame).
pub(crate) fn mark_overlay_changed(state: &Rc<RefCell<HostState>>) {
    let shared = state.borrow().shared.clone();
    let mut shared = shared.borrow_mut();
    shared.mutated = true;
    shared
        .mutation_generation
        .set(shared.mutation_generation.get().wrapping_add(1));
    shared
        .style_generation
        .set(shared.style_generation.get().wrapping_add(1));
}

// ---------------------------------------------------------------------------
// Focus + input-value model (M38)
// ---------------------------------------------------------------------------

/// `true` when `node` is an `<input>` or `<textarea>` — the two
/// element kinds with an editable value model.
pub(crate) fn is_input_or_textarea(node: &NodeRef) -> bool {
    matches!(
        node.borrow().tag_name_lower().as_deref(),
        Some("input") | Some("textarea")
    )
}

/// The input `type` state: the `type` attribute lowercased, or
/// `"text"` when absent / unknown (Chrome: an unknown type falls
/// back to the text state). Textarea has no `type` at all.
/// `pub(crate)` in M66: `form.rs` classifies controls with it.
pub(crate) fn input_type_of(node: &NodeRef) -> String {
    if node.borrow().tag_name_lower().as_deref() != Some("input") {
        return String::new();
    }
    let raw = node
        .borrow()
        .get_attribute("type")
        .unwrap_or("text")
        .to_ascii_lowercase();
    match raw.as_str() {
        "hidden" | "text" | "search" | "tel" | "url" | "email" | "password" | "date"
        | "month" | "week" | "time" | "datetime-local" | "number" | "range" | "color"
        | "checkbox" | "radio" | "file" | "submit" | "image" | "reset" | "button" => raw,
        _ => "text".to_string(),
    }
}

/// Lazily create the input state for an `<input>` / `<textarea>`
/// (the M7 `listeners` pattern: keyed by node pointer). Initial
/// value: the `value` attribute for `<input>`, the text content
/// for `<textarea>`; the default value is captured at the same
/// moment (the value attribute / initial text, before any edit).
pub(crate) fn ensure_input_state(
    node: &NodeRef,
    state: &Rc<RefCell<HostState>>,
) -> crate::runtime::InputState {
    let key = Rc::as_ptr(node) as usize;
    if let Some(s) = state.borrow().shared.borrow().input_state.borrow().get(&key) {
        return s.clone();
    }
    let tag = node.borrow().tag_name_lower().unwrap_or_default();
    let (value, default_value) = if tag == "input" {
        let attr = node.borrow().get_attribute("value").unwrap_or("").to_string();
        let value = if input_type_of(node) == "number" {
            sanitize_number_value(&attr)
        } else {
            attr.clone()
        };
        (value, attr)
    } else {
        let text = text_content(node);
        (text.clone(), text)
    };
    let s = crate::runtime::InputState {
        value: value.clone(),
        default_value,
        selection_start: value.chars().count(),
        selection_end: value.chars().count(),
        anchor: value.chars().count(),
        selection_direction: "none".to_string(),
        value_at_focus: value,
        // M66: checkedness defaults from the `checked`
        // attribute (meaningful only for checkbox/radio — see
        // `form::is_checked`); a textarea has no `checked`.
        checked: tag == "input" && node.borrow().get_attribute("checked").is_some(),
        indeterminate: false,
        // M195: no files selected until automation (or an
        // `input.files` assignment) sets them.
        files: Vec::new(),
    };
    state.borrow().shared.borrow().input_state.borrow_mut().insert(key, s.clone());
    s
}

/// Write back a (possibly edited) input state.
pub(crate) fn set_input_state(
    node: &NodeRef,
    state: &Rc<RefCell<HostState>>,
    s: crate::runtime::InputState,
) {
    // M252: push live fields to the validity overlay the
    // style engine reads, and invalidate style — a value /
    // checkedness change can flip :valid / :placeholder-
    // shown without any DOM mutation.
    veyra_dom::validity::update_control(
        node,
        veyra_dom::validity::ControlState {
            value: Some(s.value.clone()),
            default_value: Some(s.default_value.clone()),
            checked: Some(s.checked),
            indeterminate: s.indeterminate,
            files_len: Some(s.files.len()),
            ..Default::default()
        },
    );
    let key = Rc::as_ptr(node) as usize;
    state.borrow().shared.borrow().input_state.borrow_mut().insert(key, s);
    bump_style_generation(state);
}

/// Chrome's number-input sanitization: `""` stays `""`; anything
/// that is not a valid finite floating-point number becomes `""`.
/// (Rust's `f64` parser also accepts `inf` / `NaN` — Chrome
/// rejects those, so they are filtered explicitly.)
fn sanitize_number_value(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let lower = trimmed.to_ascii_lowercase();
    if matches!(lower.as_str(), "inf" | "+inf" | "-inf" | "infinity" | "+infinity" | "-infinity" | "nan") {
        return String::new();
    }
    match trimmed.parse::<f64>() {
        Ok(n) if n.is_finite() => trimmed.to_string(),
        _ => String::new(),
    }
}

/// `true` when `node` can receive focus (Chrome's focusable set,
/// minus `tabindex="-1"` subtleties Veyra does not model): form
/// controls, links with `href`, anything with `tabindex`, and
/// `contenteditable` elements. A `disabled` control is never
/// focusable. `isContentEditable` itself is NOT built (plan §8) —
/// only the attribute presence counts for focusability.
pub(crate) fn is_focusable(node: &NodeRef) -> bool {
    let borrowed = node.borrow();
    if borrowed.tag_name_lower().is_none() {
        return false;
    }
    if borrowed.get_attribute("disabled").is_some() {
        return false;
    }
    let tag = borrowed.tag_name_lower().unwrap_or_default();
    match tag.as_str() {
        "input" | "textarea" | "select" | "button" => true,
        // M222: an open dialog is focusable (spec).
        "dialog" => borrowed.get_attribute("open").is_some(),
        "a" => borrowed.get_attribute("href").is_some(),
        _ => {
            borrowed.get_attribute("tabindex").is_some()
                || borrowed.get_attribute("contenteditable").is_some()
        }
    }
}

/// `true` when `node` is in the document tree (walk to the root;
/// the root is a `Document` node).
pub(crate) fn is_connected_node(node: &NodeRef) -> bool {
    let mut current = node.clone();
    loop {
        match parent_node(&current) {
            Some(p) => current = p,
            None => return matches!(current.borrow().kind, NodeKind::Document),
        }
    }
}

/// The `<body>` element of the document, if any.
fn find_body(root: &NodeRef) -> Option<NodeRef> {
    get_elements_by_tag_name(root, "body").into_iter().next()
}

/// Focus `node` (M38 §3.1): a no-op when it is not focusable or
/// already focused (the driver calls `focus()` twice — no
/// re-dispatch). Otherwise the old focused element is blurred
/// first (`change` if its value moved since focus, then
/// `focusout`, then `blur`), and the new one receives `focus`
/// then `focusin`. `focus` / `blur` do not bubble; `focusin` /
/// `focusout` do.
/// M264: maintain the selector interaction flags on the node
/// (focused/focus_visible) and its ancestor chain
/// (focus_within), then bump the style generation so the next
/// style read restyles (`:focus` & friends).
fn set_focus_flags(node: &NodeRef, focused: bool, visible: bool) {
    {
        let mut b = node.borrow_mut();
        b.focused = focused;
        b.focus_visible = focused && visible;
    }
    let mut cur = Some(node.clone());
    while let Some(n) = cur {
        n.borrow_mut().focus_within = focused;
        cur = veyra_dom::parent_node(&n);
    }
}

/// M264 `:focus-visible` heuristic for non-keyboard focus:
/// text-entry elements match even on mouse/programmatic focus
/// (HTML spec), others only via keyboard navigation.
fn focus_visible_heuristic(node: &NodeRef) -> bool {
    let b = node.borrow();
    match b.tag_name_lower().as_deref() {
        Some("textarea") => true,
        Some("input") => matches!(
            b.get_attribute("type").unwrap_or("text").to_ascii_lowercase().as_str(),
            "text" | "search" | "url" | "tel" | "email" | "password" | "date"
                | "month" | "week" | "time" | "datetime-local" | "number"
        ),
        _ => b
            .get_attribute("contenteditable")
            .is_some_and(|v| !v.eq_ignore_ascii_case("false")),
    }
}

pub(crate) fn focus_element(
    state: &Rc<RefCell<HostState>>,
    node: &NodeRef,
    ctx: &mut Context,
) {
    focus_element_visible(state, node, ctx, None);
}

/// M264: `visible = Some(true)` for keyboard (Tab) focus,
/// `None` for the mouse/programmatic heuristic.
pub(crate) fn focus_element_visible(
    state: &Rc<RefCell<HostState>>,
    node: &NodeRef,
    ctx: &mut Context,
    visible: Option<bool>,
) {
    if !is_focusable(node) || !is_connected_node(node) {
        return;
    }
    // M227: inert background — focus cannot leave the topmost modal.
    if crate::dialog_bindings::is_inert(state, node) {
        return;
    }
    if let Some(current) = state.borrow().shared.borrow().active_element.clone() {
        if Rc::ptr_eq(&current, node) {
            return;
        }
    }
    blur_focused(state, ctx);
    if is_input_or_textarea(node) {
        let mut s = ensure_input_state(node, state);
        s.value_at_focus = s.value.clone();
        // M66: focus does NOT touch the selection. The state is
        // born with the caret at the end (`ensure_input_state`),
        // and the old collapse-to-end here destroyed a selection
        // made before the focus — Playwright's `fill()` does
        // `input.select(); input.focus();` and then `insertText`,
        // so the collapse turned a replace into an append on any
        // non-empty input (the M38 fill gate only ever filled an
        // empty input, so it never saw it). Chrome preserves a
        // pre-focus selection; a collapsed caret stays where it
        // was.
        set_input_state(node, state, s);
    }
    state.borrow_mut().shared.borrow_mut().active_element = Some(node.clone());
    set_focus_flags(node, true, visible.unwrap_or_else(|| focus_visible_heuristic(node)));
    bump_style_generation(state);
    crate::events::dispatch_js_event(ctx, state, node, "focus", false, false);
    crate::events::dispatch_js_event(ctx, state, node, "focusin", true, false);
}

/// Blur the currently focused element, if any. A changed
/// `<input>` / `<textarea>` fires `change` first (Chrome fires
/// `change` on blur when the value moved since focus — the
/// driver never dispatches `change` itself in the fill path, so
/// this is the only source of the `change` the M38 gate counts),
/// then `focusout`, then `blur`.
pub(crate) fn blur_focused(state: &Rc<RefCell<HostState>>, ctx: &mut Context) {
    let Some(current) = state.borrow_mut().shared.borrow_mut().active_element.take() else {
        return;
    };
    set_focus_flags(&current, false, false);
    bump_style_generation(state);
    if is_input_or_textarea(&current) {
        let s = ensure_input_state(&current, state);
        if s.value != s.value_at_focus {
            crate::events::dispatch_js_event(ctx, state, &current, "change", true, false);
        }
    }
    crate::events::dispatch_js_event(ctx, state, &current, "focusout", true, false);
    crate::events::dispatch_js_event(ctx, state, &current, "blur", false, false);
}

/// A string member of an init dict (M38: `KeyboardEventInit`
/// `key` / `code`). Absent / `undefined` / `null` → `default`.
pub(crate) fn init_string(obj: &JsObject, name: &str, ctx: &mut Context, default: &str) -> String {
    match obj.get(JsString::from(name), ctx) {
        Ok(v) if !v.is_undefined() && !v.is_null() => v
            .to_string(ctx)
            .map(|s| s.to_std_string_lossy())
            .unwrap_or_else(|_| default.to_string()),
        _ => default.to_string(),
    }
}

/// A boolean member of an init dict (M38: `KeyboardEventInit`
/// modifier flags). Absent → `false`.
pub(crate) fn init_bool(obj: &JsObject, name: &str, ctx: &mut Context) -> bool {
    match obj.get(JsString::from(name), ctx) {
        Ok(v) => v.to_boolean(),
        Err(_) => false,
    }
}

/// Record a DOM mutation for `MutationObserver` delivery (M23).
/// No-op when no observer is registered (fast path inside
/// `record_mutation`). Callers record AFTER the DOM operation
/// succeeded, with siblings computed at the right moment (before
/// removal / after insertion — see each call site).
/// `pub(crate)` (M95): `style_bindings` records Attributes
/// mutations for `style` writes the same way `setAttribute` does.
pub(crate) fn record_dom_mutation(
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
    event: MutationEvent,
) {
    let to_schedule = crate::observer::record_mutation(state, event.clone());
    for id in to_schedule {
        schedule_observer_delivery(ctx, state, id);
    }
    // M111 §2.9: cross-realm delivery — append the mutation to
    // the shared log, so every OTHER runtime's `tick()` can drain
    // it into ITS observers. This runtime already recorded it
    // above (synchronously, timing unchanged), so its own cursor
    // jumps past the new entry: its tick drain never re-delivers
    // it. The log is truncated by the drain to the smallest
    // registered cursor, so it stays bounded.
    let shared = state.borrow().shared.clone();
    let mut shared = shared.borrow_mut();
    shared.mutation_log.borrow_mut().push(event);
    let len = shared.mutation_log.borrow().len();
    shared
        .mutation_cursors
        .borrow_mut()
        .insert(state.borrow().host_id, len);
}

/// Drain the shared mutation log into THIS runtime's observers
/// (M111 §2.9): called at the top of `BoaRuntime::tick`, so the
/// delivery jobs scheduled here run at the `drain_jobs()` at the
/// end of the same tick. Takes every event since this runtime's
/// cursor (a first drain starts at the log's end — a runtime
/// never observes mutations made before it existed), records
/// each into its own observers, and truncates the log to the
/// smallest registered cursor.
pub(crate) fn drain_shared_mutations(ctx: &mut Context, state: &Rc<RefCell<HostState>>) {
    let host_id = state.borrow().host_id;
    let events: Vec<crate::observer::MutationEvent> = {
        let shared = state.borrow().shared.clone();
        let mut shared = shared.borrow_mut();
        let cursor = shared
            .mutation_cursors
            .borrow()
            .get(&host_id)
            .copied()
            .unwrap_or_else(|| shared.mutation_log.borrow().len());
        let events = shared.mutation_log.borrow()[cursor..].to_vec();
        let len = shared.mutation_log.borrow().len();
        shared.mutation_cursors.borrow_mut().insert(host_id, len);
        // Truncate to the slowest runtime: every registered
        // cursor is at or past `min` now.
        let min = shared
            .mutation_cursors
            .borrow()
            .values()
            .copied()
            .min()
            .unwrap_or(0);
        if min > 0 {
            shared.mutation_log.borrow_mut().drain(..min);
            for c in shared.mutation_cursors.borrow_mut().values_mut() {
                *c -= min;
            }
        }
        events
    };
    for event in events {
        let to_schedule = crate::observer::record_mutation(state, event);
        for id in to_schedule {
            schedule_observer_delivery(ctx, state, id);
        }
    }
}

/// Enqueue the delivery microtask for one observer: a `GenericJob`
/// (the same vehicle `queueMicrotask` uses — `NativeJob` has no
/// `Into<Job>` conversion in Boa 0.22, only `GenericJob` does).
/// The job never returns `Err`: a throwing callback is recorded as
/// a script error, and `run_jobs` would otherwise bail and starve
/// later jobs.
fn schedule_observer_delivery(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    observer_id: u64,
) {
    let state2 = state.clone();
    let realm = ctx.realm().clone();
    ctx.enqueue_job(
        boa_engine::job::GenericJob::new(
            move |ctx: &mut Context| {
                deliver_observer_records(ctx, &state2, observer_id);
                state2.borrow_mut().host_jobs_run += 1;
                Ok(BoaValue::undefined())
            },
            realm,
        )
        .into(),
    );
}

// ---------------------------------------------------------------------------
// The `__veyra_refs` root object
// ---------------------------------------------------------------------------

/// The refs root object. Panics only when `install_globals` never
/// ran — a host bug, not a page error.
pub(crate) fn refs_object(state: &Rc<RefCell<HostState>>) -> JsObject {
    state
        .borrow()
        .refs
        .clone()
        .expect("__veyra_refs not installed (BoaRuntime::new not called)")
}

pub(crate) fn store_in_refs(
    state: &Rc<RefCell<HostState>>,
    key: &str,
    value: BoaValue,
    _ctx: &mut Context,
) {
    let refs = refs_object(state);
    let desc = PropertyDescriptor::builder()
        .value(value)
        .writable(true)
        .enumerable(true)
        .configurable(true)
        .build();
    refs.insert_property(cached_js_string(key), desc);
}

pub(crate) fn get_from_refs(
    state: &Rc<RefCell<HostState>>,
    key: &str,
    ctx: &mut Context,
) -> Option<BoaValue> {
    refs_object(state).get(JsString::from(key), ctx).ok()
}

pub(crate) fn delete_from_refs(state: &Rc<RefCell<HostState>>, key: &str, ctx: &mut Context) {
    let refs = refs_object(state);
    let _ = refs.delete_property_or_throw(JsString::from(key), ctx);
}

pub(crate) fn next_ref_id(state: &Rc<RefCell<HostState>>) -> u64 {
    let borrowed = state.borrow();
    let mut shared = borrowed.shared.borrow_mut();
    let id = shared.next_ref_id;
    shared.next_ref_id += 1;
    id
}

/// Call a callback stored in `__veyra_refs` under `__cb_<ref_id>`.
/// Errors are returned as host `JsError`s (callers record them as
/// script errors; they never propagate as Rust panics).
pub(crate) fn call_stored_callback(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    ref_id: u64,
    this: &BoaValue,
    args: &[BoaValue],
) -> Result<BoaValue, JsError> {
    call_stored_callback_thrown(ctx, state, ref_id, this, args).map_err(|(err, _)| err)
}

/// `call_stored_callback`, also returning the thrown Boa value
/// (M176, chain item 20): an uncaught callback throw reports at
/// the window `error` event, whose `error` attribute is the
/// identical thrown object and whose `message` is the bare
/// message — both need the value, which `boa_error_to_js`
/// discards. `as_opaque()` is the `eval_with_thrown` pattern
/// (M128): a native engine error has no thrown JS value, so the
/// second element is `None` and the report carries
/// `error === undefined`, never a fabricated object. The
/// host-side failures above (missing / non-callable stored
/// callback) are native too: `None`.
pub(crate) fn call_stored_callback_thrown(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    ref_id: u64,
    this: &BoaValue,
    args: &[BoaValue],
) -> Result<BoaValue, (JsError, Option<BoaValue>)> {
    let Some(value) = get_from_refs(state, &format!("__cb_{ref_id}"), ctx) else {
        return Err((
            JsError::new(format!("callback {ref_id} not found in __veyra_refs")),
            None,
        ));
    };
    let Some(obj) = value.as_object() else {
        return Err((JsError::new("stored callback is not an object"), None));
    };
    let Some(func) = JsFunction::from_object(obj) else {
        return Err((JsError::new("stored callback is not callable"), None));
    };
    func.call(this, args, ctx)
        .map_err(|e| (boa_error_to_js(&e, None), e.as_opaque().cloned()))
}

/// M187: invoke one event listener, marking the event's
/// passive depth for the duration when the listener is
/// passive (`preventDefault` inside is a no-op, DOM Standard
/// inner invoke). Restores the depth on every exit.
pub(crate) fn call_listener_callback(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    entry: &crate::runtime::ListenerEntry,
    event_state: &Rc<RefCell<EventState>>,
    this: &BoaValue,
    args: &[BoaValue],
) -> Result<BoaValue, (JsError, Option<BoaValue>)> {
    // M238: a `{signal}` listener whose signal aborted is
    // removed — never invoked (covers every dispatch path;
    // node/window entries are also purged eagerly on abort).
    if entry
        .abort_signal
        .as_ref()
        .is_some_and(|signal| signal.borrow().aborted)
    {
        return Ok(BoaValue::undefined());
    }
    if entry.passive {
        event_state.borrow_mut().passive_depth += 1;
    }
    let result = call_stored_callback_thrown(ctx, state, entry.ref_id, this, args);
    if entry.passive {
        event_state.borrow_mut().passive_depth -= 1;
    }
    result
}

// ---------------------------------------------------------------------------
// DOM wrappers
// ---------------------------------------------------------------------------

/// M243: is this node's tree rooted in an HTML document?
/// Drives the tagName/nodeName ASCII-uppercase rule (DOM:
/// uppercase iff HTML namespace AND node document is an
/// HTML document — an XHTML DOMParser document keeps the
/// qualified name's case). A detached subtree (root is not
/// a Document) keeps the pre-M243 uppercase behavior:
/// nodes minted by the main document stay HTML-shaped.
pub(crate) fn in_html_document(node: &NodeRef) -> bool {
    let root = root_of(node, true);
    let borrowed = root.borrow();
    match borrowed.kind {
        NodeKind::Document => borrowed.html_document,
        _ => true,
    }
}

/// M243: is this document root a browsing-context document
/// (the realm's main document or a registered frame
/// document)? DOMParser / `new Document()` / responseXML
/// documents are not: their `defaultView` and `location`
/// are null (spec), never the window.
pub(crate) fn is_browsing_document(state: &Rc<RefCell<HostState>>, root: &NodeRef) -> bool {
    let shared = state.borrow().shared.clone();
    if Rc::ptr_eq(&shared.borrow().document_root, root) {
        return true;
    }
    let registry = shared.borrow().frames.clone();
    if let Some(registry) = registry {
        let registry = registry.borrow();
        if registry
            .top_doc_root
            .as_ref()
            .is_some_and(|top| Rc::ptr_eq(top, root))
        {
            return true;
        }
        if registry
            .frames
            .values()
            .any(|entry| Rc::ptr_eq(&entry.doc_root, root))
        {
            return true;
        }
    }
    false
}

fn prototype_for(node: &NodeRef, ctx: &mut Context, state: &Rc<RefCell<HostState>>) -> JsObject {
    // M251: defined custom elements wrap with the constructor's
    // prototype (instanceof X / HTMLElement chain).
    if state.borrow().ce_active.get() {
        let tag = {
            let b = node.borrow();
            if matches!(b.namespace(), Some(Namespace::Html)) {
                b.tag_name_lower()
            } else {
                None
            }
        };
        if let Some(tag) = tag {
            if let Some(proto) = crate::custom_elements::custom_proto_for(state, &tag, ctx) {
                return proto;
            }
        }
    }
    // One borrow for the kind + tag + namespace: a second
    // `node.borrow()` inside the match would panic (already borrowed).
    // Namespace dispatches FIRST (M86): a parsed `<svg>` is an
    // `SVGElement`, not an `HTMLUnknownElement` — the tag table below
    // only applies to HTML-namespace elements.
    let key = {
        let borrowed = node.borrow();
        match &borrowed.kind {
            NodeKind::Document => {
                if borrowed.html_document {
                    "__html_document_proto".to_string()
                } else {
                    "__document_proto".to_string()
                }
            }
            NodeKind::Text(_) => "__text_proto".to_string(),
            NodeKind::Comment(_) => "__comment_proto".to_string(),
            NodeKind::CdataSection(_) => "__cdata_section_proto".to_string(),
            NodeKind::ProcessingInstruction { .. } => {
                "__processing_instruction_proto".to_string()
            }
            NodeKind::DocumentType { .. } => "__document_type_proto".to_string(),
            NodeKind::DocumentFragment => "__document_fragment_proto".to_string(),
            NodeKind::ShadowRoot { .. } => "__shadow_root_proto".to_string(),
            NodeKind::Element(_) => match borrowed.namespace() {
                Some(Namespace::Svg) => proto_key_for_ctor("SVGElement"),
                // MathML, arbitrary-namespace, and null-namespace
                // elements are plain `Element`s — never `HTMLElement`s
                // (WPT `Document-createElementNS.html`: null-namespace
                // `span` is a plain `Element`). `Some(None)` is
                // unreachable through `namespace()` (it maps the
                // variant to Rust `None`) but the match must cover it.
                Some(Namespace::MathMl)
                | Some(Namespace::Other(_))
                | Some(Namespace::None)
                | None => "__element_proto".to_string(),
                Some(Namespace::Html) => {
                    // Dispatch on the LOCAL name, case-preserved (DOM
                    // Standard, "create an element": the element
                    // interface is looked up for localName +
                    // namespace). `createElementNS(HTMLNS,
                    // "html:span")` is an HTMLSpanElement, while
                    // `createElementNS(HTMLNS, "SPAN")` is an
                    // HTMLUnknownElement (WPT
                    // `Document-createElementNS.html`). Parsed HTML
                    // tags have no prefix and are lowercase, so this
                    // is identical to the old tag dispatch for them.
                    let tag = borrowed.tag_name().unwrap_or_default();
                    let local = veyra_dom::names::split_qualified_name(tag).1;
                    proto_key_for_ctor(ctor_for_tag(local))
                }
            },
            _ => "__node_proto".to_string(),
        }
    };
    match get_from_refs(state, &key, ctx).and_then(|v| v.as_object()) {
        Some(proto) => proto,
        // install_globals always installs the prototypes before any
        // wrapper is created; reaching this is a host bug.
        None => panic!("DOM prototype {key} not installed"),
    }
}

/// Get (or create) the JS wrapper for a DOM node. Wrapper identity
/// is preserved: the same node always projects to the same object,
/// so `document.getElementById('x') === document.getElementById('x')`.
/// The JS value the form's named getter resolves `name` to
/// (M162): a wrapped node, a live `RadioNodeList` for a
/// multi-match, or `undefined` when nothing matches.
fn form_named_value(
    form: &NodeRef,
    name: &str,
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    match crate::form::resolve_form_named(form, name, state) {
        Some(crate::form::FormNamedResolution::Single(node)) => {
            Ok(BoaValue::from(wrap_node(&node, ctx, state)))
        }
        Some(crate::form::FormNamedResolution::Multiple(_, source)) => {
            let over_images = matches!(source, crate::form::FormNamedSource::Images);
            crate::collection_bindings::radio_node_list(state, form, name, over_images, ctx)
        }
        None => Ok(BoaValue::undefined()),
    }
}

/// Install the form's indexed + named getters as OWN
/// accessors on a freshly built form wrapper (M162).
///
/// Why own accessors, not a proxy (the audit, eval §5):
/// Boa 0.22.0 exposes no public proxy-target accessor
/// (`JsProxy` has only `builder` / `from_object`;
/// `Proxy.data` is private with no accessor), so a proxied
/// wrapper would break `this_node` (every form member
/// would throw), node serialization for element handles
/// (`runtime.rs` downcasts `NodeData`), and
/// `form.submit === HTMLFormElement.prototype.submit`
/// identity. The own accessors are the honest fallback:
///
/// - Indexed: one getter per index present at wrap time,
///   each re-evaluating `listed_elements` LIVE on every
///   read (renames / moves / removals stay correct);
///   enumerable + non-configurable, like Chrome's indexed
///   properties. Indices added by LATER appends have no
///   accessor (deviation D2 — `form.elements` stays live
///   and correct; see eval §5).
/// - Named: one getter per `id`/`name` present at wrap
///   time (listed elements + descendant `img`s), each
///   re-running the full named-getter algorithm LIVE
///   (including the past names map); non-enumerable +
///   configurable (`LegacyUnenumerableNamedProperties`).
///   Names introduced by LATER appends / renames to
///   previously-unseen names have no accessor (same D2).
///   A name colliding with a built-in (`method`,
///   `submit`, ...) shadows it on GET — the clobbering
///   half the spec demands for bracket access — while
///   dot-access clobbering (`form.method`) stays a
///   deviation (D1): no mechanism in Boa 0.22.0 can
///   intercept a prototype accessor read.
fn install_form_index_and_named_accessors(
    obj: &JsObject,
    form: &NodeRef,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let elements = crate::form::listed_elements(form);
    for (i, _) in elements.iter().enumerate() {
        let form_i = form.clone();
        let get = native_fn(
            ctx,
            &format!("get {i}"),
            0,
            state,
            move |_this, _args, state, ctx| {
                match crate::form::listed_elements(&form_i).get(i) {
                    Some(node) => Ok(BoaValue::from(wrap_node(node, ctx, state))),
                    None => Ok(BoaValue::undefined()),
                }
            },
        );
        define_accessor_full(obj, &i.to_string(), Some(get), None, true, false, ctx)?;
    }
    let mut names: Vec<String> = Vec::new();
    let mut push_names = |names: &mut Vec<String>, n: &NodeRef| {
        for key in ["id", "name"] {
            if let Some(v) = n.borrow().get_attribute(key) {
                let v = v.to_string();
                if !v.is_empty() && !names.contains(&v) {
                    names.push(v);
                }
            }
        }
    };
    for el in &elements {
        push_names(&mut names, el);
    }
    // Descendant `img`s (the named getter's step 2).
    let root = crate::form::tree_root(form);
    for n in descendants_inclusive(&root) {
        if n.borrow().tag_name_lower().as_deref() == Some("img")
            && crate::form::ancestor_form(&n)
                .as_ref()
                .map(|o| Rc::ptr_eq(o, form))
                .unwrap_or(false)
        {
            push_names(&mut names, &n);
        }
    }
    for name in names {
        let form_n = form.clone();
        let name_n = name.clone();
        let get = native_fn(
            ctx,
            &format!("get {name}"),
            0,
            state,
            move |_this, _args, state, ctx| form_named_value(&form_n, &name_n, state, ctx),
        );
        define_accessor_full(obj, &name, Some(get), None, false, true, ctx)?;
    }
    Ok(())
}

pub(crate) fn wrap_node(
    node: &NodeRef,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> JsObject {
    let ptr = Rc::as_ptr(node) as *const () as usize;
    if let Some(id) = state.borrow().wrapper_cache.get(&ptr).copied() {
        if let Some(obj) = get_from_refs(state, &format!("__node_{id}"), ctx)
            .and_then(|v| v.as_object())
        {
            return obj;
        }
        // Stale cache entry (refs entry deleted): fall through and
        // create a fresh wrapper below.
    }
    let proto = prototype_for(node, ctx, state);
    let obj =
        ObjectInitializer::with_native_data_and_proto(NodeData { node: node.clone() }, proto, ctx)
            .build();
    // M162: a form wrapper carries its indexed + named
    // getters as own accessors, installed once, at wrap
    // time (see `install_form_index_and_named_accessors`).
    // A failed install degrades to the pre-M162 surface
    // (`form[0]` / `form[name]` read `undefined`) — the
    // gate pins both, so a failure cannot slip through
    // silently.
    if node.borrow().tag_name_lower().as_deref() == Some("form") {
        let _ = install_form_index_and_named_accessors(&obj, node, ctx, state);
    }
    let id = next_ref_id(state);
    state.borrow_mut().wrapper_cache.insert(ptr, id);
    store_in_refs(
        state,
        &format!("__node_{id}"),
        BoaValue::from(obj.clone()),
        ctx,
    );
    obj
}

/// Create the JS `Event` object for one dispatch. The object is NOT
/// stored in `__veyra_refs`: it is passed to listeners as an
/// argument (reachable during the call), and the Rust walk keeps the
/// shared `EventState` — so collection after the dispatch is fine.
pub(crate) fn wrap_event(
    event_state: Rc<RefCell<EventState>>,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> JsObject {
    // M268: a fresh dispatched event carries its spec
    // interface prototype, not plain Event — script
    // `element.click()` is a MouseEvent (button 0, modifiers
    // false; React Router's Link rejects `button ===
    // undefined`, which broke hash-filter navigation).
    // Constructor-made events keep their own proto via
    // `wrap_event_with_proto`; this is only the fresh path.
    let key = match event_state.borrow().event_type.as_str() {
        "click" | "dblclick" | "mousedown" | "mouseup" | "mousemove"
        | "mouseover" | "mouseout" | "mouseenter" | "mouseleave"
        | "contextmenu" | "auxclick" => "__mouse_event_proto",
        "pointerdown" | "pointerup" | "pointermove" | "pointerover"
        | "pointerout" | "pointerenter" | "pointerleave"
        | "pointercancel" | "gotpointercapture"
        | "lostpointercapture" => "__pointer_event_proto",
        "wheel" => "__wheel_event_proto",
        "keydown" | "keyup" | "keypress" => "__keyboard_event_proto",
        "input" | "beforeinput" => "__input_event_proto",
        "focus" | "blur" | "focusin" | "focusout" => "__focus_event_proto",
        "hashchange" => "__hash_change_event_proto",
        "popstate" => "__pop_state_event_proto",
        "touchstart" | "touchend" | "touchmove" | "touchcancel" => {
            "__touch_event_proto"
        }
        _ => "__event_proto",
    };
    let proto = get_from_refs(state, key, ctx)
        .and_then(|v| v.as_object())
        .or_else(|| {
            get_from_refs(state, "__event_proto", ctx).and_then(|v| v.as_object())
        })
        .expect("event prototype not installed");
    wrap_event_with_proto(event_state, &proto, ctx)
}

/// M268: plain `Event` wrapper — constructor-made events
/// keep Event.prototype regardless of type (`new
/// Event('click').button === undefined` in Chrome); only
/// fresh dispatched events get the spec interface proto.
pub(crate) fn wrap_plain_event(
    event_state: Rc<RefCell<EventState>>,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> JsObject {
    let proto = get_from_refs(state, "__event_proto", ctx)
        .and_then(|v| v.as_object())
        .expect("event prototype not installed");
    wrap_event_with_proto(event_state, &proto, ctx)
}

/// Same as `wrap_event`, but with an explicit prototype — used by
/// the `CustomEvent` constructor (M24), whose instances chain
/// `CustomEvent.prototype` → `Event.prototype`.
pub(crate) fn wrap_event_with_proto(
    event_state: Rc<RefCell<EventState>>,
    proto: &JsObject,
    ctx: &mut Context,
) -> JsObject {
    ObjectInitializer::with_native_data_and_proto(EventData { state: event_state }, proto.clone(), ctx)
        .build()
}

/// M248: retain UIEventInit.view on constructor-made UI
/// events (audit M246: MouseEvent view was dropped; the
/// UIEvent.prototype accessor reads own `__view`).
pub(crate) fn set_event_view(obj: &JsObject, args: &[BoaValue], ctx: &mut Context) {
    let view = match args
        .get(1)
        .and_then(|v| v.as_object())
        .and_then(|o| o.get(JsString::from("view"), ctx).ok())
    {
        Some(v) if !v.is_undefined() => v,
        _ => BoaValue::null(),
    };
    let _ = define_data(obj, "__view", view, true, false, true, ctx);
}

/// A JS array of DOM wrappers.
fn wrap_node_list(
    nodes: Vec<NodeRef>,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> BoaValue {
    let values: Vec<BoaValue> = nodes
        .iter()
        .map(|n| BoaValue::from(wrap_node(n, ctx, state)))
        .collect();
    BoaValue::from(JsArray::from_iter(values, ctx))
}

// ---------------------------------------------------------------------------
// Shared helpers for the DOM bindings
// ---------------------------------------------------------------------------

/// Replace all children of `node` with nothing. M236: goes
/// through `remove_child` so live-range pre-remove hooks run
/// (innerHTML/textContent/innerText all funnel here); the
/// caller still records ONE merged mutation record.
fn clear_children(node: &NodeRef) {
    let children = node.borrow().children.clone();
    for child in children {
        let _ = remove_child(node, &child);
    }
}

/// `textContent` setter semantics (shared by the accessor and by
/// `set_document_title`). Setting on a Document is a no-op.
/// Records ONE merged childList record (M23): `removedNodes` = all
/// old children in document order, `addedNodes` = the new text node
/// when the value is non-empty; no record when nothing changes.
fn set_text_content(
    node: &NodeRef,
    value: &str,
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) {
    if matches!(node.borrow().kind, NodeKind::Document) {
        return;
    }
    // M236: character-data textContent sets the data itself
    // (spec) through the replace-data path.
    if matches!(node.borrow().kind, NodeKind::Text(_)
            | NodeKind::Comment(_)
            | NodeKind::CdataSection(_)
            | NodeKind::ProcessingInstruction { .. }) {
        set_character_data(node, value, state, ctx);
        return;
    }
    let old_children = node.borrow().children.clone();
    clear_children(node);
    let mut added = Vec::new();
    if !value.is_empty() {
        let text = Node::text(value);
        if append_child(node, text.clone()).is_ok() {
            added.push(text);
        }
    }
    if !old_children.is_empty() || !added.is_empty() {
        record_dom_mutation(
            state,
            ctx,
            MutationEvent::ChildList {
                target: node.clone(),
                added,
                removed: old_children,
                previous_sibling: None,
                next_sibling: None,
            },
        );
    }
}

/// `innerText` setter semantics (M48): mirror `set_text_content`
/// exactly, except the value is split on `\n` and the lines are
/// joined with `<br>` elements. Setting on a Document is a
/// no-op. Records ONE merged childList record (M23): `removedNodes`
/// = all old children in document order, `addedNodes` = the new
/// text nodes and `<br>` elements in order; no record when nothing
/// changes (an empty value on an empty element records nothing).
fn set_inner_text(
    node: &NodeRef,
    value: &str,
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) {
    if matches!(node.borrow().kind, NodeKind::Document) {
        return;
    }
    let old_children = node.borrow().children.clone();
    clear_children(node);
    let mut added = Vec::new();
    let mut first = true;
    for line in value.split('\n') {
        if !first {
            let br = Node::element("br");
            if append_child(node, br.clone()).is_ok() {
                added.push(br);
            }
        }
        first = false;
        if !line.is_empty() {
            let text = Node::text(line);
            if append_child(node, text.clone()).is_ok() {
                added.push(text);
            }
        }
    }
    if !old_children.is_empty() || !added.is_empty() {
        record_dom_mutation(
            state,
            ctx,
            MutationEvent::ChildList {
                target: node.clone(),
                added,
                removed: old_children,
                previous_sibling: None,
                next_sibling: None,
            },
        );
    }
}

/// Set `CharacterData` in place and record ONE merged
/// `characterData` record when the value changes (M23 `data`
/// setter, M29 `nodeValue` setter). The caller decides which
/// kinds apply: `data` is text-only, `nodeValue` is text +
/// comment. Other kinds are a silent no-op; unchanged data
/// records nothing.
fn set_character_data(
    node: &NodeRef,
    value: &str,
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) {
    let old = match &node.borrow().kind {
        NodeKind::Text(data)
            | NodeKind::Comment(data)
            | NodeKind::CdataSection(data)
            | NodeKind::ProcessingInstruction { data, .. } => Some(data.clone()),
        _ => None,
    };
    let Some(old) = old else {
        return;
    };
    if old != value {
        // M236 replace-data live-range step (whole-value).
        veyra_dom::live_range::on_replace_data(
            node,
            0,
            veyra_dom::live_range::utf16_len(&old),
            veyra_dom::live_range::utf16_len(value),
        );
        if let NodeKind::Text(data)
            | NodeKind::Comment(data)
            | NodeKind::CdataSection(data)
            | NodeKind::ProcessingInstruction { data, .. } = &mut node.borrow_mut().kind {
            *data = value.to_string();
        }
        mark_mutated(state);
        record_dom_mutation(
            state,
            ctx,
            MutationEvent::CharacterData {
                target: node.clone(),
                old_value: Some(old),
            },
        );
    }
}


/// M236 CharacterData core: replace `count` UTF-16 units at
/// `offset` with `data` (DOM "replace data"): hook first,
/// then write, then one characterData record. Offset past
/// the end is `IndexSizeError`; count clamps.
fn replace_data_range(
    node: &NodeRef,
    offset: usize,
    count: usize,
    data: &str,
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) -> Result<(), BoaError> {
    let old = match &node.borrow().kind {
        NodeKind::Text(d)
            | NodeKind::Comment(d)
            | NodeKind::CdataSection(d)
            | NodeKind::ProcessingInstruction { data: d, .. } => d.clone(),
        _ => return Err(type_error("CharacterData method on a non-character-data node")),
    };
    let len = veyra_dom::live_range::utf16_len(&old);
    if offset > len {
        return Err(throw_dom_exception(ctx, "IndexSizeError", "offset out of range"));
    }
    let count = count.min(len - offset);
    let new_value = format!(
        "{}{}{}",
        veyra_dom::live_range::slice_utf16(&old, 0, offset),
        data,
        veyra_dom::live_range::slice_utf16(&old, offset + count, usize::MAX)
    );
    veyra_dom::live_range::on_replace_data(
        node,
        offset,
        count,
        veyra_dom::live_range::utf16_len(data),
    );
    if let NodeKind::Text(d)
            | NodeKind::Comment(d)
            | NodeKind::CdataSection(d)
            | NodeKind::ProcessingInstruction { data: d, .. } = &mut node.borrow_mut().kind {
        *d = new_value;
    }
    mark_mutated(state);
    record_dom_mutation(
        state,
        ctx,
        MutationEvent::CharacterData {
            target: node.clone(),
            old_value: Some(old),
        },
    );
    Ok(())
}

fn char_data_arg_offset(args: &[BoaValue], i: usize) -> usize {
    let v = args.get(i).and_then(|v| v.as_number()).unwrap_or(0.0);
    if v.is_nan() || v < 0.0 {
        if v < 0.0 { usize::MAX } else { 0 }
    } else {
        v as usize
    }
}

/// `Element.matches` core: whether `node` itself matches
/// `selector`. An invalid selector is a SyntaxError (the
/// `select_descendants` message format), never a silent `false`.
fn matches_element(node: &NodeRef, selector: &str) -> Result<bool, BoaError> {
    matches_selector_str(node, selector)
        .map_err(|e| syntax_error(format!("invalid selector {selector:?}: {e}")))
}

/// `querySelectorAll` core: descendants of `node` (excluding `node`
/// itself), in document order. The selector is parsed once per
/// candidate by `matches_selector_str` — O(n) parses, a known M7
/// inefficiency (see `JS_EVALUATION.md`); correctness first.
pub(crate) fn select_descendants(node: &NodeRef, selector: &str) -> Result<Vec<NodeRef>, BoaError> {
    let mut out = Vec::new();
    for candidate in descendants_inclusive(node) {
        if Rc::ptr_eq(&candidate, node) {
            continue;
        }
        let matches = matches_selector_str(&candidate, selector)
            .map_err(|e| syntax_error(format!("invalid selector {selector:?}: {e}")))?;
        if matches {
            out.push(candidate);
        }
    }
    Ok(out)
}

/// `getElementsByClassName` core: descendants (excluding `node`
/// itself) whose `class` attribute contains ALL of `classes`.
pub(crate) fn elements_by_classes(node: &NodeRef, classes: &[&str]) -> Vec<NodeRef> {
    descendants_inclusive(node)
        .into_iter()
        .filter(|candidate| {
            if Rc::ptr_eq(candidate, node) {
                return false;
            }
            let borrowed = candidate.borrow();
            if borrowed.tag_name().is_none() {
                return false;
            }
            let Some(class_attr) = borrowed.get_attribute("class") else {
                return false;
            };
            let present: Vec<&str> = class_attr.split_ascii_whitespace().collect();
            classes.iter().all(|c| present.contains(c))
        })
        .collect()
}

/// Parse `addEventListener`/`removeEventListener` options:
/// a boolean means `capture`; an object may carry
/// `capture`/`once`/`passive` (M24: `passive` is parsed and
/// stored, but never enforced — see `ListenerEntry`).
pub(crate) fn parse_listener_options(
    arg: Option<&BoaValue>,
    ctx: &mut Context,
) -> Result<
    (
        bool,
        bool,
        bool,
        Option<Rc<RefCell<crate::runtime::AbortSignalState>>>,
    ),
    BoaError,
> {
    let Some(arg) = arg else {
        return Ok((false, false, false, None));
    };
    if let Some(b) = arg.as_boolean() {
        return Ok((b, false, false, None));
    }
    if let Some(obj) = arg.as_object() {
        let mut get = |name: &str| {
            obj.get(JsString::from(name), ctx)
                .map(|v| v.to_boolean())
                .unwrap_or(false)
        };
        let (capture, once, passive) = (get("capture"), get("once"), get("passive"));
        // M238: `{signal}` — WebIDL `AbortSignal?`; a present
        // non-signal value is a TypeError, null/undefined none.
        let signal = match obj.get(JsString::from("signal"), ctx) {
            Ok(v) if v.is_undefined() || v.is_null() => None,
            Ok(v) => match crate::abort_bindings::signal_state_of(&v) {
                Some(state) => Some(state),
                None => {
                    return Err(type_error(
                        "addEventListener options.signal is not an AbortSignal",
                    ))
                }
            },
            Err(_) => None,
        };
        return Ok((capture, once, passive, signal));
    }
    Ok((false, false, false, None))
}

// ---------------------------------------------------------------------------
// Node prototype (shared base)
// ---------------------------------------------------------------------------


/// M186: ParentNode `append`/`prepend` — (Node or DOMString)...
/// converted to nodes first (strings become text nodes), then
/// inserted in order. Installed on Element/Document/
/// DocumentFragment prototypes only (text nodes have neither).
pub(crate) fn install_parent_node_methods(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) {
    for (name, prepend) in [("append", false), ("prepend", true)] {
        set_method(proto, ctx, state, name, 1, move |this, args, state, ctx| {
            let parent = this_node(this)?;
            let mut nodes: Vec<NodeRef> = Vec::new();
            for (i, arg) in args.iter().enumerate() {
                match value_to_node(arg) {
                    Some(node) => nodes.push(node),
                    None => nodes.push(Node::text(&arg_string(args, i, ctx)?)),
                }
            }
            if nodes.is_empty() {
                return Ok(BoaValue::undefined());
            }
            // Old-parent removals captured before any move.
            let olds: Vec<(NodeRef, Option<NodeRef>, Option<NodeRef>, Option<NodeRef>)> = nodes
                .iter()
                .map(|n| {
                    (
                        n.clone(),
                        parent_node(n),
                        previous_sibling(n),
                        next_sibling(n),
                    )
                })
                .collect();
            let before: Vec<NodeRef> = parent.borrow().children.clone();
            let reference = if prepend { before.first().cloned() } else { None };
            for node in &nodes {
                insert_before(&parent, node.clone(), reference.as_ref()).map_err(dom_err)?;
            }
            mark_mutated(state);
            for (node, old, prev, next) in olds {
                if let Some(old) = old {
                    record_dom_mutation(
                        state,
                        ctx,
                        MutationEvent::ChildList {
                            target: old,
                            added: Vec::new(),
                            removed: vec![node],
                            previous_sibling: prev,
                            next_sibling: next,
                        },
                    );
                }
            }
            let added: Vec<NodeRef> = parent
                .borrow()
                .children
                .iter()
                .filter(|c| !before.iter().any(|b| Rc::ptr_eq(b, c)))
                .cloned()
                .collect();
            if let (Some(first), Some(last)) = (added.first(), added.last()) {
                record_dom_mutation(
                    state,
                    ctx,
                    MutationEvent::ChildList {
                        target: parent.clone(),
                        added: added.clone(),
                        removed: Vec::new(),
                        previous_sibling: previous_sibling(first),
                        next_sibling: next_sibling(last),
                    },
                );
            }
            Ok(BoaValue::undefined())
        });
    }
    // M233: ParentNode.replaceChildren, same protos.
    crate::element_methods::install_replace_children(proto, ctx, state);
}

fn build_node_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    event_target_proto: &JsObject,
) -> Result<JsObject, JsError> {
    // M242: Node : EventTarget — the chain was putus here
    // (Object.prototype parent), so `el instanceof
    // EventTarget` read false.
    let proto = JsObject::from_proto_and_data(Some(event_target_proto.clone()), ());

    // M233: compareDocumentPosition/normalize/isEqualNode/
    // isSameNode + ChildNode before/after/replaceWith.
    crate::element_methods::install_node_methods(&proto, ctx, state);
    crate::document_batch::install_node_batch(&proto, ctx, state)?;
    crate::element_methods::install_child_node_methods(&proto, ctx, state);
    // M186: Node.cloneNode(deep) — attributes copied, listeners
    // and shadow root not cloned (veyra-dom clone_node).
    set_method(&proto, ctx, state, "cloneNode", 0, |this, args, state, ctx| {
        let node = this_node(this)?;
        let deep = args.first().map(|v| v.to_boolean()).unwrap_or(false);
        let cloned = clone_node(&node, deep);
        Ok(BoaValue::from(wrap_node(&cloned, ctx, state)))
    });
    set_method(&proto, ctx, state, "appendChild", 1, |this, args, state, ctx| {
        let parent = this_node(this)?;
        let child = arg_node(args, 0)?;
        // Capture the old parent + siblings BEFORE the move:
        // `append_child` detaches first, so siblings after the
        // call describe the new position only.
        let old_parent = parent_node(&child);
        let (old_prev, old_next) = match &old_parent {
            Some(_) => (previous_sibling(&child), next_sibling(&child)),
            None => (None, None),
        };
        append_child(&parent, child.clone()).map_err(dom_err)?;
        mark_mutated(state);
        // A move out of an old parent is a removal there (same
        // parent = reorder: removal + addition merge into one
        // record per the registry's merge rule).
        if let Some(old) = &old_parent {
            record_dom_mutation(
                state,
                ctx,
                MutationEvent::ChildList {
                    target: old.clone(),
                    added: Vec::new(),
                    removed: vec![child.clone()],
                    previous_sibling: old_prev,
                    next_sibling: old_next,
                },
            );
        }
        record_dom_mutation(
            state,
            ctx,
            MutationEvent::ChildList {
                target: parent.clone(),
                added: vec![child.clone()],
                removed: Vec::new(),
                previous_sibling: previous_sibling(&child),
                next_sibling: next_sibling(&child),
            },
        );
        Ok(BoaValue::from(wrap_node(&child, ctx, state)))
    });
    set_method(&proto, ctx, state, "removeChild", 1, |this, args, state, ctx| {
        let parent = this_node(this)?;
        let child = arg_node(args, 0)?;
        // Siblings BEFORE the removal (spec: of the child as it
        // stood before being detached).
        let prev = previous_sibling(&child);
        let next = next_sibling(&child);
        let removed = remove_child(&parent, &child).map_err(dom_err)?;
        mark_mutated(state);
        record_dom_mutation(
            state,
            ctx,
            MutationEvent::ChildList {
                target: parent.clone(),
                added: Vec::new(),
                removed: vec![removed.clone()],
                previous_sibling: prev,
                next_sibling: next,
            },
        );
        Ok(BoaValue::from(wrap_node(&removed, ctx, state)))
    });
    // M179: ChildNode `remove()` — detach from the parent
    // (no-op when parentless). Iframe removal discards its
    // nested browsing context in the engine sync.
    set_method(&proto, ctx, state, "remove", 0, |this, _args, state, ctx| {
        let node = this_node(this)?;
        if let Some(parent) = parent_node(&node) {
            let prev = previous_sibling(&node);
            let next = next_sibling(&node);
            let removed = remove_child(&parent, &node).map_err(dom_err)?;
            mark_mutated(state);
            record_dom_mutation(
                state,
                ctx,
                MutationEvent::ChildList {
                    target: parent.clone(),
                    added: Vec::new(),
                    removed: vec![removed],
                    previous_sibling: prev,
                    next_sibling: next,
                },
            );
        }
        Ok(BoaValue::undefined())
    });
    set_method(&proto, ctx, state, "insertBefore", 2, |this, args, state, ctx| {
        let parent = this_node(this)?;
        let child = arg_node(args, 0)?;
        let reference = arg_node_or_null(args, 1)?;
        let old_parent = parent_node(&child);
        let (old_prev, old_next) = match &old_parent {
            Some(_) => (previous_sibling(&child), next_sibling(&child)),
            None => (None, None),
        };
        insert_before(&parent, child.clone(), reference.as_ref()).map_err(dom_err)?;
        mark_mutated(state);
        if let Some(old) = &old_parent {
            record_dom_mutation(
                state,
                ctx,
                MutationEvent::ChildList {
                    target: old.clone(),
                    added: Vec::new(),
                    removed: vec![child.clone()],
                    previous_sibling: old_prev,
                    next_sibling: old_next,
                },
            );
        }
        record_dom_mutation(
            state,
            ctx,
            MutationEvent::ChildList {
                target: parent.clone(),
                added: vec![child.clone()],
                removed: Vec::new(),
                previous_sibling: previous_sibling(&child),
                next_sibling: next_sibling(&child),
            },
        );
        Ok(BoaValue::from(wrap_node(&child, ctx, state)))
    });
    set_method(&proto, ctx, state, "replaceChild", 2, |this, args, state, ctx| {
        let parent = this_node(this)?;
        let new_child = arg_node(args, 0)?;
        let old_child = arg_node(args, 1)?;
        let prev = previous_sibling(&old_child);
        let next = next_sibling(&old_child);
        let removed = replace_child(&parent, new_child.clone(), &old_child).map_err(dom_err)?;
        mark_mutated(state);
        // The new child takes the old child's slot, so its
        // siblings after the op are the old child's before-op
        // siblings — computed fresh from the new child (robust to
        // the degenerate `new === old` case, where the node ends
        // up detached and `added` is empty).
        let still_child = parent
            .borrow()
            .children
            .iter()
            .any(|c| Rc::ptr_eq(c, &new_child));
        let (new_prev, new_next) = if still_child {
            (previous_sibling(&new_child), next_sibling(&new_child))
        } else {
            (prev, next)
        };
        record_dom_mutation(
            state,
            ctx,
            MutationEvent::ChildList {
                target: parent.clone(),
                added: if still_child {
                    vec![new_child]
                } else {
                    Vec::new()
                },
                removed: vec![removed.clone()],
                previous_sibling: new_prev,
                next_sibling: new_next,
            },
        );
        Ok(BoaValue::from(wrap_node(&removed, ctx, state)))
    });
    set_method(
        &proto,
        ctx,
        state,
        "addEventListener",
        2,
        |this, args, state, ctx| {
            let node = this_node(this)?;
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
            let ref_id = next_ref_id(state);
            store_in_refs(
                state,
                &format!("__cb_{ref_id}"),
                BoaValue::from(callback),
                ctx,
            );
            let ptr = Rc::as_ptr(&node) as *const () as usize;
            state
                .borrow_mut()
                .listeners
                .entry((ptr, event_type))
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
            let node = this_node(this)?;
            let event_type = arg_string(args, 0, ctx)?;
            let Some(callback) = args.get(1).and_then(|v| v.as_object()) else {
                return Ok(BoaValue::undefined());
            };
            let (capture, _once, _passive, _abort_signal) = parse_listener_options(args.get(2), ctx)?;
            let ptr = Rc::as_ptr(&node) as *const () as usize;
            // Snapshot the candidates first (no state borrow held
            // while comparing identities through `__veyra_refs`).
            let candidates: Vec<ListenerEntry> = state
                .borrow()
                .listeners
                .get(&(ptr, event_type.clone()))
                .cloned()
                .unwrap_or_default();
            let mut to_remove: Vec<u64> = Vec::new();
            for entry in &candidates {
                if entry.capture != capture {
                    continue;
                }
                // M101/M106: `on*` handlers live in the same vec
                // but are a separate registration path —
                // `removeEventListener` must not remove them
                // (spec). The live on* ref ids are the values of
                // `node_on_handlers` plus the live inline refs.
                if is_live_on_handler(state, entry.ref_id) {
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
                if let Some(entries) = state
                    .borrow_mut()
                    .listeners
                    .get_mut(&(ptr, event_type))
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
    // `attachEvent` / `detachEvent` (M100, Amendment 2): IE's
    // legacy event registration, kept alive by React 19's
    // input-value tracking. When `Hn` is false (the browser
    // lacks `"oninput" in document` — Veyra defines no `on*`
    // IDL attributes on Document/Element yet), React falls back
    // to the IE path: on every `focusin` into an input it calls
    // `target.attachEvent("onpropertychange", qn)`. Without the
    // method that threw `TypeError: not a callable function` as
    // an uncaught page error (the app still mounted — React
    // catches the commit-phase throw and re-reports it).
    // This is a REAL registration, not a stub: the listener is
    // stored in `HostState::listeners` exactly like
    // `addEventListener` (bubble phase only, `this` per the
    // existing dispatch) and fires if a `propertychange` event
    // is ever dispatched; Veyra dispatches none today, so the
    // handler is inert in practice. `type` must carry the `on`
    // prefix (IE rule); the prefix is stripped for the map key.
    // Returns `true` on success, `false` on a bad type or a
    // non-function listener (IE's boolean contract).
    set_method(
        &proto,
        ctx,
        state,
        "attachEvent",
        2,
        |this, args, state, ctx| {
            let node = this_node(this)?;
            let Some(raw_type) = args.first().and_then(|v| v.as_string()) else {
                return Ok(BoaValue::from(false));
            };
            let raw_type = raw_type.to_std_string_lossy();
            let Some(event_type) = raw_type.strip_prefix("on") else {
                return Ok(BoaValue::from(false));
            };
            let Some(callback) = args.get(1).and_then(|v| v.as_object()) else {
                return Ok(BoaValue::from(false));
            };
            if JsFunction::from_object(callback.clone()).is_none() {
                return Ok(BoaValue::from(false));
            }
            let ref_id = next_ref_id(state);
            store_in_refs(
                state,
                &format!("__cb_{ref_id}"),
                BoaValue::from(callback),
                ctx,
            );
            let ptr = Rc::as_ptr(&node) as *const () as usize;
            state
                .borrow_mut()
                .listeners
                .entry((ptr, event_type.to_string()))
                .or_default()
                .push(ListenerEntry {
                    ref_id,
                    capture: false,
                    once: false,
                    passive: false,
                    abort_signal: None,
                });
            Ok(BoaValue::from(true))
        },
    );
    set_method(
        &proto,
        ctx,
        state,
        "detachEvent",
        2,
        |this, args, state, ctx| {
            let node = this_node(this)?;
            let Some(raw_type) = args.first().and_then(|v| v.as_string()) else {
                return Ok(BoaValue::from(false));
            };
            let raw_type = raw_type.to_std_string_lossy();
            let Some(event_type) = raw_type.strip_prefix("on") else {
                return Ok(BoaValue::from(false));
            };
            let Some(callback) = args.get(1).and_then(|v| v.as_object()) else {
                return Ok(BoaValue::from(false));
            };
            let ptr = Rc::as_ptr(&node) as *const () as usize;
            // Same snapshot-then-remove shape as
            // `removeEventListener` above (bubble listeners only:
            // `attachEvent` never registers a capture listener).
            let candidates: Vec<ListenerEntry> = state
                .borrow()
                .listeners
                .get(&(ptr, event_type.to_string()))
                .cloned()
                .unwrap_or_default();
            let mut to_remove: Vec<u64> = Vec::new();
            for entry in &candidates {
                if entry.capture {
                    continue;
                }
                // M101/M106: same as `removeEventListener` above
                // — an `on*` handler is a separate registration
                // path, `detachEvent` (the `attachEvent`
                // counterpart) must not remove it.
                if is_live_on_handler(state, entry.ref_id) {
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
                if let Some(entries) = state
                    .borrow_mut()
                    .listeners
                    .get_mut(&(ptr, event_type.to_string()))
                {
                    entries.retain(|e| !to_remove.contains(&e.ref_id));
                }
                for id in &to_remove {
                    delete_from_refs(state, &format!("__cb_{id}"), ctx);
                }
            }
            Ok(BoaValue::from(!to_remove.is_empty()))
        },
    );
    set_method(&proto, ctx, state, "dispatchEvent", 1, |this, args, state, ctx| {
        // `Node.prototype.dispatchEvent` (M28): the entry point for
        // an already-constructed event. Document inherits it
        // through the document proto's chain to the node proto.
        // Mirrors the window binding (M24): same validation, same
        // InvalidStateError message, same boolean return.
        let node = this_node(this)?;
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
        // M267: pre-activation flips checkedness before the
        // click dispatch (script dispatch is untrusted).
        let is_click = event_state.borrow().event_type == "click";
        let pre = if is_click {
            crate::form::begin_click_activation(state, &node)
        } else {
            None
        };
        let result =
            crate::events::dispatch_event_at_node(ctx, state, &node, &event_state, &event_obj);
        if is_click {
            crate::form::finish_click_activation(ctx, state, &node, result, pre, false);
        }
        Ok(js_bool(result))
    });
    set_method(&proto, ctx, state, "click", 0, |this, _args, state, ctx| {
        let node = this_node(this)?;
        // M66: `element.click()` runs the click default action
        // when the event was not prevented (Chrome's activation
        // behaviour — the same choke point as the engine's
        // `dispatch_click` and the CDP mouse path).
        // M267: disabled form controls do not fire click at all;
        // script click is untrusted; pre-activation first.
        if matches!(node.borrow().tag_name_lower().as_deref(),
            Some("input") | Some("button") | Some("select") | Some("textarea"))
            && node.borrow().get_attribute("disabled").is_some()
        {
            return Ok(BoaValue::undefined());
        }
        let pre = crate::form::begin_click_activation(state, &node);
        let result = crate::events::dispatch_js_event_untrusted(ctx, state, &node, "click", true, true);
        crate::form::finish_click_activation(ctx, state, &node, result, pre, false);
        Ok(BoaValue::undefined())
    });

    // M268: pointer capture (Pointer Events). Capture map
    // lives in shared state; engine pointer/mouse dispatch
    // retargets to the capture node and implicitly releases
    // after pointerup/pointercancel (runtime.rs).
    set_method(&proto, ctx, state, "setPointerCapture", 1, |this, args, state, ctx| {
        let node = this_node(this)?;
        let id = args.first().map(|v| v.to_number(ctx)).transpose()
            .map_err(|e| e)?.unwrap_or(0.0) as i64;
        let old = {
            let shared = state.borrow().shared.clone();
            let mut sh = shared.borrow_mut();
            sh.pointer_captures.insert(id, node.clone())
        };
        if let Some(old) = old {
            if !std::rc::Rc::ptr_eq(&old, &node) {
                crate::events::dispatch_js_event(ctx, state, &old, "lostpointercapture", true, false);
            } else {
                return Ok(BoaValue::undefined());
            }
        }
        crate::events::dispatch_js_event(ctx, state, &node, "gotpointercapture", true, false);
        Ok(BoaValue::undefined())
    });
    set_method(&proto, ctx, state, "releasePointerCapture", 1, |this, args, state, ctx| {
        let node = this_node(this)?;
        let id = args.first().map(|v| v.to_number(ctx)).transpose()
            .map_err(|e| e)?.unwrap_or(0.0) as i64;
        let held = {
            let shared = state.borrow().shared.clone();
            let sh = shared.borrow();
            sh.pointer_captures.get(&id)
                .map(|n| std::rc::Rc::ptr_eq(n, &node))
                .unwrap_or(false)
        };
        if !held {
            return Err(throw_named(ctx, "NotFoundError",
                "releasePointerCapture: pointer is not captured by this element"));
        }
        {
            let shared = state.borrow().shared.clone();
            shared.borrow_mut().pointer_captures.remove(&id);
        }
        crate::events::dispatch_js_event(ctx, state, &node, "lostpointercapture", true, false);
        Ok(BoaValue::undefined())
    });
    set_method(&proto, ctx, state, "hasPointerCapture", 1, |this, args, state, ctx| {
        let node = this_node(this)?;
        let id = args.first().map(|v| v.to_number(ctx)).transpose()
            .map_err(|e| e)?.unwrap_or(0.0) as i64;
        let shared = state.borrow().shared.clone();
        let held = shared.borrow().pointer_captures.get(&id)
            .map(|n| std::rc::Rc::ptr_eq(n, &node))
            .unwrap_or(false);
        Ok(js_bool(held))
    });

    // -- accessors --
    let get = native_fn(ctx, "get nodeType", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        let n = match node.borrow().kind {
            NodeKind::Document => 9,
            NodeKind::DocumentType { .. } => 10,
            NodeKind::Element(_) => 1,
            NodeKind::Text(_) => 3,
            NodeKind::CdataSection(_) => 4,
            NodeKind::ProcessingInstruction { .. } => 7,
            NodeKind::Comment(_) => 8,
            NodeKind::DocumentFragment | NodeKind::ShadowRoot { .. } => 11,
        };
        Ok(BoaValue::from(n))
    });
    define_accessor(&proto, "nodeType", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get nodeName", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        let borrowed = node.borrow();
        let name = match &borrowed.kind {
            NodeKind::Document => "#document".to_string(),
            NodeKind::DocumentType { name, .. } => name.clone(),
            // M86 §0.4: upper-cased iff the element is in the HTML
            // namespace; foreign elements keep the stored form.
            NodeKind::Element(_) => {
                let tag = borrowed.tag_name().unwrap_or("");
                // M243: uppercase iff HTML namespace AND the
                // node document is an HTML document (XHTML
                // DOMParser documents keep qualified case).
                if borrowed.namespace() == Some(Namespace::Html)
                    && in_html_document(&node)
                {
                    tag.to_ascii_uppercase()
                } else {
                    tag.to_string()
                }
            }
            NodeKind::Text(_) => "#text".to_string(),
            NodeKind::CdataSection(_) => "#cdata-section".to_string(),
            NodeKind::ProcessingInstruction { target, .. } => target.clone(),
            NodeKind::Comment(_) => "#comment".to_string(),
            NodeKind::DocumentFragment | NodeKind::ShadowRoot { .. } => {
                "#document-fragment".to_string()
            }
        };
        Ok(js_str(&name))
    });
    define_accessor(&proto, "nodeName", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get parentNode", 0, state, |this, _args, state, ctx| {
        let node = this_node(this)?;
        match parent_node(&node) {
            Some(parent) => Ok(BoaValue::from(wrap_node(&parent, ctx, state))),
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(&proto, "parentNode", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get parentElement", 0, state, |this, _args, state, ctx| {
        let node = this_node(this)?;
        match parent_node(&node) {
            Some(parent) if matches!(parent.borrow().kind, NodeKind::Element(_)) => {
                Ok(BoaValue::from(wrap_node(&parent, ctx, state)))
            }
            _ => Ok(BoaValue::null()),
        }
    });
    define_accessor(&proto, "parentElement", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get childNodes", 0, state, |this, _args, state, ctx| {
        let node = this_node(this)?;
        // M158: live `NodeList` ([SameObject] — cached per
        // (node, accessor)), not a fresh array snapshot.
        cached_collection(
            state,
            &node,
            CollectionFilter::Children,
            CollectionKind::NodeList,
            true,
            "childNodes",
            ctx,
        )
    });
    define_accessor(&proto, "childNodes", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get children", 0, state, |this, _args, state, ctx| {
        let node = this_node(this)?;
        // M158: live `HTMLCollection` ([SameObject]).
        cached_collection(
            state,
            &node,
            CollectionFilter::ElementChildren,
            CollectionKind::HtmlCollection,
            true,
            "children",
            ctx,
        )
    });
    define_accessor(&proto, "children", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get textContent", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        Ok(js_str(&text_content(&node)))
    });
    let set = native_fn(ctx, "set textContent", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        let value = arg_string_null_empty(args, 0, ctx)?;
        set_text_content(&node, &value, state, ctx);
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });
    define_accessor(&proto, "textContent", Some(get), Some(set), ctx)?;

    // M241: `Node.baseURI` — the node document's base URL
    // (document URL with `<base href>` applied), for every
    // node kind, not just Document (M213 had it there only;
    // `element.baseURI` read undefined — audit M240).
    let get = native_fn(ctx, "get baseURI", 0, state, |this, _args, state, _ctx| {
        let node = this_node(this)?;
        let mut root = node.clone();
        while let Some(parent) = parent_node(&root) {
            root = parent;
        }
        let url = crate::frame_bindings::document_url_for(state, &root);
        Ok(js_str(&veyra_core::document_base_url_from_root(&root, &url)))
    });
    define_accessor(&proto, "baseURI", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get innerHTML", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        Ok(js_str(&inner_html(&node)))
    });
    let set = native_fn(ctx, "set innerHTML", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        let html = arg_string_null_empty(args, 0, ctx)?;
        // Only elements have a fragment context; other node kinds
        // ignore the set (a Document has no innerHTML setter).
        // M180: a shadow root parses in its HOST's context, a
        // plain fragment in a `div` context (adjudicated).
        let tag = match node.borrow().tag_name().map(|t| t.to_string()) {
            Some(tag) => tag,
            None if node.borrow().is_shadow_root() => shadow_host(&node)
                .and_then(|host| host.borrow().tag_name().map(|t| t.to_string()))
                .unwrap_or_else(|| "div".to_string()),
            None if matches!(node.borrow().kind, NodeKind::DocumentFragment) => {
                "div".to_string()
            }
            None => return Ok(BoaValue::undefined()),
        };
        let fragment = parse_fragment(&html, &tag);
        let old_children = node.borrow().children.clone();
        clear_children(&node);
        let mut added = Vec::new();
        for child in fragment {
            if append_child(&node, child.clone()).is_ok() {
                added.push(child);
            }
        }
        // Declarative shadow DOM (M180): a top-level
        // `<template shadowrootmode>` attaches to this node.
        veyra_dom::attach_declarative_shadow_roots(&node);
        mark_mutated(state);
        if !old_children.is_empty() || !added.is_empty() {
            record_dom_mutation(
                state,
                ctx,
                MutationEvent::ChildList {
                    target: node.clone(),
                    added,
                    removed: old_children,
                    previous_sibling: None,
                    next_sibling: None,
                },
            );
        }
        Ok(BoaValue::undefined())
    });
    define_accessor(&proto, "innerHTML", Some(get), Some(set), ctx)?;
    // M268: `getHTML()` / `setHTMLUnsafe()` (DOM Parsing
    // update). Tier 1: getHTML serializes light-DOM children
    // exactly like innerHTML; serializable shadow-root
    // serialization is the documented remainder.
    // setHTMLUnsafe is the innerHTML fragment parse (the
    // "unsafe" name = no sanitizer, which we do not have).
    set_method(&proto, ctx, state, "getHTML", 0, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        Ok(js_str(&inner_html(&node)))
    });
    set_method(&proto, ctx, state, "setHTMLUnsafe", 1, |this, args, state, ctx| {
        let node = this_node(this)?;
        let html = arg_string_null_empty(args, 0, ctx)?;
        let tag = match node.borrow().tag_name().map(|t| t.to_string()) {
            Some(tag) => tag,
            None if node.borrow().is_shadow_root() => shadow_host(&node)
                .and_then(|host| host.borrow().tag_name().map(|t| t.to_string()))
                .unwrap_or_else(|| "div".to_string()),
            None if matches!(node.borrow().kind, NodeKind::DocumentFragment) => {
                "div".to_string()
            }
            None => return Ok(BoaValue::undefined()),
        };
        let fragment = parse_fragment(&html, &tag);
        let old_children = node.borrow().children.clone();
        clear_children(&node);
        let mut added = Vec::new();
        for child in fragment {
            if append_child(&node, child.clone()).is_ok() {
                added.push(child);
            }
        }
        veyra_dom::attach_declarative_shadow_roots(&node);
        mark_mutated(state);
        if !old_children.is_empty() || !added.is_empty() {
            record_dom_mutation(
                state,
                ctx,
                MutationEvent::ChildList {
                    target: node.clone(),
                    added,
                    removed: old_children,
                    previous_sibling: None,
                    next_sibling: None,
                },
            );
        }
        Ok(BoaValue::undefined())
    });
    // M129: `outerHTML` (getter-only — the setter is a follow-up).
    // Same shape as the `innerHTML` getter above, on the same
    // Node prototype: `outer_html` serializes the node including
    // itself (Document → its children, incl. the doctype).
    let get = native_fn(ctx, "get outerHTML", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        Ok(js_str(&outer_html(&node)))
    });
    // M139: the `outerHTML` setter — parse the value as a
    // fragment in the PARENT's context and replace the node
    // with the fragment's children (spec: fragment parsing
    // algorithm, context element = parent). A node with no
    // parent is a no-op; a node whose parent is a Document
    // throws `NoModificationAllowedError`. The mutation is ONE
    // ChildList record on the parent (added = fragment
    // children, removed = the node), mirroring `removeChild`
    // above. An empty fragment just removes the node.
    let set = native_fn(ctx, "set outerHTML", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        let html = arg_string(args, 0, ctx)?;
        let Some(parent) = parent_node(&node) else {
            return Ok(BoaValue::undefined());
        };
        if matches!(parent.borrow().kind, NodeKind::Document) {
            return Err(throw_named(
                ctx,
                "NoModificationAllowedError",
                "outerHTML: the parent node is a Document",
            ));
        }
        let Some(tag) = parent.borrow().tag_name().map(|t| t.to_string()) else {
            return Ok(BoaValue::undefined());
        };
        let prev = previous_sibling(&node);
        let next = next_sibling(&node);
        let fragment = parse_fragment(&html, &tag);
        let mut added = Vec::new();
        for child in fragment {
            if insert_before(&parent, child.clone(), Some(&node)).is_ok() {
                added.push(child);
            }
        }
        let removed = remove_child(&parent, &node).map_err(dom_err)?;
        mark_mutated(state);
        record_dom_mutation(
            state,
            ctx,
            MutationEvent::ChildList {
                target: parent.clone(),
                added,
                removed: vec![removed],
                previous_sibling: prev,
                next_sibling: next,
            },
        );
        Ok(BoaValue::undefined())
    });
    define_accessor(&proto, "outerHTML", Some(get), Some(set), ctx)?;

    // `Element.innerText` (M48): the style-aware rendered-text
    // getter (`inner_text`, same module shape as the pure
    // algorithm) + the `<br>`-joining setter (`set_inner_text`,
    // mirroring `set_text_content`). The getter needs the style
    // hook — without it the runtime is bare and it throws the
    // same `TypeError` class as `checkVisibility`, never a
    // silently wrong empty string. On a Document node the getter
    // walks from the document (like `textContent`); the setter
    // on a Document is a no-op.
    let get = native_fn(ctx, "get innerText", 0, state, |this, _args, state, _ctx| {
        let node = this_node(this)?;
        let hook = state.borrow().shared.borrow().style_hook.clone();
        let Some(hook) = hook else {
            return Err(type_error(
                "innerText requires a layout engine (no style hook installed)",
            ));
        };
        Ok(js_str(&inner_text(&node, &*hook)))
    });
    let set = native_fn(ctx, "set innerText", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        let value = arg_string_null_empty(args, 0, ctx)?;
        set_inner_text(&node, &value, state, ctx);
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });
    define_accessor(&proto, "innerText", Some(get), Some(set), ctx)?;

    // `Node.namespaceURI` (M48, D1): the element's namespace as
    // its standard URI; `null` for Document / other kinds
    // (browsers return `null` for Document nodes). The driver
    // (`locator.innerText()`) requires this to exist and equal
    // the XHTML namespace before it reads `innerText`.
    let get = native_fn(ctx, "get namespaceURI", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        // Named borrow (the file's usual pattern): a temporary in
        // a tail-position match does not live long enough here.
        let namespace = node.borrow().namespace();
        match namespace {
            // M86: `Namespace::uri` covers all four variants,
            // including `Other(uri)` (arbitrary namespace URIs).
            Some(ns) => Ok(js_str(&ns.uri())),
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(&proto, "namespaceURI", Some(get), None, ctx)?;

    // `CharacterData.data` (M23; M242: Text AND Comment — the
    // constructible Comment exposed the text-only gate). Other
    // node kinds read `undefined` and ignore the set. The
    // setter changes the data in place and records a
    // characterData record; unchanged data records nothing.
    let get = native_fn(ctx, "get data", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        // Named borrow (the file's usual pattern): a temporary in a
        // tail-position match does not live long enough here.
        let borrowed = node.borrow();
        match &borrowed.kind {
            NodeKind::Text(data)
            | NodeKind::Comment(data)
            | NodeKind::CdataSection(data)
            | NodeKind::ProcessingInstruction { data, .. } => Ok(js_str(data)),
            _ => Ok(BoaValue::undefined()),
        }
    });
    let set = native_fn(ctx, "set data", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        let value = arg_string(args, 0, ctx)?;
        if !matches!(
            node.borrow().kind,
            NodeKind::Text(_)
            | NodeKind::Comment(_)
            | NodeKind::CdataSection(_)
            | NodeKind::ProcessingInstruction { .. }
        ) {
            return Ok(BoaValue::undefined());
        }
        set_character_data(&node, &value, state, ctx);
        Ok(BoaValue::undefined())
    });
    define_accessor(&proto, "data", Some(get), Some(set), ctx)?;

    // `Node.nodeValue` (M29): text / comment → their data, every
    // other kind → null. The setter changes CharacterData in
    // place (same record as `data`); other kinds are a silent
    // no-op (spec: their nodeValue is null).
    let get = native_fn(ctx, "get nodeValue", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        let borrowed = node.borrow();
        match &borrowed.kind {
            NodeKind::Text(data)
            | NodeKind::Comment(data)
            | NodeKind::CdataSection(data)
            | NodeKind::ProcessingInstruction { data, .. } => Ok(js_str(data)),
            _ => Ok(BoaValue::null()),
        }
    });
    let set = native_fn(ctx, "set nodeValue", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        let value = arg_string(args, 0, ctx)?;
        set_character_data(&node, &value, state, ctx);
        Ok(BoaValue::undefined())
    });
    define_accessor(&proto, "nodeValue", Some(get), Some(set), ctx)?;

    // M236 CharacterData methods (were absent): length,
    // substringData/appendData/insertData/deleteData/
    // replaceData on text+comment, splitText on text. All
    // offsets UTF-16; mutations run the replace-data /
    // split live-range hooks.
    let get = native_fn(ctx, "get length", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        let borrowed = node.borrow();
        match &borrowed.kind {
            NodeKind::Text(data)
            | NodeKind::Comment(data)
            | NodeKind::CdataSection(data)
            | NodeKind::ProcessingInstruction { data, .. } => {
                Ok(BoaValue::from(veyra_dom::live_range::utf16_len(data) as f64))
            }
            _ => Ok(BoaValue::undefined()),
        }
    });
    define_accessor(&proto, "length", Some(get), None, ctx)?;
    set_method(&proto, ctx, state, "substringData", 2, |this, args, _state, ctx| {
        let node = this_node(this)?;
        let data = match &node.borrow().kind {
            NodeKind::Text(d)
            | NodeKind::Comment(d)
            | NodeKind::CdataSection(d)
            | NodeKind::ProcessingInstruction { data: d, .. } => d.clone(),
            _ => return Err(type_error("substringData on a non-character-data node")),
        };
        let offset = char_data_arg_offset(args, 0);
        if offset > veyra_dom::live_range::utf16_len(&data) {
            return Err(throw_dom_exception(ctx, "IndexSizeError", "offset out of range"));
        }
        let count = char_data_arg_offset(args, 1);
        Ok(js_str(&veyra_dom::live_range::slice_utf16(
            &data,
            offset,
            offset.saturating_add(count),
        )))
    });
    set_method(&proto, ctx, state, "appendData", 1, |this, args, state, ctx| {
        let node = this_node(this)?;
        let data = arg_string(args, 0, ctx)?;
        let len = match &node.borrow().kind {
            NodeKind::Text(d)
            | NodeKind::Comment(d)
            | NodeKind::CdataSection(d)
            | NodeKind::ProcessingInstruction { data: d, .. } => veyra_dom::live_range::utf16_len(d),
            _ => return Err(type_error("appendData on a non-character-data node")),
        };
        replace_data_range(&node, len, 0, &data, state, ctx)?;
        Ok(BoaValue::undefined())
    });
    set_method(&proto, ctx, state, "insertData", 2, |this, args, state, ctx| {
        let node = this_node(this)?;
        let offset = char_data_arg_offset(args, 0);
        let data = arg_string(args, 1, ctx)?;
        replace_data_range(&node, offset, 0, &data, state, ctx)?;
        Ok(BoaValue::undefined())
    });
    set_method(&proto, ctx, state, "deleteData", 2, |this, args, state, ctx| {
        let node = this_node(this)?;
        let offset = char_data_arg_offset(args, 0);
        let count = char_data_arg_offset(args, 1);
        replace_data_range(&node, offset, count, "", state, ctx)?;
        Ok(BoaValue::undefined())
    });
    set_method(&proto, ctx, state, "replaceData", 3, |this, args, state, ctx| {
        let node = this_node(this)?;
        let offset = char_data_arg_offset(args, 0);
        let count = char_data_arg_offset(args, 1);
        let data = arg_string(args, 2, ctx)?;
        replace_data_range(&node, offset, count, &data, state, ctx)?;
        Ok(BoaValue::undefined())
    });
    set_method(&proto, ctx, state, "splitText", 1, |this, args, state, ctx| {
        let node = this_node(this)?;
        let data = match &node.borrow().kind {
            NodeKind::Text(d) => d.clone(),
            _ => return Err(type_error("splitText on a non-text node")),
        };
        let offset = char_data_arg_offset(args, 0);
        let len = veyra_dom::live_range::utf16_len(&data);
        if offset > len {
            return Err(throw_dom_exception(ctx, "IndexSizeError", "offset out of range"));
        }
        let tail = veyra_dom::live_range::slice_utf16(&data, offset, usize::MAX);
        let head = veyra_dom::live_range::slice_utf16(&data, 0, offset);
        let new_node = Node::text(&tail);
        // Split hook first (parent boundary at index+1 shifts
        // once), tail insertion suppressed so it does not
        // shift again.
        veyra_dom::live_range::on_split(&node, offset, &new_node);
        if let NodeKind::Text(d) = &mut node.borrow_mut().kind {
            *d = head;
        }
        if let Some(parent) = parent_node(&node) {
            let next = next_sibling(&node);
            {
                let _guard = veyra_dom::live_range::suppress();
                let _ = insert_before(&parent, new_node.clone(), next.as_ref());
            }
            record_dom_mutation(
                state,
                ctx,
                MutationEvent::ChildList {
                    target: parent,
                    added: vec![new_node.clone()],
                    removed: Vec::new(),
                    previous_sibling: Some(node.clone()),
                    next_sibling: next,
                },
            );
        }
        mark_mutated(state);
        record_dom_mutation(
            state,
            ctx,
            MutationEvent::CharacterData {
                target: node.clone(),
                old_value: Some(data),
            },
        );
        Ok(BoaValue::from(wrap_node(&new_node, ctx, state)))
    });

    // Traversal accessors (M29): first/last child, siblings,
    // owner document. All return `null` at the edges, and wrapper
    // identity is preserved through `wrap_node` (`firstChild ===
    // childNodes[0]`).
    let get = native_fn(ctx, "get firstChild", 0, state, |this, _args, state, ctx| {
        let node = this_node(this)?;
        // Named borrow (the file's usual pattern): a temporary in
        // a tail-position match does not live long enough here.
        let first = node.borrow().children.first().cloned();
        match first {
            Some(child) => Ok(BoaValue::from(wrap_node(&child, ctx, state))),
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(&proto, "firstChild", Some(get), None, ctx)?;

    // `firstElementChild` (M133, ParentNode): the first child
    // that is an element, or `null`. Same shape as `firstChild`
    // above — a fresh read of `children` on every get (live),
    // wrapped via `wrap_node` so identity holds
    // (`firstElementChild === children[0]` when the first child
    // is an element). Lives on the Node prototype like
    // `firstChild`, so Document gets it too (Document is a
    // ParentNode per spec); text/comment nodes have no children
    // and read `null`.
    let get = native_fn(ctx, "get firstElementChild", 0, state, |this, _args, state, ctx| {
        let node = this_node(this)?;
        // Named borrow (the file's usual pattern): a temporary in
        // a tail-position match does not live long enough here.
        let first = node
            .borrow()
            .children
            .iter()
            .find(|c| matches!(c.borrow().kind, NodeKind::Element(_)))
            .cloned();
        match first {
            Some(child) => Ok(BoaValue::from(wrap_node(&child, ctx, state))),
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(&proto, "firstElementChild", Some(get), None, ctx)?;

    // `lastElementChild` (M171, ParentNode): the last child
    // that is an element, or `null`. Mirror of
    // `firstElementChild` above — fresh read on every get
    // (live), `wrap_node` identity (`lastElementChild ===
    // children[children.length - 1]` when the last child is an
    // element). Same Node-proto placement as `firstElementChild`
    // (see that comment): Document gets it too (ParentNode).
    let get = native_fn(ctx, "get lastElementChild", 0, state, |this, _args, state, ctx| {
        let node = this_node(this)?;
        let last = node
            .borrow()
            .children
            .iter()
            .rev()
            .find(|c| matches!(c.borrow().kind, NodeKind::Element(_)))
            .cloned();
        match last {
            Some(child) => Ok(BoaValue::from(wrap_node(&child, ctx, state))),
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(&proto, "lastElementChild", Some(get), None, ctx)?;

    // `childElementCount` (M171, ParentNode): the number of
    // element children. Same live read as the two accessors
    // above; the count follows the `rowIndex` / `cellIndex`
    // pattern (`BoaValue::from(n as f64)`).
    let get = native_fn(ctx, "get childElementCount", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        let count = node
            .borrow()
            .children
            .iter()
            .filter(|c| matches!(c.borrow().kind, NodeKind::Element(_)))
            .count();
        Ok(BoaValue::from(count as f64))
    });
    define_accessor(&proto, "childElementCount", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get lastChild", 0, state, |this, _args, state, ctx| {
        let node = this_node(this)?;
        let last = node.borrow().children.last().cloned();
        match last {
            Some(child) => Ok(BoaValue::from(wrap_node(&child, ctx, state))),
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(&proto, "lastChild", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get nextSibling", 0, state, |this, _args, state, ctx| {
        let node = this_node(this)?;
        match next_sibling(&node) {
            Some(sibling) => Ok(BoaValue::from(wrap_node(&sibling, ctx, state))),
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(&proto, "nextSibling", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get previousSibling", 0, state, |this, _args, state, ctx| {
        let node = this_node(this)?;
        match previous_sibling(&node) {
            Some(sibling) => Ok(BoaValue::from(wrap_node(&sibling, ctx, state))),
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(&proto, "previousSibling", Some(get), None, ctx)?;

    // `previousElementSibling` / `nextElementSibling` (M171,
    // NonDocumentTypeChildNode): the nearest ELEMENT sibling in
    // each direction, or `null`. The walk uses the all-node
    // `previous_sibling` / `next_sibling` helpers (node.rs) and
    // skips text / comment / doctype nodes; a detached node (no
    // parent) reads `null` (spec agrees — no parent, no
    // siblings). Placement: Node proto, like `firstElementChild`
    // — see §5 D1 of the M171 eval: a spec-faithful split
    // (Element proto + CharacterData proto) is NOT possible
    // here, because Veyra has no CharacterData proto/global
    // and `cdp-node-global.mjs` pins a text node's prototype
    // to `Node.prototype`; so Document / DocumentType
    // over-expose the pair (they read `null`, the value is
    // right, the property should not exist). Element-proto-only
    // was rejected: text / comment nodes are the pair's main
    // users and would lose it entirely.
    let get = native_fn(ctx, "get previousElementSibling", 0, state, |this, _args, state, ctx| {
        let node = this_node(this)?;
        let mut current = node;
        loop {
            match previous_sibling(&current) {
                Some(sibling) => {
                    if matches!(sibling.borrow().kind, NodeKind::Element(_)) {
                        return Ok(BoaValue::from(wrap_node(&sibling, ctx, state)));
                    }
                    current = sibling;
                }
                None => return Ok(BoaValue::null()),
            }
        }
    });
    define_accessor(&proto, "previousElementSibling", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get nextElementSibling", 0, state, |this, _args, state, ctx| {
        let node = this_node(this)?;
        let mut current = node;
        loop {
            match next_sibling(&current) {
                Some(sibling) => {
                    if matches!(sibling.borrow().kind, NodeKind::Element(_)) {
                        return Ok(BoaValue::from(wrap_node(&sibling, ctx, state)));
                    }
                    current = sibling;
                }
                None => return Ok(BoaValue::null()),
            }
        }
    });
    define_accessor(&proto, "nextElementSibling", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get ownerDocument", 0, state, |this, _args, state, ctx| {
        let node = this_node(this)?;
        // The document itself has no owner; every other node in
        // this runtime belongs to the one document (`HostState::
        // document_root` — Veyra has a single document per
        // engine, so detached nodes report it too, per spec the
        // document that created them).
        if matches!(node.borrow().kind, NodeKind::Document) {
            return Ok(BoaValue::null());
        }
        // M243: a node inside a DOMParser/responseXML
        // document reports THAT document; only a detached
        // subtree falls back to the realm document.
        let root = root_of(&node, true);
        let doc = if matches!(root.borrow().kind, NodeKind::Document) {
            root
        } else {
            state.borrow().shared.borrow().document_root.clone()
        };
        Ok(BoaValue::from(wrap_node(&doc, ctx, state)))
    });
    define_accessor(&proto, "ownerDocument", Some(get), None, ctx)?;

    // `Node.isConnected` (M33): read-only. A node is connected iff
    // the parent-chain walk from it reaches the Document node. The
    // document itself is connected (0 steps); a node created with
    // `createElement` but never appended is not; a detached subtree
    // is not. No new state — the walk uses `parent_node`, which
    // already exists.
    let get = native_fn(ctx, "get isConnected", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        // Shadow-including (M180): a node in a shadow tree is
        // connected iff its host chain reaches the document.
        let mut current = node;
        loop {
            if matches!(current.borrow().kind, NodeKind::Document) {
                return Ok(BoaValue::from(true));
            }
            match composed_parent(&current) {
                Some(parent) => current = parent,
                None => return Ok(BoaValue::from(false)),
            }
        }
    });
    define_accessor(&proto, "isConnected", Some(get), None, ctx)?;

    // `Node.contains(other)` (M54 — found by Gate 1, not in
    // the plan's audit): the Playwright text engine calls
    // `document.head.contains(element)` for EVERY element in
    // `shouldSkipForTextMatching`, so `page.$('text=...')`
    // cannot work without it. `true` when `other` is this node
    // or a descendant; a missing / `null` / `undefined`
    // argument → `false` (spec); a present non-node argument
    // → `TypeError` (Chrome behaviour, via `arg_node_or_null`).
    set_method(&proto, ctx, state, "contains", 1, |this, args, _state, _ctx| {
        let node = this_node(this)?;
        let Some(other) = arg_node_or_null(args, 0)? else {
            return Ok(js_bool(false));
        };
        // Shadow-including inclusive ancestor (M180).
        let mut current = other;
        loop {
            if Rc::ptr_eq(&current, &node) {
                return Ok(js_bool(true));
            }
            match composed_parent(&current) {
                Some(parent) => current = parent,
                None => return Ok(js_bool(false)),
            }
        }
    });

    // `Node.getRootNode()` (M38; `composed` honored since
    // M180): the topmost ancestor of the node's tree — the
    // shadow root inside a shadow tree, the `Document` for
    // in-document nodes or with `{composed:true}`.
    set_method(&proto, ctx, state, "getRootNode", 0, |this, args, state, ctx| {
        let node = this_node(this)?;
        let composed = args
            .first()
            .and_then(|v| v.as_object())
            .and_then(|obj| obj.get(JsString::from("composed"), ctx).ok())
            .map(|v| v.to_boolean())
            .unwrap_or(false);
        let root = root_of(&node, composed);
        Ok(BoaValue::from(wrap_node(&root, ctx, state)))
    });

    // `Node.assignedSlot` (M180).
    crate::shadow_bindings::install_assigned_slot(&proto, ctx, state)?;

    // `on*` event handlers (M101): the whole
    // GlobalEventHandlers + WindowEventHandlers family on the
    // node proto — Document inherits through the chain.
    install_node_event_handlers(&proto, ctx, state)?;

    Ok(proto)
}

// ---------------------------------------------------------------------------
// Element prototype (chains to the node prototype)
// ---------------------------------------------------------------------------

/// (constructor name, tags) — ONE table drives the per-tag
/// prototypes, the constructors, and `prototype_for` (M54).
/// `h1`–`h6` share `HTMLHeadingElement`; `thead` / `tbody` /
/// `tfoot` share `HTMLTableSectionElement`; `td` / `th` share
/// `HTMLTableCellElement` (Chrome's mappings).
const HTML_ELEMENT_TABLE: &[(&str, &[&str])] = &[
    ("HTMLAnchorElement", &["a"]),
    ("HTMLAreaElement", &["area"]),
    ("HTMLAudioElement", &["audio"]),
    ("HTMLBodyElement", &["body"]),
    ("HTMLButtonElement", &["button"]),
    ("HTMLCanvasElement", &["canvas"]),
    ("HTMLDialogElement", &["dialog"]),
    ("HTMLDetailsElement", &["details"]),
    ("HTMLTemplateElement", &["template"]),
    ("HTMLDivElement", &["div"]),
    ("HTMLFormElement", &["form"]),
    ("HTMLFieldSetElement", &["fieldset"]),
    ("HTMLHeadingElement", &["h1", "h2", "h3", "h4", "h5", "h6"]),
    ("HTMLHeadElement", &["head"]),
    ("HTMLHtmlElement", &["html"]),
    ("HTMLIFrameElement", &["iframe"]),
    ("HTMLFrameElement", &["frame"]),
    ("HTMLFrameSetElement", &["frameset"]),
    ("HTMLImageElement", &["img"]),
    ("HTMLInputElement", &["input"]),
    // M154: `HTMLLabelElement` (+ `meter` / `output` / `progress`
    // constructors, so `.labels` has a prototype to live on).
    ("HTMLLabelElement", &["label"]),
    ("HTMLLIElement", &["li"]),
    ("HTMLLinkElement", &["link"]),
    // M147: `HTMLMediaElement` has NO tags — no element is a
    // bare media element — but the constructor + prototype must
    // exist (`v instanceof HTMLMediaElement`), and the
    // constructor loop builds one per table entry.
    ("HTMLMediaElement", &[]),
    ("HTMLMetaElement", &["meta"]),
    ("HTMLMeterElement", &["meter"]),
    ("HTMLOListElement", &["ol"]),
    ("HTMLOutputElement", &["output"]),
    ("HTMLUListElement", &["ul"]),
    ("HTMLOptionElement", &["option"]),
    ("HTMLVideoElement", &["video"]),
    ("HTMLParagraphElement", &["p"]),
    ("HTMLProgressElement", &["progress"]),
    ("HTMLPictureElement", &["picture"]),
    ("HTMLScriptElement", &["script"]),
    ("HTMLSourceElement", &["source"]),
    ("HTMLSelectElement", &["select"]),
    ("HTMLSlotElement", &["slot"]),
    ("HTMLSpanElement", &["span"]),
    ("HTMLStyleElement", &["style"]),
    ("HTMLTableElement", &["table"]),
    ("HTMLTableSectionElement", &["thead", "tbody", "tfoot"]),
    ("HTMLTableCellElement", &["td", "th"]),
    ("HTMLTableRowElement", &["tr"]),
    ("HTMLTextAreaElement", &["textarea"]),
    ("HTMLTitleElement", &["title"]),
];

/// Constructor name for a (lowercase) tag, or
/// `HTMLUnknownElement` for anything not in the table.
fn ctor_for_tag(tag: &str) -> &'static str {
    for (ctor, tags) in HTML_ELEMENT_TABLE {
        if tags.contains(&tag) {
            return ctor;
        }
    }
    "HTMLUnknownElement"
}

/// `__veyra_refs` key for a constructor's prototype object.
fn proto_key_for_ctor(ctor: &str) -> String {
    format!("__{ctor}_proto")
}

/// `HTMLElement.prototype` (M54): chains to
/// `element_proto`; carries nothing of its own yet
/// (`focus` / `blur` stay on `element_proto`, per the plan).
/// Stored in `__veyra_refs` as `__html_element_proto`.
fn build_html_element_proto(element_proto: &JsObject) -> Result<JsObject, JsError> {
    Ok(JsObject::from_proto_and_data(
        Some(element_proto.clone()),
        (),
    ))
}

/// `HTMLElement.dataset` / `SVGElement.dataset` (M230): the
/// live `DOMStringMap`-like proxy (one per element, cached
/// in `__veyra_refs` — see `dataset_bindings::element_dataset`).
/// Getter only: `dataset` is a readonly accessor in the IDL.
/// Installed on the HTMLElement and SVGElement prototypes
/// (both carry `dataset` in the standards), NOT on plain
/// `Element`.
fn install_dataset_accessor(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let get = native_fn(ctx, "get dataset", 0, state, |this, _args, state, ctx| {
        let node = this_node(this)?;
        crate::dataset_bindings::element_dataset(state, &node, ctx)
    });
    define_accessor(proto, "dataset", Some(get), None, ctx)?;
    Ok(())
}

/// One per-tag prototype (M54): chains to
/// `HTMLElement.prototype` — except `video` / `audio`, which
/// chain through the `HTMLMediaElement` prototype passed in
/// as `html_element_proto` by the constructor loop (M147:
/// `v instanceof HTMLMediaElement`). `input` / `textarea`
/// get the input value model (`install_input_members`);
/// `img` gets the image members (`install_image_members`);
/// `canvas` gets the canvas members (`install_canvas_members`,
/// M85); `audio` / `video` / media get the media members
/// (`install_media_members`, M147); every other tag gets the
/// bare chain (no own members yet).
fn build_html_tag_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    ctor: &str,
    html_element_proto: &JsObject,
) -> Result<JsObject, JsError> {
    let proto = JsObject::from_proto_and_data(Some(html_element_proto.clone()), ());
    match ctor {
        "HTMLInputElement" | "HTMLTextAreaElement" => {
            install_input_members(&proto, ctx, state)?;
            crate::idl_reflect::install_input_reflect(&proto, ctx, state)?;
            crate::idl_reflect::install_input_m241(
                &proto,
                ctx,
                state,
                ctor == "HTMLTextAreaElement",
            )?;
            crate::idl_reflect::install_form_owner(&proto, ctx, state)?;
            // M154: `.labels` (a hidden input reads `undefined` —
            // the getter guards on the type, plan §3.1 shape (b)).
            install_labels_accessor(&proto, ctx, state)?;
            // M237: constraint validation members.
            crate::validation::install_validation_members(&proto, ctx, state)?;
            if ctor == "HTMLInputElement" {
                crate::validation::install_form_no_validate(&proto, ctx, state)?;
            }
        }
        "HTMLImageElement" => {
            install_image_members(&proto, ctx, state)?;
            crate::idl_reflect::install_img_reflect(&proto, ctx, state)?;
            crate::idl_reflect::install_img_m241(&proto, ctx, state)?;
        }
        "HTMLSourceElement" => install_source_members(&proto, ctx, state)?,
        "HTMLCanvasElement" => {
            crate::canvas_bindings::install_canvas_members(&proto, ctx, state)?
        }
        "HTMLMediaElement" | "HTMLAudioElement" => {
            crate::media_bindings::install_media_members(&proto, ctx, state)?
        }
        "HTMLVideoElement" => {
            crate::media_bindings::install_media_members(&proto, ctx, state)?;
            crate::media_bindings::install_video_members(&proto, ctx, state)?
        }
        "HTMLDialogElement" => {
            crate::dialog_bindings::install_dialog_members(&proto, ctx, state)?
        }
        "HTMLAnchorElement" => {
            install_anchor_members(&proto, ctx, state)?;
            crate::idl_reflect::install_anchor_url_parts(&proto, ctx, state)?;
        }
        "HTMLScriptElement" => install_script_members(&proto, ctx, state)?,
        "HTMLLinkElement" => {
            install_link_members(&proto, ctx, state)?;
            // M248: link.relList (audit M246 queue #1).
            crate::idl_reflect::token_list_accessor(&proto, ctx, state, "relList", "rel")?;
        }
        "HTMLAreaElement" => crate::idl_reflect::install_area_m248(&proto, ctx, state)?,
        "HTMLIFrameElement" => {
            crate::frame_bindings::install_iframe_members(&proto, ctx, state)?
        }
        "HTMLFrameElement" => {
            crate::frame_bindings::install_frame_members(&proto, ctx, state)?
        }
        "HTMLFrameSetElement" => {
            crate::frame_bindings::install_frameset_members(&proto, ctx, state)?
        }
        "HTMLFormElement" => {
            install_form_members(&proto, ctx, state)?;
            crate::idl_reflect::install_form_m241(&proto, ctx, state)?;
        }
        "HTMLSelectElement" => {
            install_select_members(&proto, ctx, state)?;
            crate::idl_reflect::install_select_reflect(&proto, ctx, state)?;
            crate::idl_reflect::install_select_m241(&proto, ctx, state)?;
            crate::idl_reflect::install_form_owner(&proto, ctx, state)?;
            // M154: `.labels`.
            install_labels_accessor(&proto, ctx, state)?;
            crate::validation::install_validation_members(&proto, ctx, state)?;
        }
        "HTMLButtonElement" => {
            crate::idl_reflect::install_button_reflect(&proto, ctx, state)?;
            install_labels_accessor(&proto, ctx, state)?;
            crate::validation::install_validation_members(&proto, ctx, state)?;
            crate::validation::install_form_no_validate(&proto, ctx, state)?;
        }
        "HTMLFieldSetElement" => {
            crate::validation::install_validation_members(&proto, ctx, state)?;
            crate::validation::install_fieldset_members(&proto, ctx, state)?;
            crate::idl_reflect::install_fieldset_m241(&proto, ctx, state)?;
            crate::idl_reflect::install_form_owner(&proto, ctx, state)?;
        }
        "HTMLMeterElement" => {
            // M159: the six `double` IDL attributes.
            install_meter_members(&proto, ctx, state)?;
            install_labels_accessor(&proto, ctx, state)?
        }
        "HTMLOutputElement" => {
            // M159: `value` / `defaultValue` / `type`.
            install_output_members(&proto, ctx, state)?;
            install_labels_accessor(&proto, ctx, state)?;
            crate::validation::install_validation_members(&proto, ctx, state)?;
            crate::idl_reflect::install_form_owner(&proto, ctx, state)?;
        }
        "HTMLProgressElement" => {
            // M159: `value` / `max` / `position`.
            install_progress_members(&proto, ctx, state)?;
            install_labels_accessor(&proto, ctx, state)?
        }
        "HTMLTableElement" => {
            install_table_members(&proto, ctx, state)?;
            crate::idl_reflect::install_table_m241(&proto, ctx, state)?;
        }
        "HTMLTableSectionElement" => install_table_section_members(&proto, ctx, state)?,
        "HTMLTableRowElement" => install_table_row_members(&proto, ctx, state)?,
        "HTMLTableCellElement" => install_table_cell_members(&proto, ctx, state)?,
        "HTMLLabelElement" => install_label_members(&proto, ctx, state)?,
        "HTMLOptionElement" => {
            install_option_members(&proto, ctx, state)?;
            crate::idl_reflect::install_option_reflect(&proto, ctx, state)?;
        }
        "HTMLDetailsElement" => {
            crate::idl_reflect::install_details_reflect(&proto, ctx, state)?;
        }
        "HTMLTemplateElement" => {
            crate::idl_reflect::install_template_reflect(&proto, ctx, state)?;
        }
        _ => {}
    }
    Ok(proto)
}

/// Resolve an `<img>` node's `src` to an absolute URL, or
/// `None` when there is no `src` attribute or it is empty
/// (an empty `src` never fetches — Chrome behaviour).
pub(crate) fn img_src_url(node: &NodeRef, state: &Rc<RefCell<HostState>>) -> Option<String> {
    // M213: the loaded URL is the chosen srcset candidate when
    // present (complete/natural*/currentSrc all key on it).
    let (viewport_w, viewport_h, dpr) = {
        let shared = state.borrow().shared.clone();
        let sh = shared.borrow();
        let (w, h) = sh.viewport.get();
        (w as f32, h as f32, sh.device_pixel_ratio.get())
    };
    let vp = veyra_css::Viewport::new(viewport_w, viewport_h);
    let src = veyra_core::img_element_source_url(node, viewport_w, dpr, &|m| {
        veyra_css::media_query_applies(m, &vp)
    })?;
    Some(
        resolve_url_input(&src, None, state)
            .map(|u| u.to_display())
            .unwrap_or(src),
    )
}

/// M215: `HTMLSourceElement` reflected members
/// (src/srcset/sizes/media/type raw; width/height numeric).
fn install_source_members(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    for name in ["src", "srcset", "sizes", "media", "type"] {
        let get = native_fn(ctx, &format!("get {name}"), 0, state, move |this, _args, _state, _ctx| {
            let node = this_node(this)?;
            let v = node.borrow().get_attribute(name).map(|v| v.to_string()).unwrap_or_default();
            Ok(js_str(&v))
        });
        let set = native_fn(ctx, &format!("set {name}"), 1, state, move |this, args, state, ctx| {
            let node = this_node(this)?;
            let value = arg_string(args, 0, ctx)?;
            node.borrow_mut().set_attribute(name, &value);
            mark_mutated(state);
            Ok(BoaValue::undefined())
        });
        define_accessor(proto, name, Some(get), Some(set), ctx)?;
    }
    for name in ["width", "height"] {
        let get = native_fn(ctx, &format!("get {name}"), 0, state, move |this, _args, _state, _ctx| {
            let node = this_node(this)?;
            let v = node.borrow().get_attribute(name)
                .and_then(|v| v.trim().parse::<f64>().ok()).unwrap_or(0.0);
            Ok(BoaValue::from(v))
        });
        let set = native_fn(ctx, &format!("set {name}"), 1, state, move |this, args, state, ctx| {
            let node = this_node(this)?;
            let v = args.first().map(|a| a.to_number(ctx)).transpose()?.unwrap_or(0.0);
            node.borrow_mut().set_attribute(name, &format!("{}", v as i64));
            mark_mutated(state);
            Ok(BoaValue::undefined())
        });
        define_accessor(proto, name, Some(get), Some(set), ctx)?;
    }
    Ok(())
}

/// Install the `HTMLImageElement` members on the `img`
/// prototype (M54): `src` / `complete` / `naturalWidth` /
/// `naturalHeight`.
fn install_image_members(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    // `src`: reflects the `src` attribute, resolved to an
    // absolute URL against the document URL (same resolver
    // as `new URL`); no `src` attribute → `""`.
    // Unresolvable → the raw attribute (never throws from a
    // getter). The setter updates the attribute only —
    // setting `src` after load does NOT trigger a fetch (no
    // sync fetch from a binding; a named follow-up), so
    // `complete` stays `false` for the new URL until a
    // navigation loads it.
    let get = native_fn(ctx, "get src", 0, state, |this, _args, state, _ctx| {
        let node = this_node(this)?;
        let Some(src) = node.borrow().get_attribute("src").map(|s| s.to_string()) else {
            return Ok(js_str(""));
        };
        match resolve_url_input(&src, None, state) {
            Some(url) => Ok(js_str(&url.to_href())),
            None => Ok(js_str(&src)),
        }
    });
    let set = native_fn(ctx, "set src", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        let value = arg_string(args, 0, ctx)?;
        node.borrow_mut().set_attribute("src", &value);
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "src", Some(get), Some(set), ctx)?;

    // M213: `currentSrc` — the chosen srcset candidate (or
    // src) resolved absolute; `srcset`/`sizes` reflect raw.
    {
        let get = native_fn(ctx, "get currentSrc", 0, state, |this, _args, state, _ctx| {
            let node = this_node(this)?;
            Ok(js_str(&img_src_url(&node, state).unwrap_or_default()))
        });
        define_accessor(proto, "currentSrc", Some(get), None, ctx)?;
    }
    for name in ["srcset", "sizes"] {
        let get = native_fn(ctx, &format!("get {name}"), 0, state, move |this, _args, _state, _ctx| {
            let node = this_node(this)?;
            let value = node
                .borrow()
                .get_attribute(name)
                .map(|v| v.to_string())
                .unwrap_or_default();
            Ok(js_str(&value))
        });
        let set = native_fn(ctx, &format!("set {name}"), 1, state, move |this, args, state, ctx| {
            let node = this_node(this)?;
            let value = arg_string(args, 0, ctx)?;
            node.borrow_mut().set_attribute(name, &value);
            mark_mutated(state);
            Ok(BoaValue::undefined())
        });
        define_accessor(proto, name, Some(get), Some(set), ctx)?;
    }

    // `complete`: `true` when there is no `src` (or an empty
    // one — never fetched), or when the resolved URL is in
    // the tab's image-state map as Loaded OR Failed;
    // `false` when the URL was never attempted (incl. `src`
    // set after load). No hook (bare runtime) → never
    // attempted → `false` when a `src` is present.
    let get = native_fn(ctx, "get complete", 0, state, |this, _args, state, _ctx| {
        let node = this_node(this)?;
        let Some(url) = img_src_url(&node, state) else {
            return Ok(js_bool(true));
        };
        let Some(hook) = state.borrow().shared.borrow().image_hook.clone() else {
            return Ok(js_bool(false));
        };
        Ok(js_bool(hook(&url).is_some()))
    });
    define_accessor(proto, "complete", Some(get), None, ctx)?;

    // `naturalWidth` / `naturalHeight`: the intrinsic size
    // from the image-state map when Loaded, else 0.
    let get = native_fn(ctx, "get naturalWidth", 0, state, |this, _args, state, _ctx| {
        let node = this_node(this)?;
        let Some(url) = img_src_url(&node, state) else {
            return Ok(BoaValue::from(0.0));
        };
        let width = state
            .borrow()
            .shared.borrow()
            .image_hook
            .clone()
            .and_then(|hook| hook(&url))
            .and_then(|s| match s {
                ImageState::Loaded(w, _) => Some(w),
                ImageState::Failed => None,
            })
            .unwrap_or(0);
        Ok(BoaValue::from(width as f64))
    });
    define_accessor(proto, "naturalWidth", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get naturalHeight", 0, state, |this, _args, state, _ctx| {
        let node = this_node(this)?;
        let Some(url) = img_src_url(&node, state) else {
            return Ok(BoaValue::from(0.0));
        };
        let height = state
            .borrow()
            .shared.borrow()
            .image_hook
            .clone()
            .and_then(|hook| hook(&url))
            .and_then(|s| match s {
                ImageState::Loaded(_, h) => Some(h),
                ImageState::Failed => None,
            })
            .unwrap_or(0);
        Ok(BoaValue::from(height as f64))
    });
    define_accessor(proto, "naturalHeight", Some(get), None, ctx)?;

    Ok(())
}

/// Install the `HTMLAnchorElement` members on the `a`
/// prototype (M80): `href` only. Same shape as `img.src`:
/// the getter reflects the `href` attribute, resolved to
/// an absolute URL against the document URL (same resolver
/// as `new URL`); no `href` attribute → `""`.
/// Unresolvable → the raw attribute (never throws from a
/// getter — the spec's "cannot be parsed" fallback). The
/// setter updates the attribute only — setting `href` does
/// NOT navigate (navigation happens on click, via the
/// M67 `NavigateAction` drain, not on set).
fn install_anchor_members(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let get = native_fn(ctx, "get href", 0, state, |this, _args, state, _ctx| {
        let node = this_node(this)?;
        let Some(href) = node.borrow().get_attribute("href").map(|s| s.to_string()) else {
            return Ok(js_str(""));
        };
        match resolve_url_input(&href, None, state) {
            Some(url) => Ok(js_str(&url.to_href())),
            None => Ok(js_str(&href)),
        }
    });
    let set = native_fn(ctx, "set href", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        let value = arg_string(args, 0, ctx)?;
        node.borrow_mut().set_attribute("href", &value);
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "href", Some(get), Some(set), ctx)?;

    Ok(())
}

/// M211: `HTMLScriptElement` reflected members — without
/// these, `s.src = url` was a plain JS property and the
/// attribute (hence dynamic loading) never saw it.
fn install_script_members(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    for attr in ["src", "type"] {
        let get = native_fn(ctx, "get", 0, state, move |this, _args, state, _ctx| {
            let node = this_node(this)?;
            let Some(v) = node.borrow().get_attribute(attr).map(|v| v.to_string()) else {
                return Ok(js_str(""));
            };
            if attr == "src" {
                match resolve_url_input(&v, None, state) {
                    Some(url) => return Ok(js_str(&url.to_href())),
                    None => return Ok(js_str(&v)),
                }
            }
            Ok(js_str(&v))
        });
        let set = native_fn(ctx, "set", 1, state, move |this, args, state, ctx| {
            let node = this_node(this)?;
            let value = arg_string(args, 0, ctx)?;
            node.borrow_mut().set_attribute(attr, &value);
            mark_mutated(state);
            Ok(BoaValue::undefined())
        });
        define_accessor(proto, attr, Some(get), Some(set), ctx)?;
    }
    for attr in ["async", "defer"] {
        let get = native_fn(ctx, "get", 0, state, move |this, _args, _state, _ctx| {
            let node = this_node(this)?;
            let has = node.borrow().get_attribute(attr).is_some();
            Ok(js_bool(has))
        });
        let set = native_fn(ctx, "set", 1, state, move |this, args, state, _ctx| {
            let node = this_node(this)?;
            if args.first().is_some_and(|v| v.to_boolean()) {
                node.borrow_mut().set_attribute(attr, "");
            } else {
                node.borrow_mut().remove_attribute(attr);
            }
            mark_mutated(state);
            Ok(BoaValue::undefined())
        });
        define_accessor(proto, attr, Some(get), Some(set), ctx)?;
    }
    Ok(())
}

/// M211: `HTMLLinkElement` reflected members (href/rel/type).
fn install_link_members(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    for attr in ["href", "rel", "type"] {
        let get = native_fn(ctx, "get", 0, state, move |this, _args, state, _ctx| {
            let node = this_node(this)?;
            let Some(v) = node.borrow().get_attribute(attr).map(|v| v.to_string()) else {
                return Ok(js_str(""));
            };
            if attr == "href" {
                match resolve_url_input(&v, None, state) {
                    Some(url) => return Ok(js_str(&url.to_href())),
                    None => return Ok(js_str(&v)),
                }
            }
            Ok(js_str(&v))
        });
        let set = native_fn(ctx, "set", 1, state, move |this, args, state, ctx| {
            let node = this_node(this)?;
            let value = arg_string(args, 0, ctx)?;
            node.borrow_mut().set_attribute(attr, &value);
            mark_mutated(state);
            Ok(BoaValue::undefined())
        });
        define_accessor(proto, attr, Some(get), Some(set), ctx)?;
    }
    Ok(())
}

/// M236: InputState positions are char indices internally;
/// the JS surface is UTF-16 code units (HTML Standard).
/// Mid-surrogate UTF-16 offsets round DOWN to the astral
/// char's start (documented deviation — Chrome allows a
/// caret between surrogates).
pub(crate) fn char_to_utf16(value: &str, char_index: usize) -> usize {
    value.chars().take(char_index).map(|c| c.len_utf16()).sum()
}
pub(crate) fn utf16_to_char(value: &str, utf16_index: usize) -> usize {
    let mut units = 0;
    for (i, c) in value.chars().enumerate() {
        if units + c.len_utf16() > utf16_index {
            return i;
        }
        units += c.len_utf16();
    }
    value.chars().count()
}

/// Install the input value model on an `<input>` / `<textarea>` prototype (M54).
/// Moved verbatim out of the shared `element_proto` (M38 code): the accessors
/// still guard with `is_input_or_textarea` (harmless — the protos only ever
/// wrap those two tags — and keep `.call()`-with-a-div honest).
fn install_input_members(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    // `HTMLInputElement.select()` / `setSelectionRange()`
    // (M38): selection over the value model (char indices — the
    // plan's `InputState` counts chars; for BMP text that equals
    // JS's UTF-16 units). Non-input/textarea → TypeError
    // (Chrome throws InvalidStateError — the M24 error-naming
    // deviation, recorded in the eval). Unlike strict Chrome,
    // `select()` also works on `type=number`: the driver's
    // `selectText` calls `input.select()` for number inputs too,
    // so throwing there would break `fill` (eval §3).
    set_method(&proto, ctx, state, "select", 0, |this, _args, state, _ctx| {
        let node = this_node(this)?;
        if !is_input_or_textarea(&node) {
            return Err(type_error(
                "select() is only supported on input and textarea elements",
            ));
        }
        let mut s = ensure_input_state(&node, state);
        let len = s.value.chars().count();
        s.selection_start = 0;
        s.selection_end = len;
        s.anchor = 0;
        s.selection_direction = "forward".to_string();
        set_input_state(&node, state, s);
        crate::selection::queue_selectionchange(state);
        Ok(BoaValue::undefined())
    });
    set_method(
        &proto,
        ctx,
        state,
        "setSelectionRange",
        2,
        |this, args, state, _ctx| {
            let node = this_node(this)?;
            if !is_input_or_textarea(&node) {
                return Err(type_error(
                    "setSelectionRange() is only supported on input and textarea elements",
                ));
            }
            let mut s = ensure_input_state(&node, state);
            // M236: arguments are UTF-16 units.
            let conv = |v: f64| -> usize {
                if v.is_nan() || v < 0.0 {
                    0
                } else {
                    utf16_to_char(&s.value, v as usize)
                }
            };
            let start = conv(args.first().and_then(|v| v.as_number()).unwrap_or(0.0));
            let end = conv(args.get(1).and_then(|v| v.as_number()).unwrap_or(0.0));
            // Spec: start > end → both collapse to end.
            let (start, end) = if start > end { (end, end) } else { (start, end) };
            s.selection_start = start;
            s.selection_end = end;
            // Direction: "backward" anchors at end (focus at
            // start); anything else anchors at start.
            let direction = args
                .get(2)
                .and_then(|v| v.as_string())
                .map(|v| v.to_std_string_escaped())
                .unwrap_or_default();
            s.anchor = if direction == "backward" { end } else { start };
            s.selection_direction = match direction.as_str() {
                "backward" => "backward".to_string(),
                "forward" => "forward".to_string(),
                _ => "none".to_string(),
            };
            set_input_state(&node, state, s);
            crate::selection::queue_selectionchange(state);
            Ok(BoaValue::undefined())
        },
    );

    // Input value model (M38): `value` / `type` /
    // `defaultValue` / `selectionStart` / `selectionEnd` /
    // `select()` / `setSelectionRange()` on `<input>` /
    // `<textarea>` only. M54: these live on the
    // `HTMLInputElement` / `HTMLTextAreaElement` prototypes,
    // NOT on the shared element proto — so `div.value = x`
    // creates an own JS property (Chrome behaviour),
    // closing the M38 §3 deviation. The `value` setter
    // dispatches NO event (spec) and moves the caret to the
    // end; `type=number` sanitizes non-numeric input to `""`.
    let get = native_fn(ctx, "get value", 0, state, |this, _args, state, _ctx| {
        let node = this_node(this)?;
        if !is_input_or_textarea(&node) {
            return Ok(BoaValue::undefined());
        }
        // M195: a file input's value is the fake path of the
        // first selected file (spec), `""` when none.
        if input_type_of(&node) == "file" {
            let s = ensure_input_state(&node, state);
            return Ok(js_str(&match s.files.first() {
                Some(file) => format!("C:\\fakepath\\{}", file.name),
                None => String::new(),
            }));
        }
        Ok(js_str(&ensure_input_state(&node, state).value))
    });
    let set = native_fn(ctx, "set value", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        if !is_input_or_textarea(&node) {
            return Ok(BoaValue::undefined());
        }
        let mut value = arg_string(args, 0, ctx)?;
        // M195: a file input's value may only be set to `""`
        // (clearing the selection); anything else throws
        // InvalidStateError (spec).
        if input_type_of(&node) == "file" {
            if !value.is_empty() {
                return Err(throw_dom_exception(
                    ctx,
                    "InvalidStateError",
                    "Failed to set the 'value' property on 'HTMLInputElement': This input element accepts a filename, which may only be programmatically set to the empty string.",
                ));
            }
            let mut s = ensure_input_state(&node, state);
            s.files.clear();
            s.value = String::new();
            set_input_state(&node, state, s);
            return Ok(BoaValue::undefined());
        }
        if input_type_of(&node) == "number" {
            value = sanitize_number_value(&value);
        }
        let mut s = ensure_input_state(&node, state);
        s.value = value;
        let len = s.value.chars().count();
        s.selection_start = len;
        s.selection_end = len;
        s.anchor = len;
        set_input_state(&node, state, s);
        Ok(BoaValue::undefined())
    });
    define_accessor(&proto, "value", Some(get), Some(set), ctx)?;

    // `input.files` (M195): a `FileList` snapshot for
    // `type=file`, `null` for every other input type (spec),
    // `undefined` on textarea (the member does not exist
    // there). The setter accepts a `FileList` (copied — the
    // DataTransfer-assignment shape) and throws TypeError on
    // anything else; no events fire on a programmatic set
    // (spec).
    let get = native_fn(ctx, "get files", 0, state, |this, _args, state, ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some("input") {
            return Ok(BoaValue::undefined());
        }
        if input_type_of(&node) != "file" {
            return Ok(BoaValue::null());
        }
        let files = ensure_input_state(&node, state).files;
        Ok(BoaValue::from(crate::blob_bindings::make_file_list_object(
            files, ctx, state,
        )?))
    });
    let set = native_fn(ctx, "set files", 1, state, |this, args, state, _ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some("input") {
            return Ok(BoaValue::undefined());
        }
        let Some(files) = args.first().and_then(crate::blob_bindings::file_list_of) else {
            return Err(type_error(
                "Failed to set the 'files' property on 'HTMLInputElement': The provided value is not of type 'FileList'.",
            ));
        };
        let mut s = ensure_input_state(&node, state);
        s.files = files;
        set_input_state(&node, state, s);
        Ok(BoaValue::undefined())
    });
    define_accessor(&proto, "files", Some(get), Some(set), ctx)?;

    // `input.multiple` (M195): boolean attribute reflection
    // (Playwright's setInputFiles reads it to enforce the
    // single-file rule). Textarea reads `undefined`.
    let get = native_fn(ctx, "get multiple", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some("input") {
            return Ok(BoaValue::undefined());
        }
        let multiple = node.borrow().get_attribute("multiple").is_some();
        Ok(js_bool(multiple))
    });
    let set = native_fn(ctx, "set multiple", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some("input") {
            return Ok(BoaValue::undefined());
        }
        let value = args.first().map(|v| v.to_boolean()).unwrap_or(false);
        if value {
            node.borrow_mut().set_attribute("multiple", "");
        } else {
            node.borrow_mut().remove_attribute("multiple");
        }
        mark_mutated(state);
        let _ = ctx;
        Ok(BoaValue::undefined())
    });
    define_accessor(&proto, "multiple", Some(get), Some(set), ctx)?;

    // `input.webkitdirectory` (M229): boolean attribute
    // reflection, same shape as `multiple` — Playwright's
    // setInputFiles reads it to allow directory paths.
    let get = native_fn(ctx, "get webkitdirectory", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some("input") {
            return Ok(BoaValue::undefined());
        }
        let v = node.borrow().get_attribute("webkitdirectory").is_some();
        Ok(js_bool(v))
    });
    let set = native_fn(ctx, "set webkitdirectory", 1, state, |this, args, state, _ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some("input") {
            return Ok(BoaValue::undefined());
        }
        let value = args.first().map(|v| v.to_boolean()).unwrap_or(false);
        if value {
            node.borrow_mut().set_attribute("webkitdirectory", "");
        } else {
            node.borrow_mut().remove_attribute("webkitdirectory");
        }
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });
    define_accessor(&proto, "webkitdirectory", Some(get), Some(set), ctx)?;

    // `input.checked` (M66): silent (Chrome fires no events
    // for a programmatic set). Only checkbox/radio carry
    // checkedness — other types read `false` and ignore writes
    // (see `form::is_checked` / `set_checked`).
    let get = native_fn(ctx, "get checked", 0, state, |this, _args, state, _ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some("input") {
            return Ok(BoaValue::undefined());
        }
        Ok(js_bool(crate::form::is_checked(&node, state)))
    });
    let set = native_fn(ctx, "set checked", 1, state, |this, args, state, _ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some("input") {
            return Ok(BoaValue::undefined());
        }
        let value = args.first().map(|v| v.to_boolean()).unwrap_or(false);
        crate::form::set_checked(&node, state, value);
        Ok(BoaValue::undefined())
    });
    define_accessor(&proto, "checked", Some(get), Some(set), ctx)?;

    // M100: `input.type` is read/write (WHATWG: the `type`
    // IDL attribute reflects the content attribute, lowercased;
    // an unknown value falls back to the text state ON READ —
    // `input_type_of` does that fallback, the attribute itself
    // keeps the given value). Getter-only until M100: React's
    // input render does `e.type = l` in strict mode, so the
    // missing setter threw and the TodoMVC bundle never mounted
    // (diag-mount2.log) — the setter is the mount gate's second
    // missing piece after `location.hash`.
    let get = native_fn(ctx, "get type", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some("input") {
            return Ok(BoaValue::undefined());
        }
        Ok(js_str(&input_type_of(&node)))
    });
    let set = native_fn(ctx, "set type", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some("input") {
            return Ok(BoaValue::undefined());
        }
        let value = arg_string(args, 0, ctx)?;
        let new_type = value.to_ascii_lowercase();
        let old_value = node.borrow().get_attribute("type").map(|v| v.to_string());
        node.borrow_mut().set_attribute("type", &new_type);
        mark_mutated(state);
        if old_value.as_deref() != Some(new_type.as_str()) {
            record_dom_mutation(
                state,
                ctx,
                MutationEvent::Attributes {
                    target: node.clone(),
                    name: "type".to_string(),
                    old_value,
                },
            );
        }
        // Spec value handling on a type change: a file input
        // can never hold a value, and a number input sanitizes
        // what it holds. (Checkedness is left alone — the full
        // type-change checkedness rules are a follow-up.)
        let mut s = ensure_input_state(&node, state);
        if new_type == "file" {
            s.value = String::new();
        } else {
            // M195: leaving the file state drops the
            // selection (Chrome: type round-trip empties it).
            s.files.clear();
        }
        if new_type == "number" {
            s.value = sanitize_number_value(&s.value);
        }
        set_input_state(&node, state, s);
        Ok(BoaValue::undefined())
    });
    define_accessor(&proto, "type", Some(get), Some(set), ctx)?;

    // M100: `input.defaultValue` is read/write (WHATWG: it
    // reflects the `value` content attribute). Getter-only
    // until M100 — React's input render does
    // `e.defaultValue = t` in strict mode, the same throw as
    // `type` above. Setting it updates the attribute (inputs)
    // and the stored default; the LIVE value is left alone
    // (the spec only resets it via the dirty-value flag, which
    // Veyra does not track). Textarea: the stored default is
    // updated, but the text-content write is a follow-up.
    let get = native_fn(ctx, "get defaultValue", 0, state, |this, _args, state, _ctx| {
        let node = this_node(this)?;
        if !is_input_or_textarea(&node) {
            return Ok(BoaValue::undefined());
        }
        Ok(js_str(&ensure_input_state(&node, state).default_value))
    });
    let set = native_fn(ctx, "set defaultValue", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        if !is_input_or_textarea(&node) {
            return Ok(BoaValue::undefined());
        }
        let value = arg_string(args, 0, ctx)?;
        if node.borrow().tag_name_lower().as_deref() == Some("input") {
            let old_value = node.borrow().get_attribute("value").map(|v| v.to_string());
            node.borrow_mut().set_attribute("value", &value);
            mark_mutated(state);
            if old_value.as_deref() != Some(value.as_str()) {
                record_dom_mutation(
                    state,
                    ctx,
                    MutationEvent::Attributes {
                        target: node.clone(),
                        name: "value".to_string(),
                        old_value,
                    },
                );
            }
        }
        let mut s = ensure_input_state(&node, state);
        s.default_value = value;
        set_input_state(&node, state, s);
        Ok(BoaValue::undefined())
    });
    define_accessor(&proto, "defaultValue", Some(get), Some(set), ctx)?;

    let get = native_fn(ctx, "get selectionStart", 0, state, |this, _args, state, _ctx| {
        let node = this_node(this)?;
        if !is_input_or_textarea(&node) {
            return Ok(BoaValue::undefined());
        }
        let s = ensure_input_state(&node, state);
        Ok(BoaValue::from(char_to_utf16(&s.value, s.selection_start) as f64))
    });
    let set = native_fn(ctx, "set selectionStart", 1, state, |this, args, state, _ctx| {
        let node = this_node(this)?;
        if !is_input_or_textarea(&node) {
            return Ok(BoaValue::undefined());
        }
        let mut s = ensure_input_state(&node, state);
        let raw = args.first().and_then(|v| v.as_number()).unwrap_or(0.0);
        let v = if raw.is_nan() || raw < 0.0 { 0 } else { utf16_to_char(&s.value, raw as usize) };
        s.selection_start = v;
        // Spec: start > end → both collapse to the new start.
        if s.selection_start > s.selection_end {
            s.selection_end = s.selection_start;
        }
        s.anchor = s.selection_end;
        set_input_state(&node, state, s);
        crate::selection::queue_selectionchange(state);
        Ok(BoaValue::undefined())
    });
    define_accessor(&proto, "selectionStart", Some(get), Some(set), ctx)?;

    let get = native_fn(ctx, "get selectionEnd", 0, state, |this, _args, state, _ctx| {
        let node = this_node(this)?;
        if !is_input_or_textarea(&node) {
            return Ok(BoaValue::undefined());
        }
        let s = ensure_input_state(&node, state);
        Ok(BoaValue::from(char_to_utf16(&s.value, s.selection_end) as f64))
    });
    let set = native_fn(ctx, "set selectionEnd", 1, state, |this, args, state, _ctx| {
        let node = this_node(this)?;
        if !is_input_or_textarea(&node) {
            return Ok(BoaValue::undefined());
        }
        let mut s = ensure_input_state(&node, state);
        let raw = args.first().and_then(|v| v.as_number()).unwrap_or(0.0);
        let v = if raw.is_nan() || raw < 0.0 { 0 } else { utf16_to_char(&s.value, raw as usize) };
        s.selection_end = v;
        // Spec: end < start → both collapse to the new end.
        if s.selection_end < s.selection_start {
            s.selection_start = s.selection_end;
        }
        s.anchor = s.selection_end;
        set_input_state(&node, state, s);
        crate::selection::queue_selectionchange(state);
        Ok(BoaValue::undefined())
    });
    define_accessor(&proto, "selectionEnd", Some(get), Some(set), ctx)?;

    // M236 `selectionDirection` (HTML Standard).
    let get = native_fn(ctx, "get selectionDirection", 0, state, |this, _args, state, _ctx| {
        let node = this_node(this)?;
        if !is_input_or_textarea(&node) {
            return Ok(BoaValue::undefined());
        }
        Ok(js_str(&ensure_input_state(&node, state).selection_direction))
    });
    let set = native_fn(ctx, "set selectionDirection", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        if !is_input_or_textarea(&node) {
            return Ok(BoaValue::undefined());
        }
        let value = arg_string(args, 0, ctx)?;
        let mut s = ensure_input_state(&node, state);
        match value.as_str() {
            "backward" => {
                s.selection_direction = value;
                s.anchor = s.selection_end;
            }
            "forward" => {
                s.selection_direction = value;
                s.anchor = s.selection_start;
            }
            "none" => {
                s.selection_direction = value;
            }
            _ => {}
        }
        set_input_state(&node, state, s);
        Ok(BoaValue::undefined())
    });
    define_accessor(&proto, "selectionDirection", Some(get), Some(set), ctx)?;

    // M162: `input.name` / `input.placeholder` — `[Reflect]`
    // (WHATWG `input.html` §4.10.5): getter = the attribute
    // or `""`; setter = set/remove the attribute (empty
    // removes — the reflect rule) + the mutation record.
    // `placeholder` is IDL only — painting the hint is a
    // separate (paint) concern, not here.
    for (prop, attr_name) in [("name", "name"), ("placeholder", "placeholder")] {
        let get = native_fn(ctx, &format!("get {prop}"), 0, state, move |this, _args, _state, _ctx| {
            let node = this_node(this)?;
            if node.borrow().tag_name_lower().as_deref() != Some("input") {
                return Ok(BoaValue::undefined());
            }
            let value = node
                .borrow()
                .get_attribute(attr_name)
                .map(|v| v.to_string())
                .unwrap_or_default();
            Ok(js_str(&value))
        });
        let set = native_fn(
            ctx,
            &format!("set {prop}"),
            1,
            state,
            move |this, args, state, ctx| {
                let node = this_node(this)?;
                if node.borrow().tag_name_lower().as_deref() != Some("input") {
                    return Ok(BoaValue::undefined());
                }
                let value = arg_string(args, 0, ctx)?;
                set_reflected_attribute(&node, attr_name, &value, state, ctx);
                Ok(BoaValue::undefined())
            },
        );
        define_accessor(&proto, prop, Some(get), Some(set), ctx)?;
    }

    // M162: `input.form` — readonly, the form owner (the
    // unified `form::owner_form`, `form="id"` included), or
    // `null` when formless.
    let get = native_fn(ctx, "get form", 0, state, |this, _args, state, ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some("input") {
            return Ok(BoaValue::undefined());
        }
        match crate::form::owner_form(&node) {
            Some(form) => Ok(BoaValue::from(wrap_node(&form, ctx, state))),
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(&proto, "form", Some(get), None, ctx)?;

    Ok(())
}

/// Install the `HTMLFormElement` members on the `form`
/// prototype (M66): `submit()` / `requestSubmit()` /
/// `reset()` + the `action` / `method` / `enctype`
/// reflections. `form.elements` and the `FormData`
/// constructor are Tier 2.
fn install_form_members(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    // `form.submit()`: NO `submit` event (spec) — the
    // submission queues directly. A form with no document
    // URL to resolve against throws a `TypeError` (honest
    // error, never a guessed URL).
    set_method(&proto, ctx, state, "submit", 0, |this, _args, state, ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some("form") {
            return Err(type_error("submit() is only supported on form elements"));
        }
        crate::form::submit_form(ctx, state, &node)?;
        Ok(BoaValue::undefined())
    });
    // `form.requestSubmit(submitter?)`: fires the cancelable
    // `submit` event (carrying `submitter`); prevented →
    // nothing queues. A submitter that is not a submit button
    // owned by this form is a `TypeError`.
    set_method(
        &proto,
        ctx,
        state,
        "requestSubmit",
        1,
        |this, args, state, ctx| {
            let node = this_node(this)?;
            if node.borrow().tag_name_lower().as_deref() != Some("form") {
                return Err(type_error(
                    "requestSubmit() is only supported on form elements",
                ));
            }
            let submitter = crate::form::submitter_arg(args.first())?;
            crate::form::request_submit(ctx, state, &node, submitter)?;
            Ok(BoaValue::undefined())
        },
    );
    // `form.reset()`: restores every control from its
    // defaults (no `reset` event — spec; the event fires
    // only for a reset-button click, in the default action).
    set_method(&proto, ctx, state, "reset", 0, |this, _args, state, _ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some("form") {
            return Err(type_error("reset() is only supported on form elements"));
        }
        crate::form::reset_form(state, &node);
        Ok(BoaValue::undefined())
    });

    // `form.action`: the RESOLVED URL (spec — not the raw
    // attribute). Unresolvable (no document URL) reads `""`.
    let get = native_fn(ctx, "get action", 0, state, |this, _args, state, _ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some("form") {
            return Ok(BoaValue::undefined());
        }
        Ok(js_str(
            &crate::form::form_action_url(&node, state).unwrap_or_default(),
        ))
    });
    let set = native_fn(ctx, "set action", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some("form") {
            return Ok(BoaValue::undefined());
        }
        let value = arg_string(args, 0, ctx)?;
        node.borrow_mut().set_attribute("action", &value);
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "action", Some(get), Some(set), ctx)?;

    // `form.method`: lowercased, invalid → `"get"` (spec).
    let get = native_fn(ctx, "get method", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some("form") {
            return Ok(BoaValue::undefined());
        }
        Ok(js_str(&crate::form::form_method(&node)))
    });
    let set = native_fn(ctx, "set method", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some("form") {
            return Ok(BoaValue::undefined());
        }
        let value = arg_string(args, 0, ctx)?;
        node.borrow_mut().set_attribute("method", &value);
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "method", Some(get), Some(set), ctx)?;

    // `form.enctype`: the normalised value (spec). The
    // SUBMISSION still always uses urlencoded in Tier 1 — see
    // `form.rs`.
    let get = native_fn(ctx, "get enctype", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some("form") {
            return Ok(BoaValue::undefined());
        }
        Ok(js_str(&crate::form::form_enctype(&node)))
    });
    let set = native_fn(ctx, "set enctype", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some("form") {
            return Ok(BoaValue::undefined());
        }
        let value = arg_string(args, 0, ctx)?;
        node.borrow_mut().set_attribute("enctype", &value);
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "enctype", Some(get), Some(set), ctx)?;

    // M162: `form.name` — `[Reflect]` (WHATWG `forms.html`
    // §4.10.3): getter = the attribute or `""`; setter =
    // set/remove (empty removes — the reflect rule) + the
    // mutation record. The uniqueness rule is an authoring
    // constraint, not a throw.
    let get = native_fn(ctx, "get name", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some("form") {
            return Ok(BoaValue::undefined());
        }
        let value = node
            .borrow()
            .get_attribute("name")
            .map(|v| v.to_string())
            .unwrap_or_default();
        Ok(js_str(&value))
    });
    let set = native_fn(ctx, "set name", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some("form") {
            return Ok(BoaValue::undefined());
        }
        let value = arg_string(args, 0, ctx)?;
        set_reflected_attribute(&node, "name", &value, state, ctx);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "name", Some(get), Some(set), ctx)?;

    // M162: `form.elements` — `[SameObject]` live
    // `HTMLFormControlsCollection` (WHATWG §4.10.3): listed
    // elements owned by the form, minus image inputs. The
    // cached-collection identity (`form.elements ===
    // form.elements`) is the M158 `[SameObject]` rule.
    let get = native_fn(ctx, "get elements", 0, state, |this, _args, state, ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some("form") {
            return Ok(BoaValue::undefined());
        }
        cached_collection(
            state,
            &node,
            CollectionFilter::FormElements,
            CollectionKind::HtmlFormControlsCollection,
            true,
            "elements",
            ctx,
        )
    });
    define_accessor(proto, "elements", Some(get), None, ctx)?;

    // M162: `form.length` — `elements.length` (WHATWG
    // §4.10.3). Read live off the same filter, not off a
    // cached count.
    let get = native_fn(ctx, "get length", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some("form") {
            return Ok(BoaValue::undefined());
        }
        Ok(BoaValue::from(
            crate::form::listed_elements(&node).len() as f64,
        ))
    });
    define_accessor(proto, "length", Some(get), None, ctx)?;

    // M237: form checkValidity/reportValidity/noValidate.
    crate::validation::install_form_validation_members(proto, ctx, state)?;

    Ok(())
}

// ---------------------------------------------------------------------------
// M154: table-structure IDL + label IDL (DOM follow-ups from M153 §5.2).
// Read-only Tier 1. M158: `rows` / `cells` / `tBodies` / `.labels`
// are live `NodeList` / `HTMLCollection` objects now (DOM §4.2.10),
// built by `collection_bindings` — the M154 snapshot comment below
// is superseded. `.labels` lives on the seven labelable
// constructors, NOT on `HTMLElement` — `div.labels` stays `undefined`.
// ---------------------------------------------------------------------------

/// M154: element children of `node`, in tree order.
fn element_children(node: &NodeRef) -> Vec<NodeRef> {
    node.borrow()
        .children
        .iter()
        .filter(|c| c.borrow().is_element())
        .cloned()
        .collect()
}

/// M154: elements with `tag` among the descendants of `root`
/// (inclusive — the root itself matches when its tag matches),
/// in tree order. Uses `tag_name_lower`, so a
/// `createElement("TR")` still matches (unlike
/// `get_elements_by_tag_name`, which compares the stored tag
/// verbatim).
fn descendant_elements_with_tag(root: &NodeRef, tag: &str) -> Vec<NodeRef> {
    descendants_inclusive(root)
        .into_iter()
        .filter(|n| n.borrow().tag_name_lower().as_deref() == Some(tag))
        .collect()
}

/// M154: first child element of `node` with the given tag, else `None`.
fn first_child_element(node: &NodeRef, tag: &str) -> Option<NodeRef> {
    element_children(node)
        .into_iter()
        .find(|c| c.borrow().tag_name_lower().as_deref() == Some(tag))
}

/// M154: child elements of `node` with the given tag, in tree order.
pub(crate) fn child_elements_with_tag(node: &NodeRef, tag: &str) -> Vec<NodeRef> {
    element_children(node)
        .into_iter()
        .filter(|c| c.borrow().tag_name_lower().as_deref() == Some(tag))
        .collect()
}

/// M154: nearest ancestor of `node` whose tag is in `tags`
/// (`node` itself excluded), else `None`.
fn closest_ancestor_with_tags(node: &NodeRef, tags: &[&str]) -> Option<NodeRef> {
    let mut cur = parent_node(node);
    while let Some(c) = cur {
        if tags.contains(&c.borrow().tag_name_lower().as_deref().unwrap_or("")) {
            return Some(c);
        }
        cur = parent_node(&c);
    }
    None
}

/// M154: the root of the tree `node` belongs to (the document, or
/// the topmost ancestor of a detached subtree).
fn tree_root(node: &NodeRef) -> NodeRef {
    let mut cur = node.clone();
    while let Some(p) = parent_node(&cur) {
        cur = p;
    }
    cur
}

/// M154 fix-up: `table.rows` (WHATWG HTML, corrected rule) — a
/// `tr` counts only when its NEAREST table ancestor is the table
/// itself: a `tr` that is a child of the table, or a child of a
/// thead/tbody/tfoot child of the table. A `tr` inside a NESTED
/// table is excluded (its nearest table ancestor is the inner
/// table). Tree order is preserved (thead/tbody/tfoot interleaved,
/// NOT grouped by section). This also matters for the distiller
/// oracle: an inflated `rows.length` misfires the
/// `table.rows.length <= 1` check on single-row tables containing
/// nested tables.
pub(crate) fn table_rows(table: &NodeRef) -> Vec<NodeRef> {
    descendant_elements_with_tag(table, "tr")
        .into_iter()
        .filter(|tr| {
            closest_ancestor_with_tags(tr, &["table"])
                .map(|t| Rc::ptr_eq(&t, table))
                .unwrap_or(false)
        })
        .collect()
}

/// M154: `section.rows` — the `tr` element children of a section.
pub(crate) fn section_rows(section: &NodeRef) -> Vec<NodeRef> {
    child_elements_with_tag(section, "tr")
}

/// M154: `row.cells` — the `th` + `td` element children of a row.
pub(crate) fn row_cells(row: &NodeRef) -> Vec<NodeRef> {
    element_children(row)
        .into_iter()
        .filter(|c| {
            matches!(
                c.borrow().tag_name_lower().as_deref(),
                Some("th") | Some("td")
            )
        })
        .collect()
}

/// M154: `row.rowIndex` — the row's index in its table's `rows`
/// (−1 when the row has no table ancestor or is not in it).
fn row_index(row: &NodeRef) -> i64 {
    let Some(table) = closest_ancestor_with_tags(row, &["table"]) else {
        return -1;
    };
    table_rows(&table)
        .iter()
        .position(|r| Rc::ptr_eq(r, row))
        .map(|i| i as i64)
        .unwrap_or(-1)
}

/// M154: `row.sectionRowIndex` — the row's index in its section's
/// `rows` (−1 when the row has no thead/tbody/tfoot ancestor, or
/// is not among that section's `tr` children — e.g. a `tr` directly
/// under `table`).
fn section_row_index(row: &NodeRef) -> i64 {
    let Some(section) = closest_ancestor_with_tags(row, &["thead", "tbody", "tfoot"]) else {
        return -1;
    };
    section_rows(&section)
        .iter()
        .position(|r| Rc::ptr_eq(r, row))
        .map(|i| i as i64)
        .unwrap_or(-1)
}

/// M157: `cell.cellIndex` — the cell's index in its row's `cells`
/// (−1 when the cell has no `tr` parent, or is not among its cells).
fn cell_index(cell: &NodeRef) -> i64 {
    let Some(parent) = parent_node(cell) else {
        return -1;
    };
    if parent.borrow().tag_name_lower().as_deref() != Some("tr") {
        return -1;
    }
    row_cells(&parent)
        .iter()
        .position(|c| Rc::ptr_eq(c, cell))
        .map(|i| i as i64)
        .unwrap_or(-1)
}

// ---------------------------------------------------------------------------
// Table mutation methods (M157)
// ---------------------------------------------------------------------------

/// M157: a table mutation failure, before it becomes a Boa error —
/// the binding closure maps `IndexSize` to `throw_named(ctx,
/// "IndexSizeError", ...)` and `Dom` to `dom_err` (§1.4/§1.7).
#[derive(Debug)]
enum TableOpError {
    IndexSize,
    Dom(DomError),
}

impl From<DomError> for TableOpError {
    fn from(e: DomError) -> Self {
        TableOpError::Dom(e)
    }
}

/// M157: the single live-tree change a table mutation method made,
/// so the binding closure can emit exactly one `ChildList` record
/// (§3). `None` = no live-tree change (existing element returned,
/// absent element deleted, `deleteRow(-1)` / `deleteCell(-1)` on
/// an empty table/row). For a removal the siblings were captured
/// BEFORE the removal; for an insertion they are read AFTER it
/// (see `record_table_change`).
#[derive(Debug)]
enum TableChange {
    Inserted { parent: NodeRef, added: NodeRef },
    Removed {
        parent: NodeRef,
        removed: NodeRef,
        prev: Option<NodeRef>,
        next: Option<NodeRef>,
    },
    None,
}

/// M157: WebIDL `long` from an already-coerced number — truncate
/// toward zero (1.5 → 1); `NaN` → 0, infinities saturate (the
/// Rust `as i64` rule). The binding closure coerces with
/// `to_number` first (§1.5).
fn to_long(value: f64) -> i64 {
    value.trunc() as i64
}

/// M157: the `long` index argument of a table mutation method —
/// missing / `undefined` → `default` (`insertRow` / `insertCell`:
/// -1); otherwise ToNumber + truncate.
fn arg_index(args: &[BoaValue], i: usize, ctx: &mut Context, default: i64) -> Result<i64, BoaError> {
    match args.get(i) {
        None => Ok(default),
        Some(v) if v.is_undefined() => Ok(default),
        Some(v) => Ok(to_long(v.to_number(ctx)?)),
    }
}

/// M157: the REQUIRED `long` index argument of `deleteRow` /
/// `deleteCell` — a missing argument is a TypeError (WebIDL
/// required argument); a present value coerces like `arg_index`.
fn arg_required_index(args: &[BoaValue], i: usize, ctx: &mut Context) -> Result<i64, BoaError> {
    match args.get(i) {
        None => Err(type_error("missing required index argument")),
        Some(v) => Ok(to_long(v.to_number(ctx)?)),
    }
}

/// M157: map a table-operation failure to the Boa error the
/// method throws (§1.4/§1.7).
fn table_op_err(ctx: &mut Context, e: TableOpError) -> BoaError {
    match e {
        TableOpError::IndexSize => {
            throw_named(ctx, "IndexSizeError", "index is out of range")
        }
        TableOpError::Dom(d) => dom_err(d),
    }
}

/// M157: emit the single `ChildList` record for one table
/// mutation and mark the document dirty — the `appendChild` /
/// `removeChild` shape (§1.6).
fn record_table_change(
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
    change: TableChange,
) {
    match change {
        TableChange::None => {}
        TableChange::Inserted { parent, added } => {
            mark_mutated(state);
            record_dom_mutation(
                state,
                ctx,
                MutationEvent::ChildList {
                    target: parent,
                    added: vec![added.clone()],
                    removed: Vec::new(),
                    previous_sibling: previous_sibling(&added),
                    next_sibling: next_sibling(&added),
                },
            );
        }
        TableChange::Removed {
            parent,
            removed,
            prev,
            next,
        } => {
            mark_mutated(state);
            record_dom_mutation(
                state,
                ctx,
                MutationEvent::ChildList {
                    target: parent,
                    added: Vec::new(),
                    removed: vec![removed],
                    previous_sibling: prev,
                    next_sibling: next,
                },
            );
        }
    }
}

/// M157: remove one row/cell from its parent, capturing its
/// siblings first (the `removeChild` shape).
fn remove_table_child(node: &NodeRef) -> Result<TableChange, TableOpError> {
    let parent = parent_node(node).unwrap();
    let prev = previous_sibling(node);
    let next = next_sibling(node);
    let removed = remove_child(&parent, node)?;
    Ok(TableChange::Removed {
        parent,
        removed,
        prev,
        next,
    })
}

/// M157: `HTMLTableElement.insertRow` (WHATWG §3) — returns the
/// new `tr` plus the single live-tree change to record. Step 3
/// (empty table, no `tbody`) appends the `tr` to a DETACHED
/// `tbody` first — unobservable — and the record is the `tbody`
/// append to the table. `rows` is `table_rows()` (§1.3): thead
/// rows first, then table/tbody rows, then tfoot rows, in tree
/// order — so steps 5/6 key off that ordering, not source order.
fn table_insert_row(
    table: &NodeRef,
    index: i64,
) -> Result<(NodeRef, TableChange), TableOpError> {
    let rows = table_rows(table);
    let len = rows.len() as i64;
    if index < -1 || index > len {
        return Err(TableOpError::IndexSize);
    }
    let tr = Node::element("tr");
    if rows.is_empty() {
        let bodies = child_elements_with_tag(table, "tbody");
        if bodies.is_empty() {
            let tbody = Node::element("tbody");
            append_child(&tbody, tr.clone())?;
            append_child(table, tbody.clone())?;
            return Ok((
                tr,
                TableChange::Inserted {
                    parent: table.clone(),
                    added: tbody,
                },
            ));
        }
        let last_body = bodies.into_iter().last().unwrap();
        append_child(&last_body, tr.clone())?;
        return Ok((
            tr.clone(),
            TableChange::Inserted {
                parent: last_body,
                added: tr,
            },
        ));
    }
    if index == -1 || index == len {
        let last = rows.into_iter().last().unwrap();
        let parent = parent_node(&last).unwrap();
        append_child(&parent, tr.clone())?;
        return Ok((
            tr.clone(),
            TableChange::Inserted {
                parent,
                added: tr,
            },
        ));
    }
    let target = rows[index as usize].clone();
    let parent = parent_node(&target).unwrap();
    insert_before(&parent, tr.clone(), Some(&target))?;
    Ok((
        tr.clone(),
        TableChange::Inserted {
            parent,
            added: tr,
        },
    ))
}

/// M157: `HTMLTableElement.deleteRow` (WHATWG §3).
fn table_delete_row(table: &NodeRef, index: i64) -> Result<TableChange, TableOpError> {
    let rows = table_rows(table);
    let len = rows.len() as i64;
    if index < -1 || index >= len {
        return Err(TableOpError::IndexSize);
    }
    if index == -1 {
        let Some(last) = rows.into_iter().last() else {
            return Ok(TableChange::None);
        };
        return remove_table_child(&last);
    }
    remove_table_child(&rows[index as usize])
}

/// M157: `HTMLTableSectionElement.insertRow` (WHATWG §3) — rows
/// are the section's own rows; the new `tr` always lands inside
/// the section.
fn section_insert_row(
    section: &NodeRef,
    index: i64,
) -> Result<(NodeRef, TableChange), TableOpError> {
    let rows = section_rows(section);
    let len = rows.len() as i64;
    if index < -1 || index > len {
        return Err(TableOpError::IndexSize);
    }
    let tr = Node::element("tr");
    if index == -1 || index == len {
        append_child(section, tr.clone())?;
        return Ok((
            tr.clone(),
            TableChange::Inserted {
                parent: section.clone(),
                added: tr,
            },
        ));
    }
    let target = rows[index as usize].clone();
    insert_before(section, tr.clone(), Some(&target))?;
    Ok((
        tr.clone(),
        TableChange::Inserted {
            parent: section.clone(),
            added: tr,
        },
    ))
}

/// M157: `HTMLTableSectionElement.deleteRow` (WHATWG §3).
fn section_delete_row(section: &NodeRef, index: i64) -> Result<TableChange, TableOpError> {
    let rows = section_rows(section);
    let len = rows.len() as i64;
    if index < -1 || index >= len {
        return Err(TableOpError::IndexSize);
    }
    if index == -1 {
        let Some(last) = rows.into_iter().last() else {
            return Ok(TableChange::None);
        };
        return remove_table_child(&last);
    }
    remove_table_child(&rows[index as usize])
}

/// M157: `HTMLTableRowElement.insertCell` (WHATWG §3) — ALWAYS
/// creates a `td`, never a `th`.
fn row_insert_cell(
    row: &NodeRef,
    index: i64,
) -> Result<(NodeRef, TableChange), TableOpError> {
    let cells = row_cells(row);
    let len = cells.len() as i64;
    if index < -1 || index > len {
        return Err(TableOpError::IndexSize);
    }
    let td = Node::element("td");
    if index == -1 || index == len {
        append_child(row, td.clone())?;
        return Ok((
            td.clone(),
            TableChange::Inserted {
                parent: row.clone(),
                added: td,
            },
        ));
    }
    let target = cells[index as usize].clone();
    insert_before(row, td.clone(), Some(&target))?;
    Ok((
        td.clone(),
        TableChange::Inserted {
            parent: row.clone(),
            added: td,
        },
    ))
}

/// M157: `HTMLTableRowElement.deleteCell` (WHATWG §3).
fn row_delete_cell(row: &NodeRef, index: i64) -> Result<TableChange, TableOpError> {
    let cells = row_cells(row);
    let len = cells.len() as i64;
    if index < -1 || index >= len {
        return Err(TableOpError::IndexSize);
    }
    if index == -1 {
        let Some(last) = cells.into_iter().last() else {
            return Ok(TableChange::None);
        };
        return remove_table_child(&last);
    }
    remove_table_child(&cells[index as usize])
}

/// M157: the anchor for `createCaption` — the table's first node
/// (the caption becomes the first child).
fn caption_anchor(table: &NodeRef) -> Option<NodeRef> {
    table.borrow().children.first().cloned()
}

/// M157: the anchor for `createTHead` — the first element child
/// that is neither `caption` nor `colgroup` (WHATWG §3).
fn thead_anchor(table: &NodeRef) -> Option<NodeRef> {
    element_children(table).into_iter().find(|c| {
        !matches!(
            c.borrow().tag_name_lower().as_deref(),
            Some("caption") | Some("colgroup")
        )
    })
}

/// M157: the anchor for `createTFoot` — the end (no anchor).
fn end_anchor(_table: &NodeRef) -> Option<NodeRef> {
    None
}

/// M157: `createCaption` / `createTHead` / `createTFoot` (WHATWG
/// §3) — return the FIRST existing child of `tag` (identity), else
/// create one, insert it before `anchor` (or at the end), and
/// return it with the change to record.
fn table_first_or_create(
    table: &NodeRef,
    tag: &str,
    anchor: impl FnOnce(&NodeRef) -> Option<NodeRef>,
) -> Result<(NodeRef, TableChange), TableOpError> {
    if let Some(existing) = first_child_element(table, tag) {
        return Ok((existing, TableChange::None));
    }
    let el = Node::element(tag);
    let reference = anchor(table);
    insert_before(table, el.clone(), reference.as_ref())?;
    Ok((
        el.clone(),
        TableChange::Inserted {
            parent: table.clone(),
            added: el,
        },
    ))
}

/// M157: `createTBody` (WHATWG §3) — ALWAYS creates a new
/// `tbody`, inserted immediately after the LAST `tbody` child, if
/// any, else at the end (so with a `tfoot` after the bodies the
/// new `tbody` lands BEFORE the `tfoot` — §7).
fn table_create_tbody(table: &NodeRef) -> Result<(NodeRef, TableChange), TableOpError> {
    let tbody = Node::element("tbody");
    let anchor = child_elements_with_tag(table, "tbody")
        .into_iter()
        .last()
        .and_then(|last| next_sibling(&last));
    insert_before(table, tbody.clone(), anchor.as_ref())?;
    Ok((
        tbody.clone(),
        TableChange::Inserted {
            parent: table.clone(),
            added: tbody,
        },
    ))
}

/// M157: `deleteCaption` / `deleteTHead` / `deleteTFoot` (WHATWG
/// §3) — remove the first child of `tag`, if any; a no-op when
/// absent.
fn table_delete_first(table: &NodeRef, tag: &str) -> Result<TableChange, TableOpError> {
    let Some(el) = first_child_element(table, tag) else {
        return Ok(TableChange::None);
    };
    remove_table_child(&el)
}

/// M154: whether `node` is a labelable element (WHATWG: button,
/// input (not hidden), meter, output, progress, select, textarea).
fn is_labelable(node: &NodeRef) -> bool {
    match node.borrow().tag_name_lower().as_deref() {
        Some("button") | Some("meter") | Some("output") | Some("progress") | Some("select")
        | Some("textarea") => true,
        Some("input") => input_type_of(node) != "hidden",
        _ => false,
    }
}

/// M154: the labelled control of a `<label>` (plan §2): the first
/// labelable descendant in tree order; else the first labelable
/// element in the label's tree whose `id` equals `htmlFor`; else
/// `None`. Descendants win over the `for` target (spec order).
fn label_control(label: &NodeRef) -> Option<NodeRef> {
    for n in descendants_inclusive(label) {
        if is_labelable(&n) {
            return Some(n);
        }
    }
    let for_id = label.borrow().get_attribute("for")?.to_string();
    if for_id.is_empty() {
        return None;
    }
    let root = tree_root(label);
    descendants_inclusive(&root)
        .into_iter()
        .find(|n| n.borrow().get_attribute("id") == Some(for_id.as_str()) && is_labelable(n))
}

/// M154: `.labels` of a labelable element — every `<label>` in the
/// element's tree whose labelled control IS this element, in tree
/// order (explicit `for` + implicit wrapping labels).
pub(crate) fn labels_of(element: &NodeRef) -> Vec<NodeRef> {
    let root = tree_root(element);
    descendant_elements_with_tag(&root, "label")
        .into_iter()
        .filter(|l| {
            label_control(l)
                .as_ref()
                .map_or(false, |c| Rc::ptr_eq(c, element))
        })
        .collect()
}

/// M154: install the `HTMLTableElement` members — `rows` /
/// `caption` / `tHead` / `tFoot` / `tBodies` (read-only Tier 1).
fn install_table_members(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let get = native_fn(ctx, "get rows", 0, state, |this, _args, state, ctx| {
        let node = this_node(this)?;
        // M158: live `HTMLCollection` ([SameObject]).
        cached_collection(
            state,
            &node,
            CollectionFilter::TableRows,
            CollectionKind::HtmlCollection,
            true,
            "rows",
            ctx,
        )
    });
    define_accessor(proto, "rows", Some(get), None, ctx)?;

    for (name, tag) in [("caption", "caption"), ("tHead", "thead"), ("tFoot", "tfoot")] {
        let get = native_fn(
            ctx,
            &format!("get {name}"),
            0,
            state,
            move |this, _args, state, ctx| {
                let node = this_node(this)?;
                match first_child_element(&node, tag) {
                    Some(el) => Ok(BoaValue::from(wrap_node(&el, ctx, state))),
                    None => Ok(BoaValue::null()),
                }
            },
        );
        define_accessor(proto, name, Some(get), None, ctx)?;
    }

    let get = native_fn(ctx, "get tBodies", 0, state, |this, _args, state, ctx| {
        let node = this_node(this)?;
        // M158: live `HTMLCollection` ([SameObject]).
        cached_collection(
            state,
            &node,
            CollectionFilter::TableBodies,
            CollectionKind::HtmlCollection,
            true,
            "tBodies",
            ctx,
        )
    });
    define_accessor(proto, "tBodies", Some(get), None, ctx)?;

    // M157: table mutation methods (WHATWG §3) — one file, no
    // engine changes. `insertRow` takes an optional `long`
    // (length 0); `deleteRow` takes a required `long` (length 1).
    set_method(&proto, ctx, state, "createCaption", 0, |this, _args, state, ctx| {
        let node = this_node(this)?;
        let (el, change) = table_first_or_create(&node, "caption", caption_anchor)
            .map_err(|e| table_op_err(ctx, e))?;
        record_table_change(state, ctx, change);
        Ok(BoaValue::from(wrap_node(&el, ctx, state)))
    });
    set_method(&proto, ctx, state, "deleteCaption", 0, |this, _args, state, ctx| {
        let node = this_node(this)?;
        let change = table_delete_first(&node, "caption").map_err(|e| table_op_err(ctx, e))?;
        record_table_change(state, ctx, change);
        Ok(BoaValue::undefined())
    });
    set_method(&proto, ctx, state, "createTHead", 0, |this, _args, state, ctx| {
        let node = this_node(this)?;
        let (el, change) = table_first_or_create(&node, "thead", thead_anchor)
            .map_err(|e| table_op_err(ctx, e))?;
        record_table_change(state, ctx, change);
        Ok(BoaValue::from(wrap_node(&el, ctx, state)))
    });
    set_method(&proto, ctx, state, "deleteTHead", 0, |this, _args, state, ctx| {
        let node = this_node(this)?;
        let change = table_delete_first(&node, "thead").map_err(|e| table_op_err(ctx, e))?;
        record_table_change(state, ctx, change);
        Ok(BoaValue::undefined())
    });
    set_method(&proto, ctx, state, "createTFoot", 0, |this, _args, state, ctx| {
        let node = this_node(this)?;
        let (el, change) = table_first_or_create(&node, "tfoot", end_anchor)
            .map_err(|e| table_op_err(ctx, e))?;
        record_table_change(state, ctx, change);
        Ok(BoaValue::from(wrap_node(&el, ctx, state)))
    });
    set_method(&proto, ctx, state, "deleteTFoot", 0, |this, _args, state, ctx| {
        let node = this_node(this)?;
        let change = table_delete_first(&node, "tfoot").map_err(|e| table_op_err(ctx, e))?;
        record_table_change(state, ctx, change);
        Ok(BoaValue::undefined())
    });
    set_method(&proto, ctx, state, "createTBody", 0, |this, _args, state, ctx| {
        let node = this_node(this)?;
        let (el, change) =
            table_create_tbody(&node).map_err(|e| table_op_err(ctx, e))?;
        record_table_change(state, ctx, change);
        Ok(BoaValue::from(wrap_node(&el, ctx, state)))
    });
    set_method(&proto, ctx, state, "insertRow", 0, |this, args, state, ctx| {
        let node = this_node(this)?;
        let index = arg_index(args, 0, ctx, -1)?;
        let (tr, change) =
            table_insert_row(&node, index).map_err(|e| table_op_err(ctx, e))?;
        record_table_change(state, ctx, change);
        Ok(BoaValue::from(wrap_node(&tr, ctx, state)))
    });
    set_method(&proto, ctx, state, "deleteRow", 1, |this, args, state, ctx| {
        let node = this_node(this)?;
        let index = arg_required_index(args, 0, ctx)?;
        let change = table_delete_row(&node, index).map_err(|e| table_op_err(ctx, e))?;
        record_table_change(state, ctx, change);
        Ok(BoaValue::undefined())
    });

    Ok(())
}

/// M154: install `HTMLTableSectionElement.rows` — the `tr` children.
fn install_table_section_members(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let get = native_fn(ctx, "get rows", 0, state, |this, _args, state, ctx| {
        let node = this_node(this)?;
        // M158: live `HTMLCollection` ([SameObject]).
        cached_collection(
            state,
            &node,
            CollectionFilter::SectionRows,
            CollectionKind::HtmlCollection,
            true,
            "rows",
            ctx,
        )
    });
    define_accessor(proto, "rows", Some(get), None, ctx)?;

    // M157: section mutation methods (WHATWG §3) — bounds are the
    // section's own rows, not the table's.
    set_method(&proto, ctx, state, "insertRow", 0, |this, args, state, ctx| {
        let node = this_node(this)?;
        let index = arg_index(args, 0, ctx, -1)?;
        let (tr, change) =
            section_insert_row(&node, index).map_err(|e| table_op_err(ctx, e))?;
        record_table_change(state, ctx, change);
        Ok(BoaValue::from(wrap_node(&tr, ctx, state)))
    });
    set_method(&proto, ctx, state, "deleteRow", 1, |this, args, state, ctx| {
        let node = this_node(this)?;
        let index = arg_required_index(args, 0, ctx)?;
        let change = section_delete_row(&node, index).map_err(|e| table_op_err(ctx, e))?;
        record_table_change(state, ctx, change);
        Ok(BoaValue::undefined())
    });

    Ok(())
}

/// M154: install the `HTMLTableRowElement` members — `cells` /
/// `rowIndex` / `sectionRowIndex`.
fn install_table_row_members(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let get = native_fn(ctx, "get cells", 0, state, |this, _args, state, ctx| {
        let node = this_node(this)?;
        // M158: live `HTMLCollection` ([SameObject]).
        cached_collection(
            state,
            &node,
            CollectionFilter::RowCells,
            CollectionKind::HtmlCollection,
            true,
            "cells",
            ctx,
        )
    });
    define_accessor(proto, "cells", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get rowIndex", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        Ok(BoaValue::from(row_index(&node) as f64))
    });
    define_accessor(proto, "rowIndex", Some(get), None, ctx)?;

    let get = native_fn(
        ctx,
        "get sectionRowIndex",
        0,
        state,
        |this, _args, _state, _ctx| {
            let node = this_node(this)?;
            Ok(BoaValue::from(section_row_index(&node) as f64))
        },
    );
    define_accessor(proto, "sectionRowIndex", Some(get), None, ctx)?;

    // M157: row mutation methods (WHATWG §3) — `insertCell`
    // ALWAYS creates a `td`, never a `th`.
    set_method(&proto, ctx, state, "insertCell", 0, |this, args, state, ctx| {
        let node = this_node(this)?;
        let index = arg_index(args, 0, ctx, -1)?;
        let (td, change) =
            row_insert_cell(&node, index).map_err(|e| table_op_err(ctx, e))?;
        record_table_change(state, ctx, change);
        Ok(BoaValue::from(wrap_node(&td, ctx, state)))
    });
    set_method(&proto, ctx, state, "deleteCell", 1, |this, args, state, ctx| {
        let node = this_node(this)?;
        let index = arg_required_index(args, 0, ctx)?;
        let change = row_delete_cell(&node, index).map_err(|e| table_op_err(ctx, e))?;
        record_table_change(state, ctx, change);
        Ok(BoaValue::undefined())
    });

    Ok(())
}

/// M154: install `HTMLTableCellElement.cellIndex`.
fn install_table_cell_members(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let get = native_fn(ctx, "get cellIndex", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        Ok(BoaValue::from(cell_index(&node) as f64))
    });
    define_accessor(proto, "cellIndex", Some(get), None, ctx)?;

    Ok(())
}

/// M154: install the `HTMLLabelElement` members — `htmlFor`
/// (reflects the `for` content attribute, get/set) and `.control`
/// (getter-only).
fn install_label_members(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let get = native_fn(ctx, "get htmlFor", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        let value = node
            .borrow()
            .get_attribute("for")
            .unwrap_or("")
            .to_string();
        Ok(js_str(&value))
    });
    let set = native_fn(ctx, "set htmlFor", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        let value = arg_string(args, 0, ctx)?;
        let old_value = node.borrow().get_attribute("for").map(|v| v.to_string());
        node.borrow_mut().set_attribute("for", &value);
        mark_mutated(state);
        if old_value.as_deref() != Some(value.as_str()) {
            record_dom_mutation(
                state,
                ctx,
                MutationEvent::Attributes {
                    target: node.clone(),
                    name: "for".to_string(),
                    old_value,
                },
            );
        }
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "htmlFor", Some(get), Some(set), ctx)?;

    let get = native_fn(ctx, "get control", 0, state, |this, _args, state, ctx| {
        let node = this_node(this)?;
        match label_control(&node) {
            Some(el) => Ok(BoaValue::from(wrap_node(&el, ctx, state))),
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(proto, "control", Some(get), None, ctx)?;

    Ok(())
}

/// M154: the shared `.labels` getter, installed on the seven
/// labelable constructors' prototypes. A non-labelable `this`
/// (incl. `input[type=hidden]`) reads `undefined` — plan §3.1
/// shape (b): the prototype is per-constructor, so no accessor
/// can exist for hidden inputs only.
// ---------------------------------------------------------------------------
// Meter / progress / output value IDL (M159)
// ---------------------------------------------------------------------------

/// Parse a string per the HTML "rules for parsing
/// floating-point number values" (WHATWG Infra): skip ASCII
/// whitespace, an optional sign, an optional `Infinity`
/// (case-insensitive), else digits with an optional fraction
/// and exponent. `None` on any error (empty, `NaN`, bare
/// `inf`, trailing junk, no digits). Rust's `f64` parser is
/// the workhorse — it already rejects trailing junk and hex
/// — but it accepts `inf` / `NaN`, which the HTML rule does
/// not, so those are filtered explicitly (the
/// `sanitize_number_value` precedent).
fn parse_html_float(value: &str) -> Option<f64> {
    let trimmed =
        value.trim_matches(|c: char| matches!(c, '\t' | '\n' | '\x0C' | '\r' | ' '));
    if trimmed.is_empty() {
        return None;
    }
    match trimmed.to_ascii_lowercase().as_str() {
        "infinity" | "+infinity" => return Some(f64::INFINITY),
        "-infinity" => return Some(f64::NEG_INFINITY),
        "nan" | "+nan" | "-nan" | "inf" | "+inf" | "-inf" => return None,
        _ => {}
    }
    match trimmed.parse::<f64>() {
        Ok(v) if v.is_nan() => None,
        Ok(v) => Some(v),
        Err(_) => None,
    }
}

/// Format an f64 the way ECMAScript `Number::toString` does
/// — the "best representation of the number as a
/// floating-point number" the `ReflectSetter` setters store
/// in the content attribute. Rust's `{}` already gives the
/// shortest round-trip digits; it only differs from JS in
/// the exponent range (|v| >= 1e21 or 0 < |v| < 1e-6 uses
/// exponential notation) and the exponent spelling (`e+21`,
/// never `e21`).
fn format_js_number(v: f64) -> String {
    if v.is_nan() {
        return "NaN".to_string();
    }
    if v.is_infinite() {
        return if v > 0.0 {
            "Infinity".to_string()
        } else {
            "-Infinity".to_string()
        };
    }
    if v == 0.0 {
        return "0".to_string(); // also -0.0: JS (-0).toString() === "0"
    }
    let a = v.abs();
    if a >= 1e21 || a < 1e-6 {
        // Rust's {:e} gives the same shortest digits, e.g.
        // "1.5e-7" / "1e21"; JS spells the exponent with an
        // explicit sign and no leading zeros.
        let exp = format!("{v:e}");
        let (mantissa, exponent) = exp.split_once('e').unwrap_or((exp.as_str(), "0"));
        let e: i32 = exponent.parse().unwrap_or(0);
        format!("{mantissa}e{e:+}")
    } else {
        format!("{v}")
    }
}

/// A content attribute parsed as a floating-point number,
/// or `None` when absent / unparseable.
fn attr_float(node: &NodeRef, name: &str) -> Option<f64> {
    node.borrow().get_attribute(name).and_then(parse_html_float)
}

/// The six gauge points of a `<meter>` (live HTML Standard
/// §4.10.14, "User agent requirements" — evaluated in this
/// order because later points refer to earlier ones). The
/// IDL getters return exactly these points ("The `value`
/// getter steps are to return this's actual value", etc.).
#[derive(Debug, Clone, Copy, PartialEq)]
struct MeterValues {
    minimum: f64,
    maximum: f64,
    actual: f64,
    low: f64,
    high: f64,
    optimum: f64,
}

fn meter_values(node: &NodeRef) -> MeterValues {
    // The minimum value: the `min` attribute, else zero.
    let minimum = attr_float(node, "min").unwrap_or(0.0);
    // The maximum value: the `max` attribute (else 1.0);
    // when the candidate is below the minimum, the maximum
    // IS the minimum.
    let candidate_max = attr_float(node, "max").unwrap_or(1.0);
    let maximum = if candidate_max >= minimum {
        candidate_max
    } else {
        minimum
    };
    // The actual value: the `value` attribute (else zero),
    // clamped into [minimum, maximum].
    let candidate_actual = attr_float(node, "value").unwrap_or(0.0);
    let actual = if candidate_actual < minimum {
        minimum
    } else if candidate_actual > maximum {
        maximum
    } else {
        candidate_actual
    };
    // The low boundary: the `low` attribute (else the
    // minimum), clamped into [minimum, maximum].
    let candidate_low = attr_float(node, "low").unwrap_or(minimum);
    let low = if candidate_low < minimum {
        minimum
    } else if candidate_low > maximum {
        maximum
    } else {
        candidate_low
    };
    // The high boundary: the `high` attribute (else the
    // maximum); below the low boundary it IS the low
    // boundary, above the maximum it IS the maximum.
    let candidate_high = attr_float(node, "high").unwrap_or(maximum);
    let high = if candidate_high < low {
        low
    } else if candidate_high > maximum {
        maximum
    } else {
        candidate_high
    };
    // The optimum point: the `optimum` attribute (else the
    // midpoint of the range), clamped into [minimum,
    // maximum].
    let candidate_optimum = attr_float(node, "optimum").unwrap_or((minimum + maximum) / 2.0);
    let optimum = if candidate_optimum < minimum {
        minimum
    } else if candidate_optimum > maximum {
        maximum
    } else {
        candidate_optimum
    };
    MeterValues {
        minimum,
        maximum,
        actual,
        low,
        high,
        optimum,
    }
}

/// A `<progress>` bar's computed state (live HTML Standard
/// §4.10.13). Indeterminate = no `value` attribute at all;
/// the maximum value is the parsed `max` when it is > 0,
/// else 1.0; the (current) value is the parsed `value` when
/// it is > 0, else 0, capped at the maximum.
#[derive(Debug, Clone, Copy, PartialEq)]
struct ProgressValues {
    determinate: bool,
    current: f64,
    maximum: f64,
}

fn progress_values(node: &NodeRef) -> ProgressValues {
    let maximum = match attr_float(node, "max") {
        Some(v) if v > 0.0 => v,
        _ => 1.0,
    };
    let determinate = node.borrow().get_attribute("value").is_some();
    let current = if !determinate {
        0.0
    } else {
        let v = match attr_float(node, "value") {
            Some(v) if v > 0.0 => v,
            _ => 0.0,
        };
        if v > maximum {
            maximum
        } else {
            v
        }
    };
    ProgressValues {
        determinate,
        current,
        maximum,
    }
}

/// Argument 0 as a WebIDL `double`: a missing argument is a
/// `TypeError` (required argument — the M158 `item()`
/// precedent); a present value converts with `ToNumber`
/// (`NaN` stays `NaN`, a Symbol/BigInt throws).
fn arg_double(args: &[BoaValue], ctx: &mut Context) -> Result<f64, BoaError> {
    let Some(value) = args.first() else {
        return Err(type_error("double argument is required"));
    };
    value.to_number(ctx)
}

/// Write a reflected `double` content attribute (the
/// `ReflectSetter` setter): the given value as the best
/// representation of the number as a floating-point number.
/// Records ONE `Attributes` mutation when the value changes
/// (the input `defaultValue` precedent); a no-op write
/// records nothing.
fn set_double_attr(
    node: &NodeRef,
    name: &str,
    value: f64,
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) {
    let text = format_js_number(value);
    let old_value = node.borrow().get_attribute(name).map(|v| v.to_string());
    if old_value.as_deref() == Some(text.as_str()) {
        return;
    }
    node.borrow_mut().set_attribute(name, &text);
    mark_mutated(state);
    record_dom_mutation(
        state,
        ctx,
        MutationEvent::Attributes {
            target: node.clone(),
            name: name.to_string(),
            old_value,
        },
    );
}

/// Install one reflected `double` IDL attribute on `proto`:
/// the getter computes via `get` (which re-reads the live
/// attributes on every access), the setter writes the
/// content attribute to the best-representation string. A
/// wrong-tag receiver reads `undefined` and its setter is a
/// silent no-op (the `select` precedent); a non-node
/// receiver throws (the `this_node` pattern everywhere).
fn install_double_attr(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    tag: &'static str,
    name: &'static str,
    get: fn(&NodeRef) -> f64,
) -> Result<(), JsError> {
    let getter_name = format!("get {name}");
    let get_fn = native_fn(ctx, &getter_name, 0, state, move |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some(tag) {
            return Ok(BoaValue::undefined());
        }
        Ok(BoaValue::from(get(&node)))
    });
    let setter_name = format!("set {name}");
    let set_fn = native_fn(ctx, &setter_name, 1, state, move |this, args, state, ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some(tag) {
            return Ok(BoaValue::undefined());
        }
        let value = arg_double(args, ctx)?;
        set_double_attr(&node, name, value, state, ctx);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, name, Some(get_fn), Some(set_fn), ctx)?;
    Ok(())
}

/// Install the `HTMLMeterElement` members (M159): the six
/// `double` IDL attributes of HTML Standard §4.10.14 — the
/// getters return the computed gauge points, the setters
/// are plain `ReflectSetter` reflection.
fn install_meter_members(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let members: [(&str, fn(&NodeRef) -> f64); 6] = [
        ("value", |n| meter_values(n).actual),
        ("min", |n| meter_values(n).minimum),
        ("max", |n| meter_values(n).maximum),
        ("low", |n| meter_values(n).low),
        ("high", |n| meter_values(n).high),
        ("optimum", |n| meter_values(n).optimum),
    ];
    for (name, get) in members {
        install_double_attr(proto, ctx, state, "meter", name, get)?;
    }
    Ok(())
}

/// Install the `HTMLProgressElement` members (M159): `value`
/// / `max` as reflected doubles, `position` readonly.
fn install_progress_members(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    // `value`: 0 when indeterminate, else the current value;
    // setting it writes the attribute, which also flips an
    // indeterminate bar to determinate (§4.10.13: "Setting
    // the `value` IDL attribute to itself when the
    // corresponding content attribute is absent would change
    // the progress bar from an indeterminate progress bar to
    // a determinate progress bar with no progress").
    install_double_attr(proto, ctx, state, "progress", "value", |n| {
        let p = progress_values(n);
        if p.determinate {
            p.current
        } else {
            0.0
        }
    })?;
    // `max`: the computed maximum value (parsed `max` when
    // > 0, else 1.0 — the `[ReflectPositive,
    // ReflectDefault=1.0]` semantics).
    install_double_attr(proto, ctx, state, "progress", "max", |n| {
        progress_values(n).maximum
    })?;
    // `position`: readonly — -1 when indeterminate, else
    // current / maximum.
    let get = native_fn(ctx, "get position", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some("progress") {
            return Ok(BoaValue::undefined());
        }
        let p = progress_values(&node);
        let v = if p.determinate {
            p.current / p.maximum
        } else {
            -1.0
        };
        Ok(BoaValue::from(v))
    });
    define_accessor(proto, "position", Some(get), None, ctx)?;
    Ok(())
}

/// Lazily create the output state for an `<output>` (the
/// M147 `ensure_media_state` precedent: keyed by node
/// pointer in `SharedDocState.output_state`).
fn ensure_output_state(
    node: &NodeRef,
    state: &Rc<RefCell<HostState>>,
) -> crate::runtime::OutputState {
    let key = Rc::as_ptr(node) as usize;
    if let Some(s) = state.borrow().shared.borrow().output_state.get(&key) {
        return s.clone();
    }
    let s = crate::runtime::OutputState::default();
    state
        .borrow_mut()
        .shared
        .borrow_mut()
        .output_state
        .insert(key, s.clone());
    s
}

/// Write back a (possibly edited) output state.
fn set_output_state(
    node: &NodeRef,
    state: &Rc<RefCell<HostState>>,
    s: crate::runtime::OutputState,
) {
    let key = Rc::as_ptr(node) as usize;
    state
        .borrow_mut()
        .shared
        .borrow_mut()
        .output_state
        .insert(key, s);
}

/// The `defaultValue` of an `<output>`: the frozen default
/// in value mode, else the descendant text content (live
/// HTML Standard §4.10.12 — the element's "default value"
/// is its default value override when non-null, else its
/// descendant text content).
fn output_default_value(node: &NodeRef, state: &Rc<RefCell<HostState>>) -> String {
    let s = ensure_output_state(node, state);
    if s.value_mode {
        s.default_value
    } else {
        text_content(node)
    }
}

/// Install the `HTMLOutputElement` members (M159): `value`
/// / `defaultValue` / `type` (HTML Standard §4.10.12).
fn install_output_members(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    // `value`: acts like `textContent`, except that setting
    // it first flips the element into value mode, freezing
    // the default value at the text it had (the old spec's
    // value-mode flag; the live spec's "default value
    // override"). The flag flips even on a no-op set
    // (Chromium sets it before the equality early-return).
    let get = native_fn(ctx, "get value", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some("output") {
            return Ok(BoaValue::undefined());
        }
        Ok(js_str(&text_content(&node)))
    });
    let set = native_fn(ctx, "set value", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some("output") {
            return Ok(BoaValue::undefined());
        }
        let value = arg_string(args, 0, ctx)?;
        let mut s = ensure_output_state(&node, state);
        if !s.value_mode {
            s.default_value = text_content(&node);
            s.value_mode = true;
            set_output_state(&node, state, s);
        }
        set_text_content(&node, &value, state, ctx);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "value", Some(get), Some(set), ctx)?;

    // `defaultValue`: the frozen default in value mode, else
    // the text content. Setting it stores the default in
    // value mode; in default mode it also replaces the text
    // (Chromium `setDefaultValue`).
    let get = native_fn(ctx, "get defaultValue", 0, state, |this, _args, state, _ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some("output") {
            return Ok(BoaValue::undefined());
        }
        Ok(js_str(&output_default_value(&node, state)))
    });
    let set = native_fn(ctx, "set defaultValue", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some("output") {
            return Ok(BoaValue::undefined());
        }
        let value = arg_string(args, 0, ctx)?;
        let mut s = ensure_output_state(&node, state);
        if s.value_mode {
            s.default_value = value;
            set_output_state(&node, state, s);
        } else {
            set_text_content(&node, &value, state, ctx);
        }
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "defaultValue", Some(get), Some(set), ctx)?;

    // `type`: readonly, always "output".
    let get = native_fn(ctx, "get type", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some("output") {
            return Ok(BoaValue::undefined());
        }
        Ok(js_str("output"))
    });
    define_accessor(proto, "type", Some(get), None, ctx)?;

    // M162: `output.form` — readonly, the form owner (the
    // unified `form::owner_form`, `form="id"` included), or
    // `null` when formless (M159_PLAN §"Out of scope" put
    // both `output.form` / `output.name` in item 6).
    let get = native_fn(ctx, "get form", 0, state, |this, _args, state, ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some("output") {
            return Ok(BoaValue::undefined());
        }
        match crate::form::owner_form(&node) {
            Some(form) => Ok(BoaValue::from(wrap_node(&form, ctx, state))),
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(proto, "form", Some(get), None, ctx)?;

    // M162: `output.name` — `[Reflect]`, same rule as
    // `input.name` / `form.name`.
    let get = native_fn(ctx, "get name", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some("output") {
            return Ok(BoaValue::undefined());
        }
        let value = node
            .borrow()
            .get_attribute("name")
            .map(|v| v.to_string())
            .unwrap_or_default();
        Ok(js_str(&value))
    });
    let set = native_fn(ctx, "set name", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some("output") {
            return Ok(BoaValue::undefined());
        }
        let value = arg_string(args, 0, ctx)?;
        set_reflected_attribute(&node, "name", &value, state, ctx);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "name", Some(get), Some(set), ctx)?;
    Ok(())
}

fn install_labels_accessor(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let get = native_fn(ctx, "get labels", 0, state, |this, _args, state, ctx| {
        let node = this_node(this)?;
        if !is_labelable(&node) {
            return Ok(BoaValue::undefined());
        }
        // M158: live `NodeList` ([SameObject]).
        cached_collection(
            state,
            &node,
            CollectionFilter::Labels,
            CollectionKind::NodeList,
            true,
            "labels",
            ctx,
        )
    });
    define_accessor(proto, "labels", Some(get), None, ctx)?;

    Ok(())
}

/// Install the `HTMLSelectElement` members on the `select`
/// prototype (M66): `value` / `options` / `multiple`. The
/// setters are silent (Chrome fires no events for a
/// programmatic `.selected = true` or `.value = x` — the
/// driver dispatches the events itself).
fn install_select_members(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let get = native_fn(ctx, "get value", 0, state, |this, _args, state, _ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some("select") {
            return Ok(BoaValue::undefined());
        }
        Ok(js_str(&crate::form::select_value(&node, state)))
    });
    let set = native_fn(ctx, "set value", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some("select") {
            return Ok(BoaValue::undefined());
        }
        let value = arg_string(args, 0, ctx)?;
        crate::form::set_select_value(&node, state, &value);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "value", Some(get), Some(set), ctx)?;

    // `select.options`: a live `HTMLCollection` Tier 1 (M158)
    // — indexable, `length`, iterable (Chrome's
    // `HTMLOptionsCollection` IS iterable, and Playwright's
    // injected `selectOptions` needs exactly that). The
    // elements are the same wrappers, so `option.selected =
    // true` through the collection mutates the real state.
    // The `length` setter / `add` / `remove` / `selectedIndex`
    // extras stay Tier 2.
    let get = native_fn(ctx, "get options", 0, state, |this, _args, state, ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some("select") {
            return Ok(BoaValue::undefined());
        }
        cached_collection(
            state,
            &node,
            CollectionFilter::Options,
            CollectionKind::HtmlCollection,
            true,
            "options",
            ctx,
        )
    });
    define_accessor(proto, "options", Some(get), None, ctx)?;

    // `select.multiple`: attribute reflection, read-only (per
    // the M66 plan).
    let get = native_fn(ctx, "get multiple", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some("select") {
            return Ok(BoaValue::undefined());
        }
        let multiple = node.borrow().get_attribute("multiple").is_some();
        Ok(js_bool(multiple))
    });
    define_accessor(proto, "multiple", Some(get), None, ctx)?;

    Ok(())
}

/// Install the `HTMLOptionElement` members on the `option`
/// prototype (M66): `value` / `label` / `selected`. The
/// `selected` setter is silent (same rule as `select.value`).
fn install_option_members(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let get = native_fn(ctx, "get value", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some("option") {
            return Ok(BoaValue::undefined());
        }
        Ok(js_str(&crate::form::option_value(&node)))
    });
    let set = native_fn(ctx, "set value", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some("option") {
            return Ok(BoaValue::undefined());
        }
        let value = arg_string(args, 0, ctx)?;
        node.borrow_mut().set_attribute("value", &value);
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "value", Some(get), Some(set), ctx)?;

    let get = native_fn(ctx, "get label", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some("option") {
            return Ok(BoaValue::undefined());
        }
        Ok(js_str(&crate::form::option_label(&node)))
    });
    let set = native_fn(ctx, "set label", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some("option") {
            return Ok(BoaValue::undefined());
        }
        let value = arg_string(args, 0, ctx)?;
        node.borrow_mut().set_attribute("label", &value);
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "label", Some(get), Some(set), ctx)?;

    let get = native_fn(ctx, "get selected", 0, state, |this, _args, state, _ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some("option") {
            return Ok(BoaValue::undefined());
        }
        let Some(select) = crate::form::owner_select(&node) else {
            // Detached option: own selectedness (M234),
            // defaulting to the `selected` attribute.
            let key = Rc::as_ptr(&node) as usize;
            let selected = state
                .borrow()
                .shared
                .borrow()
                .option_selectedness
                .get(&key)
                .copied()
                .unwrap_or_else(|| node.borrow().get_attribute("selected").is_some());
            return Ok(js_bool(selected));
        };
        let options = crate::form::options_of(&select);
        let index = options.iter().position(|o| Rc::ptr_eq(o, &node));
        let selected = match index {
            Some(i) => crate::form::ensure_select_state(&select, state).contains(&i),
            None => false,
        };
        Ok(js_bool(selected))
    });
    let set = native_fn(ctx, "set selected", 1, state, |this, args, state, _ctx| {
        let node = this_node(this)?;
        if node.borrow().tag_name_lower().as_deref() != Some("option") {
            return Ok(BoaValue::undefined());
        }
        let value = args.first().map(|v| v.to_boolean()).unwrap_or(false);
        if crate::form::owner_select(&node).is_none() {
            let key = Rc::as_ptr(&node) as usize;
            state
                .borrow_mut()
                .shared
                .borrow_mut()
                .option_selectedness
                .insert(key, value);
            return Ok(BoaValue::undefined());
        }
        if let Some(select) = crate::form::owner_select(&node) {
            let options = crate::form::options_of(&select);
            if let Some(index) = options.iter().position(|o| Rc::ptr_eq(o, &node)) {
                let mut selected = crate::form::ensure_select_state(&select, state);
                if value {
                    if select.borrow().get_attribute("multiple").is_none() {
                        // Single-select: selecting one deselects
                        // the rest.
                        selected = vec![index];
                    } else if !selected.contains(&index) {
                        selected.push(index);
                        selected.sort_unstable();
                    }
                } else {
                    selected.retain(|&i| i != index);
                }
                crate::form::set_select_state(&select, state, selected);
            }
        }
        Ok(BoaValue::undefined())
    });
    define_accessor(proto, "selected", Some(get), Some(set), ctx)?;

    Ok(())
}

/// A plain `{x, y, width, height, top, right, bottom, left}`
/// rect object (Chrome's `DOMRect.toJSON()` key order — the
/// M35 shape was `top, left, right, bottom`; reordered in M58
/// so `toJSON()` stringifies exactly like Chrome's). M58: the
/// rect call sites return real `DOMRect` instances now
/// (`new_dom_rect`); this helper's only remaining caller is
/// `DOMRect.toJSON()` (`domrect.rs`) — kept, not a dead helper.
pub(crate) fn rect_object(
    ctx: &mut Context,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
) -> JsObject {
    let mut rect = ObjectInitializer::new(ctx);
    rect.property(js_string!("x"), BoaValue::from(x as f64), Attribute::ENUMERABLE);
    rect.property(js_string!("y"), BoaValue::from(y as f64), Attribute::ENUMERABLE);
    rect.property(
        js_string!("width"),
        BoaValue::from(width as f64),
        Attribute::ENUMERABLE,
    );
    rect.property(
        js_string!("height"),
        BoaValue::from(height as f64),
        Attribute::ENUMERABLE,
    );
    rect.property(js_string!("top"), BoaValue::from(y as f64), Attribute::ENUMERABLE);
    rect.property(
        js_string!("right"),
        BoaValue::from((x + width) as f64),
        Attribute::ENUMERABLE,
    );
    rect.property(
        js_string!("bottom"),
        BoaValue::from((y + height) as f64),
        Attribute::ENUMERABLE,
    );
    rect.property(js_string!("left"), BoaValue::from(x as f64), Attribute::ENUMERABLE);
    rect.build()
}

fn build_element_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    node_proto: &JsObject,
) -> Result<JsObject, JsError> {
    let proto = JsObject::from_proto_and_data(Some(node_proto.clone()), ());
    install_parent_node_methods(&proto, ctx, state);
    // M258: Element.animate / getAnimations (WAAPI).
    crate::waapi_bindings::install_element_waapi(&proto, ctx, state);
    // M233: toggleAttribute/getAttributeNames/insertAdjacent*.
    crate::element_methods::install_element_methods(&proto, ctx, state);
    crate::document_batch::install_element_batch(&proto, ctx, state)?;

    set_method(&proto, ctx, state, "getAttribute", 1, |this, args, _state, ctx| {
        let node = this_node(this)?;
        let name = arg_string(args, 0, ctx)?;
        let value = node
            .borrow()
            .get_attribute(&name)
            .map(|v| v.to_string());
        match value {
            Some(value) => Ok(js_str(&value)),
            None => Ok(BoaValue::null()),
        }
    });
    set_method(&proto, ctx, state, "setAttribute", 2, |this, args, state, ctx| {
        let node = this_node(this)?;
        let name = arg_string(args, 0, ctx)?;
        let value = arg_string(args, 1, ctx)?;
        let old_value = node.borrow().get_attribute(&name).map(|v| v.to_string());
        // M260: an unchanged value raises nothing — no
        // generation bump, no mutation record (spec), no
        // forced reflow on the next geometry read.
        if old_value.as_deref() == Some(value.as_str()) {
            return Ok(BoaValue::undefined());
        }
        node.borrow_mut().set_attribute(&name, &value);
        // M202: a setAttribute('style') write is attribute
        // provenance for CSP style-src-attr (not CSSOM).
        if name.eq_ignore_ascii_case("style") {
            node.borrow_mut().style_from_cssom = false;
        }
        mark_mutated(state);
        // M85: a canvas `width`/`height` attribute change is a
        // bitmap resize — mark the canvas map dirty so the next
        // snapshot re-reads the live attributes (and blanks the
        // bitmap). The IDL setters do the same (see
        // `canvas_bindings::install_size_accessor`).
        if node.borrow().is_canvas_element()
            && matches!(name.to_ascii_lowercase().as_str(), "width" | "height")
        {
            state.borrow_mut().shared.borrow_mut().canvas_bitmaps_dirty = true;
        }
        // No record when the value did not change (spec).
        if old_value.as_deref() != Some(value.as_str()) {
            record_dom_mutation(
                state,
                ctx,
                MutationEvent::Attributes {
                    target: node.clone(),
                    name: name.to_ascii_lowercase(),
                    old_value,
                },
            );
        }
        Ok(BoaValue::undefined())
    });
    set_method(
        &proto,
        ctx,
        state,
        "removeAttribute",
        1,
        |this, args, state, ctx| {
            let node = this_node(this)?;
            let name = arg_string(args, 0, ctx)?;
            let old_value = node.borrow().get_attribute(&name).map(|v| v.to_string());
            if node.borrow_mut().remove_attribute(&name) {
                mark_mutated(state);
                // M85: removing a canvas `width`/`height`
                // attribute resets the size to the 300×150
                // default — same bitmap-dirty mark as
                // `setAttribute` above.
                if node.borrow().is_canvas_element()
                    && matches!(name.to_ascii_lowercase().as_str(), "width" | "height")
                {
                    state.borrow_mut().shared.borrow_mut().canvas_bitmaps_dirty = true;
                }
                record_dom_mutation(
                    state,
                    ctx,
                    MutationEvent::Attributes {
                        target: node.clone(),
                        name: name.to_ascii_lowercase(),
                        old_value,
                    },
                );
            }
            Ok(BoaValue::undefined())
        },
    );
    set_method(&proto, ctx, state, "hasAttribute", 1, |this, args, _state, ctx| {
        let node = this_node(this)?;
        let name = arg_string(args, 0, ctx)?;
        let has = node.borrow().get_attribute(&name).is_some();
        Ok(js_bool(has))
    });
    set_method(
        &proto,
        ctx,
        state,
        "getElementsByTagName",
        1,
        |this, args, state, ctx| {
            let node = this_node(this)?;
            let tag = arg_string(args, 0, ctx)?;
            // M158: live `HTMLCollection` (fresh per call —
            // identity MAY, not MUST). The root-exclusion lives
            // in the filter now.
            fresh_collection(
                state,
                &node,
                CollectionFilter::ByTagName(tag),
                CollectionKind::HtmlCollection,
                true,
                ctx,
            )
        },
    );
    set_method(
        &proto,
        ctx,
        state,
        "getElementsByClassName",
        1,
        |this, args, state, ctx| {
            let node = this_node(this)?;
            let classes = arg_string(args, 0, ctx)?;
            let wanted: Vec<String> = classes
                .split_ascii_whitespace()
                .map(|c| c.to_string())
                .collect();
            // M158: live `HTMLCollection` (fresh per call).
            // Empty class list matches nothing (the helper
            // would match everything with zero wanted classes,
            // so the empty case gets a static empty list).
            if wanted.is_empty() {
                return fresh_collection(
                    state,
                    &node,
                    CollectionFilter::Static(Vec::new()),
                    CollectionKind::HtmlCollection,
                    true,
                    ctx,
                );
            }
            fresh_collection(
                state,
                &node,
                CollectionFilter::ByClassName(wanted),
                CollectionKind::HtmlCollection,
                true,
                ctx,
            )
        },
    );
    set_method(
        &proto,
        ctx,
        state,
        "querySelector",
        1,
        |this, args, state, ctx| {
            let node = this_node(this)?;
            let selector = arg_string(args, 0, ctx)?;
            crate::validation::refresh_overlay_tree(ctx, &node, state);
            let found = select_descendants(&node, &selector)?;
            match found.into_iter().next() {
                Some(first) => Ok(BoaValue::from(wrap_node(&first, ctx, state))),
                None => Ok(BoaValue::null()),
            }
        },
    );
    set_method(
        &proto,
        ctx,
        state,
        "querySelectorAll",
        1,
        |this, args, state, ctx| {
            let node = this_node(this)?;
            let selector = arg_string(args, 0, ctx)?;
            crate::validation::refresh_overlay_tree(ctx, &node, state);
            let found = select_descendants(&node, &selector)?;
            // M158: a STATIC `NodeList` — the snapshot a
            // querySelectorAll call takes is frozen by spec.
            static_node_list(state, found, ctx)
        },
    );

    // `Element.getBoundingClientRect()` (M35): the border box in
    // CSS px, viewport-relative, as a PLAIN OBJECT — not a
    // `DOMRect` (there is no `DOMRect` constructor in Veyra);
    // the driver only reads `.top` / `.left` / `.width` /
    // `.height`. The box comes from the engine's layout hook
    // (the current layout tree, not a snapshot). Without a hook
    // the runtime is bare and the method throws a `TypeError` —
    // it never returns fake zeros. A hook that returns `None`
    // means the node has no layout box (`display:none`,
    // detached, never laid out): all zeros, which is Chrome's
    // behaviour.
    set_method(
        &proto,
        ctx,
        state,
        "getBoundingClientRect",
        0,
        |this, _args, state, ctx| {
            let node = this_node(this)?;
            let hook = state.borrow().shared.borrow().layout_hook.clone();
            let Some(hook) = hook else {
                return Err(type_error(
                    "getBoundingClientRect requires a layout engine (no layout hook installed)",
                ));
            };
            let (x, y, width, height) = hook(&node).unwrap_or((0.0, 0.0, 0.0, 0.0));
            // M58: a real `DOMRect` instance (same numbers as
            // the old plain object).
            Ok(BoaValue::from(crate::domrect::new_dom_rect(
                ctx, state, x, y, width, height,
            )?))
        },
    );

    // `Element.getClientRects()` (M54): an ARRAY of `DOMRect`
    // instances (M58 — same shape as `getBoundingClientRect`'s
    // rect): `[border box]` for an element with a layout box,
    // `[]` when there is none (`display:none`, detached, never
    // laid out). No real fragment list is built — one rect, the
    // same hook rect `getBoundingClientRect` returns. Without a
    // hook the runtime is bare and the method throws a
    // `TypeError`, like `getBoundingClientRect`.
    set_method(&proto, ctx, state, "getClientRects", 0, |this, _args, state, ctx| {
        let node = this_node(this)?;
        let hook = state.borrow().shared.borrow().layout_hook.clone();
        let Some(hook) = hook else {
            return Err(type_error(
                "getClientRects requires a layout engine (no layout hook installed)",
            ));
        };
        match hook(&node) {
            Some((x, y, width, height)) => {
                let rect = crate::domrect::new_dom_rect(ctx, state, x, y, width, height)?;
                Ok(BoaValue::from(JsArray::from_iter(
                    [BoaValue::from(rect)],
                    ctx,
                )))
            }
            None => Ok(BoaValue::from(JsArray::from_iter(
                Vec::<BoaValue>::new(),
                ctx,
            ))),
        }
    });

    // `Element.clientWidth` / `clientHeight` (M67): the
    // border-box width / height in CSS px from the engine's
    // layout hook. Puppeteer's `#clickableBox` intersects the
    // element's rects with
    // `document.documentElement.clientWidth/clientHeight` —
    // `undefined` there NaNs the box and every `page.click`
    // dies with "Node is either not clickable". Deviation:
    // Chrome's clientWidth is the PADDING-box width (border
    // box minus border widths); Veyra returns the border-box
    // width — exact for borderless elements (including
    // `documentElement`, the case the driver needs) and off
    // by the border widths otherwise (Tier 2: subtract the
    // computed border widths). No box → 0 (Chrome behaviour);
    // no hook → `TypeError`, like `getBoundingClientRect`.
    for (name, pick) in [
        ("clientWidth", 2usize),
        ("clientHeight", 3usize),
    ] {
        let get = native_fn(ctx, &format!("get {name}"), 0, state, move |this, _args, state, _ctx| {
            let node = this_node(this)?;
            let hook = state.borrow().shared.borrow().layout_hook.clone();
            let Some(hook) = hook else {
                return Err(type_error(format!(
                    "{name} requires a layout engine (no layout hook installed)"
                )));
            };
            let rect = hook(&node).unwrap_or((0.0, 0.0, 0.0, 0.0));
            let value = match pick {
                2 => rect.2,
                _ => rect.3,
            };
            Ok(BoaValue::from(value as f64))
        });
        define_accessor(&proto, name, Some(get), None, ctx)?;
    }

    // `Element.attachShadow` + `Element.shadowRoot` (M180,
    // replacing the M54 always-null stub).
    crate::shadow_bindings::install_attach_shadow(&proto, ctx, state)?;

    // `Element.isContentEditable` (M58): `contenteditable`
    // `"true"` / `""` → `true`, `"false"` → `false`, absent /
    // `"inherit"` → the parent element's value (walk up; the
    // document → `false`). Only elements are walked (never
    // `parentNode` text nodes). No typing / `beforeinput` /
    // `input` events exist — the flag is what the driver reads
    // (`selectText` checks `isContentEditable` before using
    // `getSelection`).
    let get = native_fn(
        ctx,
        "get isContentEditable",
        0,
        state,
        |this, _args, _state, _ctx| {
            let node = this_node(this)?;
            let mut current = Some(node);
            while let Some(candidate) = current {
                if let Some(value) = candidate.borrow().get_attribute("contenteditable") {
                    let value = value.to_ascii_lowercase();
                    if value == "true" || value.is_empty() {
                        return Ok(js_bool(true));
                    }
                    if value == "false" {
                        return Ok(js_bool(false));
                    }
                    // `"inherit"` (and anything else) → keep walking.
                }
                current = parent_node(&candidate)
                    .filter(|p| matches!(p.borrow().kind, NodeKind::Element(_)));
            }
            Ok(js_bool(false))
        },
    );
    define_accessor(&proto, "isContentEditable", Some(get), None, ctx)?;

    // `Element.matches(selector)` (M36): whether THIS element
    // matches — one call to the same engine `querySelector`
    // uses. Playwright's `retarget` calls this first in the
    // stability path; an invalid selector is a SyntaxError.
    set_method(&proto, ctx, state, "matches", 1, |this, args, state, ctx| {
        let node = this_node(this)?;
        crate::validation::refresh_overlay(ctx, &node, state);
        // Parent correction (M36 §7): stringify like `querySelector`
        // (`arg_string`) and Chrome — a non-string argument is
        // ToString'd, not a TypeError.
        let selector = arg_string(args, 0, ctx)?;
        let matches = matches_element(&node, &selector)?;
        Ok(BoaValue::from(matches))
    });

    // `Element.closest(selector)` (M36): the element itself,
    // then each `parentElement` in turn — first match wins, or
    // `null`. Same SyntaxError as `matches` for an invalid
    // selector. Only elements are walked (never `parentNode`
    // text nodes).
    set_method(&proto, ctx, state, "closest", 1, |this, args, state, ctx| {
        let node = this_node(this)?;
        // Parent correction (M36 §7): same stringify as `matches`.
        let selector = arg_string(args, 0, ctx)?;
        crate::validation::refresh_overlay_tree(
            ctx,
            &crate::form::tree_root(&node),
            state,
        );
        let mut current = Some(node);
        while let Some(candidate) = current {
            if matches_element(&candidate, &selector)? {
                return Ok(BoaValue::from(wrap_node(&candidate, ctx, state)));
            }
            current = parent_node(&candidate)
                .filter(|p| matches!(p.borrow().kind, NodeKind::Element(_)));
        }
        Ok(BoaValue::null())
    });

    // `Element.checkVisibility(options?)` (M37): walk self +
    // ancestors through the style hook. Default (no options):
    // `false` when any of them is `display: none`. With
    // `checkVisibilityCSS: true`, `visibility: hidden` /
    // `collapse` also hides; with `checkOpacity: true`,
    // `opacity: 0` also hides. `content-visibility` is NOT
    // modeled by the engine, so it is never checked
    // (documented). Without a style hook the runtime is bare
    // and the method throws a `TypeError` — never a guessed
    // `true` (a guessed `true` would make Playwright's
    // `computeBox` call the element visible).
    set_method(
        &proto,
        ctx,
        state,
        "checkVisibility",
        0,
        |this, args, state, ctx| {
            let node = this_node(this)?;
            let hook = state.borrow().shared.borrow().style_hook.clone();
            let Some(hook) = hook else {
                return Err(type_error(
                    "checkVisibility requires a layout engine (no style hook installed)",
                ));
            };
            let (check_css, check_opacity) = parse_visibility_options(args.first(), ctx);
            let mut current = Some(node);
            while let Some(candidate) = current {
                let style = hook(&candidate);
                if computed_prop_string(style.as_deref(), "display") == "none" {
                    return Ok(js_bool(false));
                }
                if check_css {
                    let visibility = computed_prop_string(style.as_deref(), "visibility");
                    if visibility == "hidden" || visibility == "collapse" {
                        return Ok(js_bool(false));
                    }
                }
                if check_opacity {
                    let opacity_zero = match style
                        .as_deref()
                        .and_then(|s| s.get(PropertyId::Opacity))
                    {
                        Some(CssValue::Number(n)) => *n == 0.0,
                        Some(CssValue::Percentage(p)) => *p == 0.0,
                        _ => false,
                    };
                    if opacity_zero {
                        return Ok(js_bool(false));
                    }
                }
                current = parent_node(&candidate);
            }
            Ok(js_bool(true))
        },
    );

    // `HTMLElement.focus()` / `blur()` (M38): focus moves the
    // active element (see `focus_element` / `blur_focused` —
    // `change` on blur when the value moved, `focusout` /
    // `blur`, then `focus` / `focusin`). A non-focusable element
    // is a silent no-op, as in Chrome; focusing the already
    // focused element dispatches nothing (the driver calls
    // `focus()` twice in `focusNode`).
    set_method(&proto, ctx, state, "focus", 0, |this, _args, state, ctx| {
        let node = this_node(this)?;
        focus_element(state, &node, ctx);
        Ok(BoaValue::undefined())
    });
    set_method(&proto, ctx, state, "blur", 0, |this, _args, state, ctx| {
        let node = this_node(this)?;
        let is_current = state
            .borrow()
            .shared.borrow()
            .active_element
            .as_ref()
            .map(|n| Rc::ptr_eq(n, &node))
            .unwrap_or(false);
        if is_current {
            blur_focused(state, ctx);
        }
        Ok(BoaValue::undefined())
    });


    // -- accessors --


    let get = native_fn(ctx, "get tagName", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        // M243: uppercase iff HTML namespace AND node
        // document is an HTML document.
        let html_doc = in_html_document(&node);
        let borrowed = node.borrow();
        // M86 §0.4: upper-cased iff the element is in the HTML
        // namespace; foreign elements keep the stored qualified
        // name (`foreignObject`, `x:rect`).
        let tag = borrowed.tag_name().unwrap_or("");
        let tag = if borrowed.namespace() == Some(Namespace::Html) && html_doc {
            tag.to_ascii_uppercase()
        } else {
            tag.to_string()
        };
        Ok(js_str(&tag))
    });
    define_accessor(&proto, "tagName", Some(get), None, ctx)?;

    // `Element.localName` (M86): the part after the first `:`, or the
    // whole tag when there is no prefix; `null` for non-elements.
    let get = native_fn(ctx, "get localName", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        let borrowed = node.borrow();
        match borrowed.tag_name() {
            Some(tag) => Ok(js_str(veyra_dom::names::split_qualified_name(tag).1)),
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(&proto, "localName", Some(get), None, ctx)?;

    // `Element.prefix` (M86): the part before the first `:`;
    // `null` when there is no prefix (and for non-elements).
    let get = native_fn(ctx, "get prefix", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        let borrowed = node.borrow();
        match borrowed.tag_name() {
            Some(tag) => match veyra_dom::names::split_qualified_name(tag).0 {
                Some(prefix) => Ok(js_str(prefix)),
                None => Ok(BoaValue::null()),
            },
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(&proto, "prefix", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get id", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        let id = node
            .borrow()
            .get_attribute("id")
            .unwrap_or("")
            .to_string();
        Ok(js_str(&id))
    });
    let set = native_fn(ctx, "set id", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        let value = arg_string(args, 0, ctx)?;
        node.borrow_mut().set_attribute("id", &value);
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });
    define_accessor(&proto, "id", Some(get), Some(set), ctx)?;

    // `HTMLElement.title` (M109): reflects the `title` content
    // attribute, default `""` (spec). Needed by the inline
    // scope-chain precedence test — without it the element
    // layer has no `title` and the name falls through to the
    // document layer, which is the opposite of what the test
    // proves (and the opposite of a real browser).
    let get = native_fn(ctx, "get title", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        let title = node
            .borrow()
            .get_attribute("title")
            .unwrap_or("")
            .to_string();
        Ok(js_str(&title))
    });
    let set = native_fn(ctx, "set title", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        let value = arg_string(args, 0, ctx)?;
        node.borrow_mut().set_attribute("title", &value);
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });
    define_accessor(&proto, "title", Some(get), Some(set), ctx)?;

    let get = native_fn(ctx, "get className", 0, state, |this, _args, _state, _ctx| {
        let node = this_node(this)?;
        let class = node
            .borrow()
            .get_attribute("class")
            .unwrap_or("")
            .to_string();
        Ok(js_str(&class))
    });
    let set = native_fn(ctx, "set className", 1, state, |this, args, state, ctx| {
        let node = this_node(this)?;
        let value = arg_string(args, 0, ctx)?;
        node.borrow_mut().set_attribute("class", &value);
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });
    define_accessor(&proto, "className", Some(get), Some(set), ctx)?;

    // `Element.style` (M95): the live `CSSStyleDeclaration`-like
    // proxy (one per element, cached in `__veyra_refs` — see
    // `style_bindings::element_style`). Getter only: `style` is
    // a readonly accessor in the IDL, so assigning to it is a
    // silent no-op in sloppy code (and the proxy itself is what
    // a page mutates, never the accessor). The accessor lives on
    // the Element prototype only, like `className` — `style` on
    // non-elements stays `undefined`.
    let get = native_fn(ctx, "get style", 0, state, |this, _args, state, ctx| {
        let node = this_node(this)?;
        crate::style_bindings::element_style(state, &node, ctx)
    });
    define_accessor(&proto, "style", Some(get), None, ctx)?;

    // `Element.classList` (M132): the live `DOMTokenList`-like
    // proxy (one per element, cached in `__veyra_refs` — see
    // `class_list_bindings::element_class_list`). Getter only:
    // `classList` is a readonly accessor in the IDL, so
    // assigning to it is a silent no-op in sloppy code (and
    // the proxy itself is what a page mutates, never the
    // accessor). The accessor lives on the Element prototype
    // only, like `className` — `classList` on non-elements
    // stays `undefined`.
    let get = native_fn(ctx, "get classList", 0, state, |this, _args, state, ctx| {
        let node = this_node(this)?;
        crate::class_list_bindings::element_class_list(state, &node, ctx)
    });
    define_accessor(&proto, "classList", Some(get), None, ctx)?;

    // `Element.attributes` (M29 snapshot; M242 live
    // NamedNodeMap of real Attr objects — see
    // `attr_bindings::element_attributes`). Identity holds
    // (`el.attributes === el.attributes`); non-elements
    // never reach this proto.
    let get = native_fn(ctx, "get attributes", 0, state, |this, _args, state, ctx| {
        let node = this_node(this)?;
        if !matches!(node.borrow().kind, NodeKind::Element(_)) {
            return Ok(BoaValue::undefined());
        }
        crate::attr_bindings::element_attributes(state, &node, ctx)
    });
    define_accessor(&proto, "attributes", Some(get), None, ctx)?;

    Ok(proto)
}

/// `DocumentType` members (M242): name/publicId/systemId
/// (+ internalSubset, always "" — Veyra's parser records no
/// internal subset). Brand: a non-doctype receiver throws.
fn install_document_type_members(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    for prop in ["name", "publicId", "systemId", "internalSubset"] {
        let get = native_fn(ctx, &format!("get {prop}"), 0, state, move |this, _a, _s, _c| {
            let node = this_node(this)?;
            let value = match &node.borrow().kind {
                NodeKind::DocumentType {
                    name,
                    public_id,
                    system_id,
                } => match prop {
                    "name" => name.clone(),
                    "publicId" => public_id.clone(),
                    "systemId" => system_id.clone(),
                    _ => String::new(),
                },
                _ => {
                    return Err(type_error(
                        "getter called on a non-DocumentType object",
                    ))
                }
            };
            Ok(js_str(&value))
        });
        define_accessor(proto, prop, Some(get), None, ctx)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Document prototype (chains to the node prototype)
// ---------------------------------------------------------------------------

/// Set `document.title`: replace the text of the first `<title>`
/// element, or create one in `<head>` (creating `<head>` first when
/// there is none). Does nothing when there is no `<html>` element.
fn set_document_title(
    root: &NodeRef,
    value: &str,
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) {
    if let Some(title) = get_elements_by_tag_name(root, "title").into_iter().next() {
        set_text_content(&title, value, state, ctx);
        return;
    }
    let Some(html) = get_elements_by_tag_name(root, "html").into_iter().next() else {
        return;
    };
    let head = match get_elements_by_tag_name(root, "head").into_iter().next() {
        Some(head) => head,
        None => {
            let head = Node::element("head");
            let first_element = html
                .borrow()
                .children
                .iter()
                .find(|c| matches!(c.borrow().kind, NodeKind::Element(_)))
                .cloned();
            let _ = insert_before(&html, head.clone(), first_element.as_ref());
            head
        }
    };
    let title = Node::element("title");
    let _ = append_child(&title, Node::text(value));
    let _ = append_child(&head, title);
}

fn build_document_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    node_proto: &JsObject,
) -> Result<JsObject, JsError> {
    let proto = JsObject::from_proto_and_data(Some(node_proto.clone()), ());
    install_parent_node_methods(&proto, ctx, state);
    // M258: Document.getAnimations (WAAPI).
    crate::waapi_bindings::install_document_waapi(&proto, ctx, state);
    // M233: document.cookie over the context jar.
    crate::element_methods::install_document_cookie(&proto, ctx, state)?;
    crate::document_batch::install_document_batch(&proto, ctx, state)?;

    // M179: `document.URL` / `documentURI` — per-document
    // (a contentDocument wrapper minted in the parent realm
    // answers with the CHILD url via the frame registry).
    for name in ["URL", "documentURI"] {
        let get = native_fn(ctx, &format!("get {name}"), 0, state, |this, _args, state, _ctx| {
            let root = this_node(this)?;
            Ok(js_str(&crate::frame_bindings::document_url_for(state, &root)))
        });
        define_accessor(&proto, name, Some(get), None, ctx)?;
    }
    // M202: `document.referrer` — the Referer this document
    // was loaded with ("" when none/suppressed). Frame
    // documents carry their own (per-realm shared state).
    {
        let get = native_fn(ctx, "get referrer", 0, state, |_this, _args, state, _ctx| {
            Ok(js_str(
                &state.borrow().shared.borrow().document_referrer.clone(),
            ))
        });
        define_accessor(&proto, "referrer", Some(get), None, ctx)?;
    }
    // M213: `document.baseURI` — document URL with `<base
    // href>` applied (Node.baseURI shape, on Document here).
    {
        let get = native_fn(ctx, "get baseURI", 0, state, |this, _args, state, _ctx| {
            let root = this_node(this)?;
            let url = crate::frame_bindings::document_url_for(state, &root);
            Ok(js_str(&veyra_core::document_base_url_from_root(&root, &url)))
        });
        define_accessor(&proto, "baseURI", Some(get), None, ctx)?;
    }
    // M243: `document.contentType` / `characterSet` /
    // `compatMode` / `origin` — absent before (audit M240
    // Document batch); DOMParser makes contentType load-
    // bearing (the requested type, stamped on the root).
    // Defaults: HTML document text/html, plain Document
    // application/xml (the `new Document()` spec value).
    {
        let get = native_fn(ctx, "get contentType", 0, state, |this, _args, _state, _ctx| {
            let root = this_node(this)?;
            let borrowed = root.borrow();
            let content_type = borrowed
                .document_content_type
                .clone()
                .unwrap_or_else(|| {
                    if borrowed.html_document {
                        "text/html".to_string()
                    } else {
                        "application/xml".to_string()
                    }
                });
            Ok(js_str(&content_type))
        });
        define_accessor(&proto, "contentType", Some(get), None, ctx)?;
        let get = native_fn(ctx, "get characterSet", 0, state, |this, _args, _state, _ctx| {
            let _root = this_node(this)?;
            // The engine decodes as UTF-8 (lossy) on every
            // path; DOMParser encoding is UTF-8 by spec.
            Ok(js_str("UTF-8"))
        });
        define_accessor(&proto, "characterSet", Some(get), None, ctx)?;
        // M248: document.charset is the legacy alias.
        let get = native_fn(ctx, "get charset", 0, state, |this, _args, _state, _ctx| {
            let _root = this_node(this)?;
            Ok(js_str("UTF-8"))
        });
        define_accessor(&proto, "charset", Some(get), None, ctx)?;
        let get = native_fn(ctx, "get compatMode", 0, state, |this, _args, _state, _ctx| {
            let root = this_node(this)?;
            Ok(js_str(if root.borrow().quirks_mode {
                "BackCompat"
            } else {
                "CSS1Compat"
            }))
        });
        define_accessor(&proto, "compatMode", Some(get), None, ctx)?;
        let get = native_fn(ctx, "get origin", 0, state, |this, _args, state, _ctx| {
            // Inherited with the URL: a DOMParser document
            // reports the caller's origin.
            let root = this_node(this)?;
            let url = crate::frame_bindings::document_url_for(state, &root);
            let origin = match parse_url(&url) {
                Ok(parsed)
                    if matches!(
                        parsed.scheme.as_str(),
                        "http" | "https" | "ws" | "wss" | "ftp"
                    ) && !parsed.host.is_empty() =>
                {
                    parsed.serialize_origin()
                }
                _ => "null".to_string(),
            };
            Ok(js_str(&origin))
        });
        define_accessor(&proto, "origin", Some(get), None, ctx)?;
    }
    // M243: `document.importNode(node, deep)` /
    // `adoptNode(node)` — the adoption half of DOMParser
    // (plan B): import clones into this document, adopt
    // detaches and moves the same node. A Document or
    // ShadowRoot argument is NotSupportedError (spec).
    // ownerDocument follows the tree root (root walk), so
    // an adopted-but-unappended node reports the realm
    // document until appended — recorded remainder.
    set_method(&proto, ctx, state, "importNode", 1, |this, args, state, ctx| {
        let _root = this_node(this)?;
        let node = arg_node(args, 0)?;
        if matches!(
            node.borrow().kind,
            NodeKind::Document | NodeKind::ShadowRoot { .. }
        ) {
            return Err(throw_dom_exception(
                ctx,
                "NotSupportedError",
                "importNode: node is a Document or ShadowRoot",
            ));
        }
        let deep = args.get(1).map(|v| v.to_boolean()).unwrap_or(false);
        let cloned = clone_node(&node, deep);
        Ok(BoaValue::from(wrap_node(&cloned, ctx, state)))
    });
    set_method(&proto, ctx, state, "adoptNode", 1, |this, args, state, ctx| {
        let _root = this_node(this)?;
        let node = arg_node(args, 0)?;
        if matches!(node.borrow().kind, NodeKind::Document) {
            return Err(throw_dom_exception(
                ctx,
                "NotSupportedError",
                "adoptNode: node is a Document",
            ));
        }
        if let Some(parent) = parent_node(&node) {
            let _ = remove_child(&parent, &node);
            mark_mutated(state);
        }
        // M251: adoptedCallback for custom elements.
        crate::custom_elements::on_adopt(state, ctx, &node);
        Ok(BoaValue::from(wrap_node(&node, ctx, state)))
    });
    set_method(&proto, ctx, state, "getElementById", 1, |this, args, state, ctx| {
        let root = this_node(this)?;
        let id = arg_string(args, 0, ctx)?;
        match get_element_by_id(&root, &id) {
            Some(node) => Ok(BoaValue::from(wrap_node(&node, ctx, state))),
            None => Ok(BoaValue::null()),
        }
    });
    // M103: `document.evaluate(expression, contextNode,
    // namespaceResolver, resultType, result)` — XPath 1.0 Tier 1
    // (see xpath_bindings.rs for the contract).
    set_method(&proto, ctx, state, "evaluate", 1, |this, args, state, ctx| {
        crate::xpath_bindings::document_evaluate(this, args, state, ctx)
    });
    set_method(
        &proto,
        ctx,
        state,
        "getElementsByTagName",
        1,
        |this, args, state, ctx| {
            let root = this_node(this)?;
            let tag = arg_string(args, 0, ctx)?;
            // M158: live `HTMLCollection` (fresh per call).
            fresh_collection(
                state,
                &root,
                CollectionFilter::ByTagName(tag),
                CollectionKind::HtmlCollection,
                true,
                ctx,
            )
        },
    );
    // M162: `document.forms` — `[SameObject]` live
    // `HTMLCollection` of all `<form>` elements, tree order
    // (WHATWG `dom.html` §3.1.7). The cached-collection
    // identity (`document.forms === document.forms`) is the
    // M158 `[SameObject]` rule; liveness is the filter
    // re-running on every access.
    let get = native_fn(ctx, "get forms", 0, state, |this, _args, state, ctx| {
        let root = this_node(this)?;
        cached_collection(
            state,
            &root,
            CollectionFilter::ByTagName("form".to_string()),
            CollectionKind::HtmlCollection,
            true,
            "forms",
            ctx,
        )
    });
    define_accessor(&proto, "forms", Some(get), None, ctx)?;
    // M200 A200-H39: document.images/links/embeds/scripts/anchors
    // — [SameObject] live HTMLCollections (WHATWG §3.1.7).
    for (name, filter) in [
        ("images", CollectionFilter::ByTagName("img".to_string())),
        ("embeds", CollectionFilter::ByTagName("embed".to_string())),
        ("plugins", CollectionFilter::ByTagName("embed".to_string())),
        ("scripts", CollectionFilter::ByTagName("script".to_string())),
        ("links", CollectionFilter::ByTagWithAttr(vec!["a", "area"], "href")),
        ("anchors", CollectionFilter::ByTagWithAttr(vec!["a"], "name")),
    ] {
        let get = native_fn(ctx, &format!("get {name}"), 0, state, move |this, _args, state, ctx| {
            let root = this_node(this)?;
            cached_collection(
                state, &root, filter.clone(),
                CollectionKind::HtmlCollection, true, name, ctx,
            )
        });
        define_accessor(&proto, name, Some(get), None, ctx)?;
    }
    set_method(
        &proto,
        ctx,
        state,
        "getElementsByClassName",
        1,
        |this, args, state, ctx| {
            let root = this_node(this)?;
            let classes = arg_string(args, 0, ctx)?;
            let wanted: Vec<String> = classes
                .split_ascii_whitespace()
                .map(|c| c.to_string())
                .collect();
            // M158: live `HTMLCollection` (fresh per call).
            // Empty class list matches nothing (see the Node
            // method above).
            if wanted.is_empty() {
                return fresh_collection(
                    state,
                    &root,
                    CollectionFilter::Static(Vec::new()),
                    CollectionKind::HtmlCollection,
                    true,
                    ctx,
                );
            }
            fresh_collection(
                state,
                &root,
                CollectionFilter::ByClassName(wanted),
                CollectionKind::HtmlCollection,
                true,
                ctx,
            )
        },
    );
    set_method(
        &proto,
        ctx,
        state,
        "querySelector",
        1,
        |this, args, state, ctx| {
            let root = this_node(this)?;
            let selector = arg_string(args, 0, ctx)?;
            crate::validation::refresh_overlay_tree(ctx, &root, state);
            let found = select_descendants(&root, &selector)?;
            match found.into_iter().next() {
                Some(first) => Ok(BoaValue::from(wrap_node(&first, ctx, state))),
                None => Ok(BoaValue::null()),
            }
        },
    );
    set_method(
        &proto,
        ctx,
        state,
        "querySelectorAll",
        1,
        |this, args, state, ctx| {
            let root = this_node(this)?;
            let selector = arg_string(args, 0, ctx)?;
            crate::validation::refresh_overlay_tree(ctx, &root, state);
            let found = select_descendants(&root, &selector)?;
            // M158: a STATIC `NodeList` — frozen by spec.
            static_node_list(state, found, ctx)
        },
    );
    set_method(&proto, ctx, state, "createElement", 1, |this, args, state, ctx| {
        let _root = this_node(this)?;
        let tag = arg_string(args, 0, ctx)?.to_ascii_lowercase();
        if tag.is_empty()
            || tag
                .bytes()
                .any(|b| matches!(b, b' ' | b'<' | b'>' | b'/' | b'=' | b'"' | b'\'' | b'\t' | b'\n' | b'\r'))
        {
            return Err(type_error(format!("invalid tag name {tag:?}")));
        }
        let element = Node::element(&tag);
        // M251: defined custom element — run its constructor.
        if let Some(obj) = crate::custom_elements::create_element_hook(state, ctx, &element) {
            return Ok(BoaValue::from(obj));
        }
        Ok(BoaValue::from(wrap_node(&element, ctx, state)))
    });
    // `document.createDocumentFragment()` (M180).
    set_method(&proto, ctx, state, "createDocumentFragment", 0, |this, _args, state, ctx| {
        let _root = this_node(this)?;
        let fragment = Node::document_fragment();
        Ok(BoaValue::from(wrap_node(&fragment, ctx, state)))
    });
    // `document.createElementNS(namespace, qualifiedName)` (M86):
    // the DOM "validate and extract" algorithm
    // (`veyra_dom::names::validate_qualified_name`). `namespace` is
    // nullable: missing / `null` / `undefined` / `""` all mean the
    // DOM null namespace (WPT `Document-createElementNS.html`:
    // `namespaceURI` null, plain `Element`) — NOT the HTML
    // namespace. Note `arg_string` coerces JS `null` to the string
    // `"null"`, so the null check here MUST come first. The
    // qualified name is stored VERBATIM: `createElementNS` does NOT
    // lowercase (DOM Standard, internal createElementNS steps —
    // contrast `createElement`, which lowercases), so
    // `createElementNS(HTMLNS, "SPAN")` has localName `"SPAN"` and
    // is an HTMLUnknownElement (WPT, "Upper-case HTML element").
    set_method(&proto, ctx, state, "createElementNS", 2, |this, args, state, ctx| {
        let _root = this_node(this)?;
        let ns_arg: Option<String> = match args.first() {
            None => None,
            Some(v) if v.is_null() || v.is_undefined() => None,
            Some(_) => {
                let s = arg_string(args, 0, ctx)?;
                if s.is_empty() {
                    None
                } else {
                    Some(s)
                }
            }
        };
        let namespace = Namespace::from_uri(ns_arg.as_deref());
        let qualified_name = arg_string(args, 1, ctx)?;
        let (_prefix, _local) =
            veyra_dom::names::validate_qualified_name(&qualified_name, ns_arg.as_deref())
                .map_err(|name| {
                    throw_named(
                        ctx,
                        name,
                        &format!("invalid qualified name {qualified_name:?}"),
                    )
                })?;
        let element = Node::element_ns(&qualified_name, namespace.unwrap_or(Namespace::None));
        if let Some(obj) = crate::custom_elements::create_element_hook(state, ctx, &element) {
            return Ok(BoaValue::from(obj));
        }
        Ok(BoaValue::from(wrap_node(&element, ctx, state)))
    });
    set_method(&proto, ctx, state, "createTextNode", 1, |this, args, state, ctx| {
        let _root = this_node(this)?;
        let data = arg_string(args, 0, ctx)?;
        let text = Node::text(&data);
        Ok(BoaValue::from(wrap_node(&text, ctx, state)))
    });
    set_method(&proto, ctx, state, "createComment", 1, |this, args, state, ctx| {
        let _root = this_node(this)?;
        let data = arg_string(args, 0, ctx)?;
        let comment = Node::comment(&data);
        Ok(BoaValue::from(wrap_node(&comment, ctx, state)))
    });
    // M248: createCDATASection — HTML documents throw
    // NotSupportedError (spec); XML documents create the node.
    set_method(&proto, ctx, state, "createCDATASection", 1, |this, args, state, ctx| {
        let root = this_node(this)?;
        if root.borrow().html_document {
            return Err(throw_dom_exception(
                ctx,
                "NotSupportedError",
                "createCDATASection is not supported in HTML documents",
            ));
        }
        let data = arg_string(args, 0, ctx)?;
        if data.contains("]]>") {
            return Err(throw_dom_exception(
                ctx,
                "InvalidCharacterError",
                "CDATA section data must not contain ']]>'",
            ));
        }
        Ok(BoaValue::from(wrap_node(
            &Node::cdata_section(&data),
            ctx,
            state,
        )))
    });
    // M248: createProcessingInstruction(target, data).
    set_method(
        &proto,
        ctx,
        state,
        "createProcessingInstruction",
        2,
        |this, args, state, ctx| {
            let _root = this_node(this)?;
            let target = arg_string(args, 0, ctx)?;
            let data = arg_string(args, 1, ctx)?;
            veyra_dom::names::validate_qualified_name(&target, None).map_err(|name| {
                throw_dom_exception(
                    ctx,
                    name,
                    &format!("createProcessingInstruction: invalid target {target:?}"),
                )
            })?;
            if data.contains("?>") {
                return Err(throw_dom_exception(
                    ctx,
                    "InvalidCharacterError",
                    "Processing instruction data must not contain '?>'",
                ));
            }
            Ok(BoaValue::from(wrap_node(
                &Node::processing_instruction(&target, &data),
                ctx,
                state,
            )))
        },
    );
    set_method(&proto, ctx, state, "createRange", 0, |this, _args, state, ctx| {
        let root = this_node(this)?;
        Ok(BoaValue::from(crate::range::new_range(&root, ctx, state)?))
    });
    // `document.createTreeWalker(root, whatToShow, filter?)`
    // (M58) — see `crate::treewalker::create_tree_walker`.
    set_method(
        &proto,
        ctx,
        state,
        "createTreeWalker",
        1,
        |this, args, state, ctx| crate::treewalker::create_tree_walker(this, args, state, ctx),
    );
    // `document.getSelection()` (M58) — the same singleton
    // `window.getSelection()` returns.
    set_method(
        &proto,
        ctx,
        state,
        "getSelection",
        0,
        |this, _args, state, ctx| {
            let _root = this_node(this)?;
            Ok(BoaValue::from(
                crate::selection::selection_instance(ctx, state)?,
            ))
        },
    );

    // M161: `document.open()` / `write()` / `writeln()` /
    // `close()` (HTML §8.4, Tier 1 — write sesudah load).
    // The bindings only drive the `DocumentWriteState`
    // machine in the shared state; the rewrite itself is
    // queued and applied by the engine drain in
    // `after_js_for_in_realm` (a synchronous re-parse here
    // would destroy the BoaRuntime that is running this
    // script). `open()` is state-only — it does NOT clear
    // the DOM synchronously: the clearing happens at the
    // drain, when `load_html_no_push` replaces the document
    // (eval §4: a synchronous clear would contradict the
    // pinned drain semantics — in the same script after
    // `close()`, the OLD DOM must still be visible).
    set_method(&proto, ctx, state, "open", 0, |this, _args, state, _ctx| {
        let _root = this_node(this)?;
        {
            let state_ref = state.borrow();
            let mut shared = state_ref.shared.borrow_mut();
            shared.write_state.borrow_mut().open();
            shared.ready_state = crate::runtime::ReadyState::Loading;
        }
        Ok(BoaValue::undefined())
    });
    set_method(&proto, ctx, state, "write", 0, |this, args, state, ctx| {
        let _root = this_node(this)?;
        // ToString per argument (spec), concatenated.
        let mut text = String::new();
        for i in 0..args.len() {
            text.push_str(&arg_string(args, i, ctx)?);
        }
        state
            .borrow()
            .shared
            .borrow()
            .write_state
            .borrow_mut()
            .write(&text);
        Ok(BoaValue::undefined())
    });
    set_method(&proto, ctx, state, "writeln", 0, |this, args, state, ctx| {
        let _root = this_node(this)?;
        let mut text = String::new();
        for i in 0..args.len() {
            text.push_str(&arg_string(args, i, ctx)?);
        }
        state
            .borrow()
            .shared
            .borrow()
            .write_state
            .borrow_mut()
            .writeln(&text);
        Ok(BoaValue::undefined())
    });
    set_method(&proto, ctx, state, "close", 0, |this, _args, state, _ctx| {
        let _root = this_node(this)?;
        let url = state
            .borrow()
            .shared
            .borrow()
            .document_url
            .clone()
            .unwrap_or_else(|| "about:blank".to_string());
        state
            .borrow()
            .shared
            .borrow()
            .write_state
            .borrow_mut()
            .close(&url);
        Ok(BoaValue::undefined())
    });

    // -- accessors --
    // `document.readyState` (M80): `"loading"` /
    // `"interactive"` / `"complete"`, driven by the engine
    // from the navigate path (fresh runtime starts
    // `"loading"`, DOMContentLoaded flips it to
    // `"interactive"`, load finish to `"complete"`).
    // Read-only: no setter, so assigning it is a no-op in
    // sloppy mode / throws in strict mode per Boa's default
    // accessor behaviour, not a custom error.
    let get = native_fn(ctx, "get readyState", 0, state, |_this, _args, state, _ctx| {
        Ok(js_str(state.borrow().shared.borrow().ready_state.as_str()))
    });
    define_accessor(&proto, "readyState", Some(get), None, ctx)?;

    // `document.visibilityState` / `document.hidden` (M192):
    // driven by the browser foreground tab (background pages
    // read "hidden"/true). Engine-synced cell.
    let get = native_fn(ctx, "get visibilityState", 0, state, |_this, _args, state, _ctx| {
        Ok(js_str(if state.borrow().shared.borrow().visibility_hidden { "hidden" } else { "visible" }))
    });
    define_accessor(&proto, "visibilityState", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get hidden", 0, state, |_this, _args, state, _ctx| {
        Ok(js_bool(state.borrow().shared.borrow().visibility_hidden))
    });
    define_accessor(&proto, "hidden", Some(get), None, ctx)?;

    // `document.timeline` (M188): singleton DocumentTimeline;
    // identity stable across reads (refs-cached).
    let get = native_fn(ctx, "get timeline", 0, state, |_this, _args, state, ctx| {
        if let Some(existing) = get_from_refs(state, "__timeline", ctx).filter(|v| !v.is_undefined()) {
            return Ok(existing);
        }
        let timeline = build_timeline(ctx, state).map_err(|e| type_error(format!("timeline: {e:?}")))?;
        store_in_refs(state, "__timeline", BoaValue::from(timeline.clone()), ctx);
        Ok(BoaValue::from(timeline))
    });
    define_accessor(&proto, "timeline", Some(get), None, ctx)?;

    // `document.location` (M100) — the SAME object as
    // `window.location` (spec identity:
    // `document.location === window.location`). The singleton
    // is stored in `__veyra_refs` as `__location` at runtime
    // setup (the M58 `__selection` pattern); a missing entry
    // is a host bug, not a page error.
    let get = native_fn(ctx, "get location", 0, state, |this, _args, state, ctx| {
        // M243: location is null without a browsing context
        // (DOMParser documents, WPT DOMParser url tests).
        let root = this_node(this)?;
        if !is_browsing_document(state, &root) {
            return Ok(BoaValue::null());
        }
        match get_from_refs(state, "__location", ctx).and_then(|v| v.as_object()) {
            Some(obj) => Ok(BoaValue::from(obj)),
            None => Err(type_error("Location not installed")),
        }
    });
    define_accessor(&proto, "location", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get documentElement", 0, state, |this, _args, state, ctx| {
        let root = this_node(this)?;
        // Spec: the document's first element child (<html> for
        // HTML documents; the XML root for responseXML, M241).
        let first = root
            .borrow()
            .children
            .iter()
            .find(|child| child.borrow().is_element())
            .cloned();
        match first {
            Some(el) => Ok(BoaValue::from(wrap_node(&el, ctx, state))),
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(&proto, "documentElement", Some(get), None, ctx)?;

    // M129: `document.doctype` — the document's `DocumentType`
    // child as a JS node wrapper, or `null` when the document has
    // no doctype. DocumentType nodes are already wrappable:
    // `prototype_for` maps them to `__node_proto` (whose
    // `nodeName` returns the doctype name), so no wrapping
    // extension was needed.
    let get = native_fn(ctx, "get doctype", 0, state, |this, _args, state, ctx| {
        let root = this_node(this)?;
        let children = root.borrow().children.clone();
        match children
            .iter()
            .find(|c| matches!(c.borrow().kind, NodeKind::DocumentType { .. }))
        {
            Some(doctype) => Ok(BoaValue::from(wrap_node(doctype, ctx, state))),
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(&proto, "doctype", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get head", 0, state, |this, _args, state, ctx| {
        let root = this_node(this)?;
        match get_elements_by_tag_name(&root, "head").into_iter().next() {
            Some(head) => Ok(BoaValue::from(wrap_node(&head, ctx, state))),
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(&proto, "head", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get body", 0, state, |this, _args, state, ctx| {
        let root = this_node(this)?;
        // M182: in a frameset document, document.body is the
        // frameset element (WHATWG document.body getter).
        let found = get_elements_by_tag_name(&root, "body")
            .into_iter()
            .next()
            .or_else(|| get_elements_by_tag_name(&root, "frameset").into_iter().next());
        match found {
            Some(body) => Ok(BoaValue::from(wrap_node(&body, ctx, state))),
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(&proto, "body", Some(get), None, ctx)?;

    // `document.activeElement` (M38): the focused element, or
    // `<body>` when nothing is focused (no body → `null`). A
    // focused element removed from the document no longer
    // counts (Chrome falls back to `<body>`).
    let get = native_fn(ctx, "get activeElement", 0, state, |this, _args, state, ctx| {
        let root = this_node(this)?;
        let focused = state.borrow().shared.borrow().active_element.clone();
        if let Some(node) = focused {
            if is_connected_node(&node) {
                return Ok(BoaValue::from(wrap_node(&node, ctx, state)));
            }
        }
        match find_body(&root) {
            Some(body) => Ok(BoaValue::from(wrap_node(&body, ctx, state))),
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(&proto, "activeElement", Some(get), None, ctx)?;

    // `document.hasFocus()` (M38): always `true` — the engine
    // has a single active document and no window-focus concept;
    // the focused document is always this one. The driver's
    // `focusNode` path (`_activelyFocused`) calls it; returning
    // `true` is the honest single-window behaviour.
    set_method(&proto, ctx, state, "hasFocus", 0, |_this, _args, _state, _ctx| {
        Ok(js_bool(true))
    });

    let get = native_fn(ctx, "get title", 0, state, |this, _args, _state, _ctx| {
        let root = this_node(this)?;
        Ok(js_str(&document_title(&root).unwrap_or_default()))
    });
    let set = native_fn(ctx, "set title", 1, state, |this, args, state, ctx| {
        let root = this_node(this)?;
        let value = arg_string(args, 0, ctx)?;
        set_document_title(&root, &value, state, ctx);
        mark_mutated(state);
        Ok(BoaValue::undefined())
    });
    define_accessor(&proto, "title", Some(get), Some(set), ctx)?;

    // `document.defaultView` (M37): the window — the global
    // object itself. `window === document.defaultView` is true
    // by construction. Read-only; without it, Playwright's
    // `getElementComputedStyle` returns `undefined` and the
    // whole visible-state path degrades to "assume visible".
    let get = native_fn(ctx, "get defaultView", 0, state, |this, _args, state, ctx| {
        // M243: a document without a browsing context
        // (DOMParser, new Document(), responseXML) has a
        // null defaultView.
        let root = this_node(this)?;
        if is_browsing_document(state, &root) {
            Ok(BoaValue::from(ctx.global_object()))
        } else {
            Ok(BoaValue::null())
        }
    });
    define_accessor(&proto, "defaultView", Some(get), None, ctx)?;

    // `document.elementFromPoint(x, y)` (M37): the topmost
    // element at the point, or `null` — the first entry of
    // `elementsFromPoint`. Non-finite coordinates → `null`
    // (Chrome returns null for points outside the viewport).
    set_method(
        &proto,
        ctx,
        state,
        "elementFromPoint",
        2,
        |this, args, state, ctx| {
            let _root = this_node(this)?;
            let Some((x, y)) = point_args(args, ctx) else {
                return Ok(BoaValue::null());
            };
            let hook = state.borrow().shared.borrow().hit_test_hook.clone();
            let Some(hook) = hook else {
                return Err(type_error(
                    "elementFromPoint requires a layout engine (no hit-test hook installed)",
                ));
            };
            match hook(x, y).into_iter().next() {
                Some(node) => Ok(BoaValue::from(wrap_node(&node, ctx, state))),
                None => Ok(BoaValue::null()),
            }
        },
    );
    // `document.elementsFromPoint(x, y)` (M37): all elements
    // whose border boxes contain the point, topmost first (the
    // hit-test hook's order — deepest, ties broken by later
    // document order). Non-finite coordinates → `[]`.
    set_method(
        &proto,
        ctx,
        state,
        "elementsFromPoint",
        2,
        |this, args, state, ctx| {
            let _root = this_node(this)?;
            let Some((x, y)) = point_args(args, ctx) else {
                return Ok(BoaValue::from(JsArray::from_iter(
                    Vec::<BoaValue>::new(),
                    ctx,
                )));
            };
            let hook = state.borrow().shared.borrow().hit_test_hook.clone();
            let Some(hook) = hook else {
                return Err(type_error(
                    "elementsFromPoint requires a layout engine (no hit-test hook installed)",
                ));
            };
            Ok(wrap_node_list(hook(x, y), ctx, state))
        },
    );

    // `document.onreadystatechange` (M110): Document-only — it
    // is NOT in `EVENT_HANDLER_NAMES` (that table is shared
    // across window/Document/Element). Same accessor semantics
    // as every other `on*`; there is no content attribute per
    // spec, so only the IDL property exists.
    install_event_handler_accessor(&proto, "readystatechange", ctx, state)?;

    Ok(proto)
}

/// `(x, y)` from `elementFromPoint` / `elementsFromPoint`
/// arguments: ToNumber-converted, `None` when either is
/// non-finite (NaN / ±Infinity — Chrome answers null/`[]`
/// for those instead of throwing).
fn point_args(args: &[BoaValue], ctx: &mut Context) -> Option<(f64, f64)> {
    let x = args
        .first()
        .and_then(|v| v.to_number(ctx).ok())
        .unwrap_or(f64::NAN);
    let y = args
        .get(1)
        .and_then(|v| v.to_number(ctx).ok())
        .unwrap_or(f64::NAN);
    if x.is_finite() && y.is_finite() {
        Some((x, y))
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// `window.getComputedStyle` / `Element.checkVisibility` (M37)
// ---------------------------------------------------------------------------
//
// `computed_prop_string` (one computed property as its CSS
// string) lives in `crate::inner_text` (M53 — Boa-free, so the
// engine reuses it for the BiDi innerText locator without the
// js-gated `bindings` module).

/// The driver-read camelCase properties (plan §3.1): the
/// camelCase name and the kebab-case property it reads.
/// M252: every modeled property (72) + derived border
/// side widths + margin/padding shorthand serialization
/// + cursor (unmodeled, reads "" — recorded).
const COMPUTED_CAMEL_PROPS: [(&str, &str); 105] = [
    ("display", "display"),
    ("color", "color"),
    ("backgroundColor", "background-color"),
    ("background", "background"),
    ("fontFamily", "font-family"),
    ("fontSize", "font-size"),
    ("fontWeight", "font-weight"),
    ("fontStyle", "font-style"),
    ("lineHeight", "line-height"),
    ("textAlign", "text-align"),
    ("width", "width"),
    ("height", "height"),
    ("marginTop", "margin-top"),
    ("marginRight", "margin-right"),
    ("marginBottom", "margin-bottom"),
    ("marginLeft", "margin-left"),
    ("paddingTop", "padding-top"),
    ("paddingRight", "padding-right"),
    ("paddingBottom", "padding-bottom"),
    ("paddingLeft", "padding-left"),
    ("borderWidth", "border-width"),
    ("borderStyle", "border-style"),
    ("borderColor", "border-color"),
    ("opacity", "opacity"),
    ("visibility", "visibility"),
    ("whiteSpace", "white-space"),
    ("position", "position"),
    ("top", "top"),
    ("right", "right"),
    ("bottom", "bottom"),
    ("left", "left"),
    ("overflow", "overflow"),
    ("overflowX", "overflow-x"),
    ("overflowY", "overflow-y"),
    ("boxSizing", "box-sizing"),
    ("minWidth", "min-width"),
    ("maxWidth", "max-width"),
    ("minHeight", "min-height"),
    ("maxHeight", "max-height"),
    ("flexDirection", "flex-direction"),
    ("flexWrap", "flex-wrap"),
    ("justifyContent", "justify-content"),
    ("alignItems", "align-items"),
    ("alignContent", "align-content"),
    ("alignSelf", "align-self"),
    ("flexGrow", "flex-grow"),
    ("flexShrink", "flex-shrink"),
    ("flexBasis", "flex-basis"),
    ("order", "order"),
    ("flex", "flex"),
    ("flexFlow", "flex-flow"),
    ("gap", "gap"),
    ("rowGap", "row-gap"),
    ("columnGap", "column-gap"),
    ("zIndex", "z-index"),
    ("verticalAlign", "vertical-align"),
    ("gridTemplateColumns", "grid-template-columns"),
    ("gridTemplateRows", "grid-template-rows"),
    ("gridAutoColumns", "grid-auto-columns"),
    ("gridAutoRows", "grid-auto-rows"),
    ("gridAutoFlow", "grid-auto-flow"),
    ("gridColumn", "grid-column"),
    ("gridRow", "grid-row"),
    ("gridColumnStart", "grid-column-start"),
    ("gridColumnEnd", "grid-column-end"),
    ("gridRowStart", "grid-row-start"),
    ("gridRowEnd", "grid-row-end"),
    ("justifyItems", "justify-items"),
    ("justifySelf", "justify-self"),
    ("backgroundImage", "background-image"),
    ("borderRadius", "border-radius"),
    ("borderTopLeftRadius", "border-top-left-radius"),
    ("borderTopRightRadius", "border-top-right-radius"),
    ("borderBottomRightRadius", "border-bottom-right-radius"),
    ("borderBottomLeftRadius", "border-bottom-left-radius"),
    ("boxShadow", "box-shadow"),
    ("textShadow", "text-shadow"),
    ("transform", "transform"),
    ("transformOrigin", "transform-origin"),
    ("containerType", "container-type"),
    ("containerName", "container-name"),
    ("borderLeftWidth", "border-left-width"),
    ("borderTopWidth", "border-top-width"),
    ("borderRightWidth", "border-right-width"),
    ("borderBottomWidth", "border-bottom-width"),
    ("margin", "margin"),
    ("padding", "padding"),
    ("cursor", "cursor"),
    // M265: animation/transition longhands + shorthands.
    ("animationName", "animation-name"),
    ("animationDuration", "animation-duration"),
    ("animationTimingFunction", "animation-timing-function"),
    ("animationDelay", "animation-delay"),
    ("animationIterationCount", "animation-iteration-count"),
    ("animationDirection", "animation-direction"),
    ("animationFillMode", "animation-fill-mode"),
    ("animationPlayState", "animation-play-state"),
    ("animation", "animation"),
    ("transitionProperty", "transition-property"),
    ("transitionDuration", "transition-duration"),
    ("transitionTimingFunction", "transition-timing-function"),
    ("transitionDelay", "transition-delay"),
    ("transition", "transition"),
    // M266: anchor positioning properties.
    ("anchorName", "anchor-name"),
    ("positionAnchor", "position-anchor"),
    ("positionArea", "position-area"),
];

/// Build the snapshot `CSSStyleDeclaration`-like object for
/// Brand data for a computed-style declaration (M242):
/// methods/accessors on the object verify the receiver.
pub(crate) struct ComputedStyleData {
    node: NodeRef,
    empty: bool,
}

unsafe impl Trace for ComputedStyleData {
    custom_trace!(this, _mark, {});
}
impl Finalize for ComputedStyleData {}
impl JsData for ComputedStyleData {}

fn this_computed_style(
    this: &BoaValue,
) -> Result<(NodeRef, bool), BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error(
            "method called on a non-CSSStyleProperties object",
        ));
    };
    let Some(data) = obj.downcast_ref::<ComputedStyleData>() else {
        return Err(type_error(
            "method called on a non-CSSStyleProperties object",
        ));
    };
    Ok((data.node.clone(), data.empty))
}

/// One computed property, resolved LIVE through the style
/// hook at read time (M242: the declaration is live, not a
/// snapshot — a later style change is visible through the
/// same object).
fn computed_live_value(
    state: &Rc<RefCell<HostState>>,
    node: &NodeRef,
    empty: bool,
    kebab: &str,
) -> String {
    if empty {
        return String::new();
    }
    let hook = state.borrow().shared.borrow().style_hook.clone();
    match hook {
        Some(hook) => {
            let style = hook(node);
            computed_prop_string(style.as_deref(), kebab)
        }
        None => String::new(),
    }
}

/// M252: sorted custom property names on the computed
/// style (Chrome's declaration length/item/cssText
/// include them after the standard properties).
fn computed_custom_names(
    state: &Rc<RefCell<HostState>>,
    node: &NodeRef,
    empty: bool,
) -> Vec<String> {
    if empty {
        return Vec::new();
    }
    let hook = state.borrow().shared.borrow().style_hook.clone();
    match hook.and_then(|h| h(node)) {
        Some(style) => {
            let mut names: Vec<String> =
                style.custom_properties.keys().cloned().collect();
            names.sort();
            names
        }
        None => Vec::new(),
    }
}

/// `getComputedStyle` declaration (M242): a live readonly
/// `CSSStyleProperties` object chaining to
/// `CSSStyleDeclaration.prototype`, one accessor per
/// driver-read camelCase property resolved at read time,
/// plus the declaration method surface. Readonly: no
/// setters, `setProperty` is a no-op, `removeProperty`
/// returns "". `empty` is the pseudo-element case: a
/// non-null, non-"" pseudo returns an EMPTY declaration
/// (Veyra computes no pseudo style — never the element's
/// own style).
fn computed_style_object(
    node: &NodeRef,
    empty: bool,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = get_from_refs(state, "__css_style_properties_proto", ctx)
        .and_then(|v| v.as_object())
        .unwrap_or_else(|| ObjectInitializer::new(ctx).build());
    let obj = ObjectInitializer::with_native_data_and_proto(
        ComputedStyleData {
            node: node.clone(),
            empty,
        },
        proto,
        ctx,
    )
    .build();
    for (i, (camel, kebab)) in COMPUTED_CAMEL_PROPS.iter().enumerate() {
        let get = native_fn(
            ctx,
            &format!("get {camel}"),
            0,
            state,
            move |this, _args, state, _ctx| {
                let (node, empty) = this_computed_style(this)?;
                Ok(js_str(&computed_live_value(state, &node, empty, kebab)))
            },
        );
        define_accessor(&obj, camel, Some(get), None, ctx)?;
        // Indexed getter: cs[i] is the i-th property name.
        let name = *kebab;
        let get = native_fn(ctx, &format!("get {i}"), 0, state, move |this, _a, _s, _c| {
            this_computed_style(this)?;
            Ok(js_str(name))
        });
        define_accessor(&obj, &i.to_string(), Some(get), None, ctx)?;
    }
    let get = native_fn(ctx, "get length", 0, state, |this, _a, state, _c| {
        let (node, empty) = this_computed_style(this)?;
        let customs = computed_custom_names(state, &node, empty).len();
        Ok(BoaValue::from(
            (COMPUTED_CAMEL_PROPS.len() + customs) as f64,
        ))
    });
    define_accessor(&obj, "length", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get cssText", 0, state, |this, _a, state, _c| {
        let (node, empty) = this_computed_style(this)?;
        if empty {
            return Ok(js_str(""));
        }
        let mut out = String::new();
        for (_camel, kebab) in COMPUTED_CAMEL_PROPS {
            let value = computed_live_value(state, &node, false, kebab);
            if !value.is_empty() {
                out.push_str(kebab);
                out.push_str(": ");
                out.push_str(&value);
                out.push_str("; ");
            }
        }
        for name in computed_custom_names(state, &node, false) {
            let value = computed_live_value(state, &node, false, &name);
            if !value.is_empty() {
                out.push_str(&name);
                out.push_str(": ");
                out.push_str(&value);
                out.push_str("; ");
            }
        }
        Ok(js_str(out.trim_end()))
    });
    define_accessor(&obj, "cssText", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get parentRule", 0, state, |this, _a, _s, _c| {
        this_computed_style(this)?;
        Ok(BoaValue::null())
    });
    define_accessor(&obj, "parentRule", Some(get), None, ctx)?;
    set_method(&obj, ctx, state, "getPropertyValue", 1, |this, args, state, ctx| {
        let (node, empty) = this_computed_style(this)?;
        let raw = arg_string(args, 0, ctx)?;
        // Custom property names are case-sensitive; standard
        // names are ASCII case-insensitive.
        let name = if raw.starts_with("--") {
            raw
        } else {
            raw.to_ascii_lowercase()
        };
        Ok(js_str(&computed_live_value(state, &node, empty, &name)))
    });
    set_method(&obj, ctx, state, "getPropertyPriority", 1, |this, _a, _s, _c| {
        this_computed_style(this)?;
        Ok(js_str(""))
    });
    // Readonly declaration: mutation methods are no-ops.
    set_method(&obj, ctx, state, "setProperty", 3, |this, _a, _s, _c| {
        this_computed_style(this)?;
        Ok(BoaValue::undefined())
    });
    set_method(&obj, ctx, state, "removeProperty", 1, |this, _a, _s, _c| {
        this_computed_style(this)?;
        Ok(js_str(""))
    });
    set_method(&obj, ctx, state, "item", 1, |this, args, state, _c| {
        let (node, empty) = this_computed_style(this)?;
        let idx = args.first().and_then(|v| v.as_number()).unwrap_or(f64::NAN);
        if !idx.is_finite() || idx < 0.0 {
            return Ok(js_str(""));
        }
        let idx = idx as usize;
        if let Some((_camel, kebab)) = COMPUTED_CAMEL_PROPS.get(idx) {
            return Ok(js_str(kebab));
        }
        let customs = computed_custom_names(state, &node, empty);
        Ok(match customs.get(idx - COMPUTED_CAMEL_PROPS.len()) {
            Some(name) => js_str(name),
            None => js_str(""),
        })
    });
    Ok(obj)
}

/// The `checkVisibility` options dict: `{ checkVisibilityCSS,
/// checkOpacity }`, both default false. Absent / non-object
/// init means both false.
fn parse_visibility_options(arg: Option<&BoaValue>, ctx: &mut Context) -> (bool, bool) {
    let Some(obj) = arg.and_then(|v| v.as_object()) else {
        return (false, false);
    };
    let mut get = |name: &str| {
        obj.get(JsString::from(name), ctx)
            .map(|v| v.to_boolean())
            .unwrap_or(false)
    };
    (get("checkVisibilityCSS"), get("checkOpacity"))
}

// ---------------------------------------------------------------------------
// Event prototype
// ---------------------------------------------------------------------------

pub(crate) fn build_event_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = JsObject::with_object_proto(ctx.intrinsics());

    set_method(
        &proto,
        ctx,
        state,
        "preventDefault",
        0,
        |this, _args, _state, _ctx| {
            let event_state = this_event_state(this)?;
            let mut borrowed = event_state.borrow_mut();
            // M187: passive listener -> preventDefault no-op.
            if borrowed.cancelable && borrowed.passive_depth == 0 {
                borrowed.default_prevented = true;
            }
            Ok(BoaValue::undefined())
        },
    );
    set_method(
        &proto,
        ctx,
        state,
        "stopPropagation",
        0,
        |this, _args, _state, _ctx| {
            let event_state = this_event_state(this)?;
            event_state.borrow_mut().propagation_stopped = true;
            Ok(BoaValue::undefined())
        },
    );
    // M187: stopImmediatePropagation sets BOTH flags (DOM).
    set_method(
        &proto,
        ctx,
        state,
        "stopImmediatePropagation",
        0,
        |this, _args, _state, _ctx| {
            let event_state = this_event_state(this)?;
            let mut borrowed = event_state.borrow_mut();
            borrowed.propagation_stopped = true;
            borrowed.immediate_propagation_stopped = true;
            Ok(BoaValue::undefined())
        },
    );
    // M187: phase constants on the prototype (instances) —
    // the constructor gets its own copies in
    // `build_event_constructor`.
    for (name, value) in [
        ("NONE", 0.0),
        ("CAPTURING_PHASE", 1.0),
        ("AT_TARGET", 2.0),
        ("BUBBLING_PHASE", 3.0),
    ] {
        let _ = proto.set(js_string!(name), BoaValue::from(value), false, ctx);
    }

    let get = native_fn(ctx, "get type", 0, state, |this, _args, _state, _ctx| {
        let event_state = this_event_state(this)?;
        let ty = event_state.borrow().event_type.clone();
        Ok(js_str(&ty))
    });
    define_accessor(&proto, "type", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get target", 0, state, |this, _args, state, ctx| {
        let event_state = this_event_state(this)?;
        let borrowed = event_state.borrow();
        if borrowed.target_is_window {
            return Ok(BoaValue::from(ctx.global_object()));
        }
        if let Some(id) = borrowed.target_xhr_id {
            return Ok(
                get_from_refs(state, &format!("__xhr_{id}"), ctx).unwrap_or(BoaValue::null())
            );
        }
        if let Some(id) = borrowed.target_ws_id {
            return Ok(
                get_from_refs(state, &format!("__ws_{id}"), ctx).unwrap_or(BoaValue::null())
            );
        }
        if let Some(id) = borrowed.target_es_id {
            return Ok(
                get_from_refs(state, &format!("__es_{id}"), ctx).unwrap_or(BoaValue::null())
            );
        }
        if let Some(id) = borrowed.target_abort_signal_id {
            return Ok(
                get_from_refs(state, &format!("__abort_signal_{id}"), ctx)
                    .unwrap_or(BoaValue::null()),
            );
        }
        if let Some(id) = borrowed.target_filereader_id {
            return Ok(
                get_from_refs(state, &format!("__filereader_{id}"), ctx)
                    .unwrap_or(BoaValue::null()),
            );
        }
        if let Some(id) = borrowed.target_worker_id {
            return Ok(
                get_from_refs(state, &format!("__worker_{id}"), ctx).unwrap_or(BoaValue::null())
            );
        }
        if let Some(id) = borrowed.target_upload_id {
            return Ok(
                get_from_refs(state, &format!("__xhr_upload_{id}"), ctx)
                    .unwrap_or(BoaValue::null()),
            );
        }
        if let Some(id) = borrowed.target_port_id {
            return Ok(
                get_from_refs(state, &format!("__port_{id}"), ctx).unwrap_or(BoaValue::null())
            );
        }
        if let Some(id) = borrowed.target_event_target_id {
            return Ok(
                get_from_refs(state, &format!("__event_target_{id}"), ctx)
                    .unwrap_or(BoaValue::null()),
            );
        }
        let target = borrowed.target.clone();
        if let Some(id) = borrowed.target_mql_id {
            return Ok(
                get_from_refs(state, &format!("__mql_{id}"), ctx)
                    .unwrap_or(BoaValue::null()),
            );
        }
        let current = borrowed.current_target.clone();
        drop(borrowed);
        match target {
            Some(target) => {
                // Retargeting (M180): a listener outside the
                // target's shadow tree sees the host. With no
                // currentTarget (window phase / after dispatch)
                // the target retargets all the way out.
                let mut visible = target;
                loop {
                    let root = root_of(&visible, false);
                    if !root.borrow().is_shadow_root() {
                        break;
                    }
                    if let Some(current) = &current {
                        if Rc::ptr_eq(&root_of(current, false), &root) {
                            break;
                        }
                    }
                    match shadow_host(&root) {
                        Some(host) => visible = host,
                        None => break,
                    }
                }
                Ok(BoaValue::from(wrap_node(&visible, ctx, state)))
            }
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(&proto, "target", Some(get), None, ctx)?;
    // M187 legacy alias: srcElement === target.
    let get = native_fn(ctx, "get srcElement", 0, state, |this, _args, _state, ctx| {
        match this.as_object() {
            Some(obj) => Ok(obj
                .get(js_string!("target"), ctx)
                .unwrap_or(BoaValue::null())),
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(&proto, "srcElement", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get currentTarget", 0, state, |this, _args, state, ctx| {
        let event_state = this_event_state(this)?;
        let borrowed = event_state.borrow();
        if borrowed.current_target_is_window {
            return Ok(BoaValue::from(ctx.global_object()));
        }
        if let Some(id) = borrowed.current_target_xhr_id {
            return Ok(
                get_from_refs(state, &format!("__xhr_{id}"), ctx).unwrap_or(BoaValue::null())
            );
        }
        if let Some(id) = borrowed.current_target_ws_id {
            return Ok(
                get_from_refs(state, &format!("__ws_{id}"), ctx).unwrap_or(BoaValue::null())
            );
        }
        if let Some(id) = borrowed.current_target_es_id {
            return Ok(
                get_from_refs(state, &format!("__es_{id}"), ctx).unwrap_or(BoaValue::null())
            );
        }
        if let Some(id) = borrowed.current_target_abort_signal_id {
            return Ok(
                get_from_refs(state, &format!("__abort_signal_{id}"), ctx)
                    .unwrap_or(BoaValue::null()),
            );
        }
        if let Some(id) = borrowed.current_target_filereader_id {
            return Ok(
                get_from_refs(state, &format!("__filereader_{id}"), ctx)
                    .unwrap_or(BoaValue::null()),
            );
        }
        if let Some(id) = borrowed.current_target_worker_id {
            return Ok(
                get_from_refs(state, &format!("__worker_{id}"), ctx).unwrap_or(BoaValue::null())
            );
        }
        if let Some(id) = borrowed.current_target_upload_id {
            return Ok(
                get_from_refs(state, &format!("__xhr_upload_{id}"), ctx)
                    .unwrap_or(BoaValue::null()),
            );
        }
        if let Some(id) = borrowed.current_target_port_id {
            return Ok(
                get_from_refs(state, &format!("__port_{id}"), ctx)
                    .unwrap_or(BoaValue::null()),
            );
        }
        if let Some(id) = borrowed.current_target_mql_id {
            return Ok(
                get_from_refs(state, &format!("__mql_{id}"), ctx)
                    .unwrap_or(BoaValue::null()),
            );
        }
        if let Some(id) = borrowed.current_target_event_target_id {
            return Ok(
                get_from_refs(state, &format!("__event_target_{id}"), ctx)
                    .unwrap_or(BoaValue::null()),
            );
        }
        let current = borrowed.current_target.clone();
        match current {
            Some(target) => Ok(BoaValue::from(wrap_node(&target, ctx, state))),
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(&proto, "currentTarget", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get bubbles", 0, state, |this, _args, _state, _ctx| {
        let event_state = this_event_state(this)?;
        let bubbles = event_state.borrow().bubbles;
        Ok(js_bool(bubbles))
    });
    define_accessor(&proto, "bubbles", Some(get), None, ctx)?;

    let get = native_fn(ctx, "get cancelable", 0, state, |this, _args, _state, _ctx| {
        let event_state = this_event_state(this)?;
        let cancelable = event_state.borrow().cancelable;
        Ok(js_bool(cancelable))
    });
    define_accessor(&proto, "cancelable", Some(get), None, ctx)?;

    let get = native_fn(
        ctx,
        "get defaultPrevented",
        0,
        state,
        |this, _args, _state, _ctx| {
            let event_state = this_event_state(this)?;
            let prevented = event_state.borrow().default_prevented;
            Ok(js_bool(prevented))
        },
    );
    define_accessor(&proto, "defaultPrevented", Some(get), None, ctx)?;

    // `Event.composed` (M180).
    let get = native_fn(ctx, "get composed", 0, state, |this, _args, _state, _ctx| {
        let event_state = this_event_state(this)?;
        let composed = event_state.borrow().composed;
        Ok(js_bool(composed))
    });
    define_accessor(&proto, "composed", Some(get), None, ctx)?;

    // M187: eventPhase / isTrusted / timeStamp.
    let get = native_fn(ctx, "get eventPhase", 0, state, |this, _args, _state, _ctx| {
        let event_state = this_event_state(this)?;
        let v = event_state.borrow().event_phase as f64;
        Ok(BoaValue::from(v))
    });
    define_accessor(&proto, "eventPhase", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get isTrusted", 0, state, |this, _args, _state, _ctx| {
        let event_state = this_event_state(this)?;
        let v = event_state.borrow().is_trusted;
        Ok(js_bool(v))
    });
    define_accessor(&proto, "isTrusted", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get timeStamp", 0, state, |this, _args, _state, _ctx| {
        let event_state = this_event_state(this)?;
        let v = event_state.borrow().time_stamp;
        Ok(BoaValue::from(v))
    });
    define_accessor(&proto, "timeStamp", Some(get), None, ctx)?;
    // M187 legacy: cancelBubble (get = propagation stopped;
    // set true = stopPropagation, set false = no-op) and
    // returnValue (get = !defaultPrevented; set false =
    // preventDefault). srcElement is installed below as a
    // second accessor sharing the target getter.
    let get = native_fn(ctx, "get cancelBubble", 0, state, |this, _args, _state, _ctx| {
        let event_state = this_event_state(this)?;
        let v = event_state.borrow().propagation_stopped;
        Ok(js_bool(v))
    });
    let set = native_fn(ctx, "set cancelBubble", 1, state, |this, args, _state, _ctx| {
        let event_state = this_event_state(this)?;
        if args.first().map(|v| v.to_boolean()).unwrap_or(false) {
            event_state.borrow_mut().propagation_stopped = true;
        }
        Ok(BoaValue::undefined())
    });
    define_accessor(&proto, "cancelBubble", Some(get), Some(set), ctx)?;
    let get = native_fn(ctx, "get returnValue", 0, state, |this, _args, _state, _ctx| {
        let event_state = this_event_state(this)?;
        let v = !event_state.borrow().default_prevented;
        Ok(js_bool(v))
    });
    let set = native_fn(ctx, "set returnValue", 1, state, |this, args, _state, _ctx| {
        let event_state = this_event_state(this)?;
        if !args.first().map(|v| v.to_boolean()).unwrap_or(true) {
            let mut borrowed = event_state.borrow_mut();
            if borrowed.cancelable && borrowed.passive_depth == 0 {
                borrowed.default_prevented = true;
            }
        }
        Ok(BoaValue::undefined())
    });
    define_accessor(&proto, "returnValue", Some(get), Some(set), ctx)?;

    // `Event.composedPath()` (M180): the dispatch path as seen
    // from the current listener — entries inside a CLOSED
    // shadow tree are hidden from listeners outside it; open
    // trees are fully visible. Empty outside dispatch.
    set_method(&proto, ctx, state, "composedPath", 0, |this, _args, state, ctx| {
        let event_state = this_event_state(this)?;
        let borrowed = event_state.borrow();
        if !borrowed.dispatching {
            return Ok(BoaValue::from(JsArray::from_iter(
                Vec::<BoaValue>::new(),
                ctx,
            )));
        }
        // M187: window / non-node target dispatch — the path
        // is just the target itself.
        if borrowed.path.is_empty() {
            if borrowed.target_is_window {
                return Ok(BoaValue::from(JsArray::from_iter(
                    vec![BoaValue::from(ctx.global_object())],
                    ctx,
                )));
            }
            if let Some(target) = &borrowed.composed_path_target {
                return Ok(BoaValue::from(JsArray::from_iter(
                    vec![target.clone()],
                    ctx,
                )));
            }
            for (id, prefix) in [
                (borrowed.target_xhr_id, "__xhr_"),
                (borrowed.target_ws_id, "__ws_"),
                (borrowed.target_es_id, "__es_"),
                (borrowed.target_abort_signal_id, "__abort_signal_"),
                (borrowed.target_filereader_id, "__filereader_"),
                (borrowed.target_worker_id, "__worker_"),
                (borrowed.target_upload_id, "__xhr_upload_"),
                (borrowed.target_port_id, "__port_"),
                (borrowed.target_mql_id, "__mql_"),
                (borrowed.target_event_target_id, "__event_target_"),
            ] {
                if let Some(id) = id {
                    let value = get_from_refs(state, &format!("{prefix}{id}"), ctx)
                        .unwrap_or(BoaValue::null());
                    return Ok(BoaValue::from(JsArray::from_iter(vec![value], ctx)));
                }
            }
            return Ok(BoaValue::from(JsArray::from_iter(
                Vec::<BoaValue>::new(),
                ctx,
            )));
        }
        let current_root = borrowed
            .current_target
            .as_ref()
            .map(|c| root_of(c, false));
        let mut values: Vec<BoaValue> = Vec::new();
        for entry in &borrowed.path {
            let entry_root = root_of(entry, false);
            let hidden = entry_root.borrow().shadow_mode() == Some(ShadowMode::Closed)
                && !current_root
                    .as_ref()
                    .map(|r| Rc::ptr_eq(r, &entry_root))
                    .unwrap_or(false);
            if !hidden {
                values.push(BoaValue::from(wrap_node(entry, ctx, state)));
            }
        }
        if borrowed.path_includes_window {
            values.push(BoaValue::from(ctx.global_object()));
        }
        Ok(BoaValue::from(JsArray::from_iter(values, ctx)))
    });

    Ok(proto)
}

// ---------------------------------------------------------------------------
// `URL`, `fetch`, `Response`, `Headers` (M8)
// ---------------------------------------------------------------------------

/// `this` must be a `URL` wrapper.
fn this_url(this: &BoaValue) -> Result<Rc<RefCell<VeyraUrl>>, BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-URL object"));
    };
    let Some(data) = obj.downcast_ref::<UrlData>() else {
        return Err(type_error("method called on a non-URL object"));
    };
    Ok(data.url.clone())
}

/// `this` as its shared URL + ref id (for `searchParams`).
fn this_url_shared(this: &BoaValue) -> Result<(Rc<RefCell<VeyraUrl>>, u64), BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-URL object"));
    };
    let Some(data) = obj.downcast_ref::<UrlData>() else {
        return Err(type_error("method called on a non-URL object"));
    };
    Ok((data.url.clone(), data.id))
}

/// `this` must be a `Response` wrapper: downcast it and run
/// `try_consume` on it. The outer `Err` is the sync
/// non-Response `TypeError`; the inner `Err` is the
/// already-used rejection (the caller turns it into a
/// rejected promise via `reject_type_error`).
fn try_consume_this(
    this: &BoaValue,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<Result<Vec<u8>, String>, BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-Response object"));
    };
    let Some(data) = obj.downcast_ref::<ResponseData>() else {
        return Err(type_error("method called on a non-Response object"));
    };
    // M253: a disturbed or locked body stream is unusable.
    let (disturbed, locked) =
        crate::streams_bindings::body_stream_state(&data.body_stream, ctx, state);
    if disturbed || locked {
        return Ok(Err("Response body already used".to_string()));
    }
    Ok(try_consume(&data))
}

/// M167: consume a body (Fetch §5.3 "consume body").
/// Returns the body bytes, marking the body used — EXCEPT a
/// null body, which resolves empty WITHOUT marking (spec
/// consume-body step 5: "If object's body is null, then run
/// successSteps with an empty byte sequence"). A second consume
/// of a non-null body is a `TypeError` (step 1: "If object is
/// unusable, then return a promise rejected with a `TypeError`").
/// Pure Rust, no Boa — unit-tested below. Veyra has no
/// `ReadableStream`, so there is no "locked" state: "disturbed"
/// is exactly the `used` flag, and "unusable" collapses to it.
/// M170: generalized over `ResponseData` / `RequestData` —
/// the only difference is the error message's noun.
pub(crate) fn try_consume_body(
    body: &Option<Vec<u8>>,
    used: &Cell<bool>,
    kind: &str,
) -> Result<Vec<u8>, String> {
    if used.get() {
        return Err(format!("{kind} body already used"));
    }
    match body {
        None => Ok(Vec::new()),
        Some(bytes) => {
            used.set(true);
            Ok(bytes.clone())
        }
    }
}

/// M167: consume a response body — `try_consume_body` with
/// the `Response` noun (kept for `try_consume_this` + the
/// unit tests).
fn try_consume(data: &ResponseData) -> Result<Vec<u8>, String> {
    try_consume_body(&data.body, &data.used, "Response")
}

/// The `URL` prototype: read-only accessors + `toString()`. The
/// prototype is stored in `__veyra_refs` under `__url_proto`.
/// M129: the `XMLSerializer` prototype — `serializeToString(node)`
/// only. The argument is resolved with the same `arg_node` every
/// DOM method uses (a present non-node argument is a `TypeError`),
/// then delegated to the existing `outer_html` serializer, which
/// already handles Document / DocumentType / Element / Text /
/// Comment. The prototype is stored in `__veyra_refs` under
/// `__xml_serializer_proto`. `pub(crate)` in M139: the worker
/// scope installs the same constructor (a worker has no DOM, so
/// `serializeToString` can only ever see non-nodes there — but
/// the constructor itself must exist).
pub(crate) fn build_xml_serializer_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = JsObject::with_object_proto(ctx.intrinsics());
    set_method(
        &proto,
        ctx,
        state,
        "serializeToString",
        1,
        |_this, args, _state, _ctx| {
            let node = arg_node(args, 0)?;
            Ok(js_str(&outer_html(&node)))
        },
    );
    Ok(proto)
}

/// M129: the `XMLSerializer` constructor. Instances are plain
/// objects on the `__xml_serializer_proto` prototype (no native
/// data — the serializer is stateless). Follows the `URL`
/// constructor shape (`make_native` + `FunctionObjectBuilder`);
/// like `URL`, a plain call also returns an instance — Veyra
/// does not distinguish constructed from plain calls here.
pub(crate) fn build_xml_serializer_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsFunction, JsError> {
    let native = make_native(state, |_this, _args, state, ctx| {
        let proto = match get_from_refs(state, "__xml_serializer_proto", ctx)
            .and_then(|v| v.as_object())
        {
            Some(proto) => proto,
            None => return Err(type_error("XMLSerializer prototype not installed")),
        };
        let obj = JsObject::from_proto_and_data(Some(proto), ());
        Ok(BoaValue::from(obj))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("XMLSerializer")
        .length(0)
        .constructor(true)
        .build();
    // M139: link `XMLSerializer.prototype` to the methods object
    // (and vice versa for `constructor`) — the Event pattern.
    // Without this, `new XMLSerializer() instanceof
    // XMLSerializer` throws ("function has non-object prototype
    // in instanceof check"): the instances are built on the
    // proto, but the constructor itself had no `.prototype`.
    if let Some(proto) = get_from_refs(state, "__xml_serializer_proto", ctx)
        .and_then(|v| v.as_object())
    {
        if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
            let _ = ctor_obj.set(js_string!("prototype"), proto.clone(), false, ctx);
            let _ = proto.set(js_string!("constructor"), ctor.clone(), false, ctx);
        }
    }
    Ok(ctor)
}

fn build_url_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = JsObject::with_object_proto(ctx.intrinsics());
    let get_href = native_fn(ctx, "get href", 0, state, |this, _args, _state, _ctx| {
        Ok(js_str(&this_url(this)?.borrow().to_href()))
    });
    define_accessor(&proto, "href", Some(get_href), None, ctx)?;
    let get_protocol = native_fn(ctx, "get protocol", 0, state, |this, _args, _state, _ctx| {
        Ok(js_str(&format!("{}:", this_url(this)?.borrow().scheme)))
    });
    define_accessor(&proto, "protocol", Some(get_protocol), None, ctx)?;
    let get_host = native_fn(ctx, "get host", 0, state, |this, _args, _state, _ctx| {
        let url = this_url(this)?;
        let url = url.borrow();
        let host = match url.port {
            Some(p) if Some(p) != url.default_port() => format!("{}:{p}", url.host),
            _ => url.host.clone(),
        };
        Ok(js_str(&host))
    });
    define_accessor(&proto, "host", Some(get_host), None, ctx)?;
    let get_hostname = native_fn(ctx, "get hostname", 0, state, |this, _args, _state, _ctx| {
        Ok(js_str(&this_url(this)?.borrow().host))
    });
    define_accessor(&proto, "hostname", Some(get_hostname), None, ctx)?;
    let get_port = native_fn(ctx, "get port", 0, state, |this, _args, _state, _ctx| {
        let url = this_url(this)?;
        let url = url.borrow();
        let port = match url.port {
            Some(p) if Some(p) != url.default_port() => p.to_string(),
            _ => String::new(),
        };
        Ok(js_str(&port))
    });
    define_accessor(&proto, "port", Some(get_port), None, ctx)?;
    let get_pathname = native_fn(ctx, "get pathname", 0, state, |this, _args, _state, _ctx| {
        Ok(js_str(&this_url(this)?.borrow().path))
    });
    define_accessor(&proto, "pathname", Some(get_pathname), None, ctx)?;
    let get_search = native_fn(ctx, "get search", 0, state, |this, _args, _state, _ctx| {
        let url = this_url(this)?;
        let url = url.borrow();
        Ok(js_str(&match url.query.as_ref() {
            Some(q) => format!("?{q}"),
            None => String::new(),
        }))
    });
    // M83: `url.search = "..."` writes the query (a leading
    // `?` is stripped; empty clears it) — the live params
    // object re-syncs from it on its next access.
    let set_search = native_fn(ctx, "set search", 1, state, |this, args, _state, ctx| {
        let (url, _) = this_url_shared(this)?;
        let raw = arg_string(args, 0, ctx)?;
        let query = raw.strip_prefix('?').unwrap_or(&raw);
        url.borrow_mut().query = if query.is_empty() {
            None
        } else {
            Some(query.to_string())
        };
        Ok(BoaValue::undefined())
    });
    define_accessor(&proto, "search", Some(get_search), Some(set_search), ctx)?;
    // M83 §0.3: `url.searchParams` is LIVE — the returned
    // object shares the URL's query (mutations flow both ways)
    // and is cached per URL, so repeated access returns the
    // same object.
    let get_search_params =
        native_fn(ctx, "get searchParams", 0, state, |this, _args, state, ctx| {
            let (url, id) = this_url_shared(this)?;
            Ok(BoaValue::from(
                crate::url_search_params::params_for_url(id, url, ctx, state)?,
            ))
        });
    define_accessor(&proto, "searchParams", Some(get_search_params), None, ctx)?;
    // M100: `URL.prototype.hash` is the fragment with a
    // leading '#', `""` when absent (a bare trailing '#' is
    // an empty fragment — `""` here, visible only in `href`).
    let get_hash = native_fn(ctx, "get hash", 0, state, |this, _args, _state, _ctx| {
        let url = this_url(this)?;
        let url = url.borrow();
        Ok(js_str(&match url.fragment.as_ref() {
            Some(f) if !f.is_empty() => format!("#{f}"),
            _ => String::new(),
        }))
    });
    define_accessor(&proto, "hash", Some(get_hash), None, ctx)?;
    set_method(&proto, ctx, state, "toString", 0, |this, _args, _state, _ctx| {
        Ok(js_str(&this_url(this)?.borrow().to_href()))
    });
    // M241: origin/username/password (audit M240: all three
    // read undefined). Origin is the serialized origin for
    // tuple-origin schemes, "null" for opaque ones.
    let get_origin = native_fn(ctx, "get origin", 0, state, |this, _args, _state, _ctx| {
        let url = this_url(this)?;
        let url = url.borrow();
        let origin = match url.scheme.as_str() {
            // file: origins are opaque in browsers ("null").
            "http" | "https" | "ws" | "wss" | "ftp" => {
                if url.host.is_empty() {
                    "null".to_string()
                } else {
                    url.serialize_origin()
                }
            }
            _ => "null".to_string(),
        };
        Ok(js_str(&origin))
    });
    define_accessor(&proto, "origin", Some(get_origin), None, ctx)?;
    for part in ["username", "password"] {
        let get = native_fn(ctx, &format!("get {part}"), 0, state, move |this, _args, _state, _ctx| {
            let url = this_url(this)?;
            let url = url.borrow();
            Ok(js_str(if part == "username" {
                &url.username
            } else {
                &url.password
            }))
        });
        let set = native_fn(ctx, &format!("set {part}"), 1, state, move |this, args, _state, ctx| {
            let (url, _) = this_url_shared(this)?;
            let raw = arg_string(args, 0, ctx)?;
            // Userinfo percent-encode set (minimal): the
            // characters that would break re-parsing.
            let encoded: String = raw
                .chars()
                .flat_map(|c| match c {
                    '@' => "%40".chars().collect::<Vec<_>>(),
                    ':' if part == "username" => "%3A".chars().collect(),
                    '/' => "%2F".chars().collect(),
                    '?' => "%3F".chars().collect(),
                    '#' => "%23".chars().collect(),
                    ' ' => "%20".chars().collect(),
                    c => vec![c],
                })
                .collect();
            let mut url = url.borrow_mut();
            if !url.host.is_empty() {
                if part == "username" {
                    url.username = encoded;
                } else if !url.username.is_empty() || !encoded.is_empty() {
                    url.password = encoded;
                }
            }
            Ok(BoaValue::undefined())
        });
        define_accessor(&proto, part, Some(get), Some(set), ctx)?;
    }
    Ok(proto)
}

/// Resolve `input` for `new URL(input, base?)`: an absolute input
/// wins; otherwise `base` (if given) or the document URL is the
/// base. `None` on any parse failure.
pub(crate) fn resolve_url_input(
    input: &str,
    base: Option<&str>,
    state: &Rc<RefCell<HostState>>,
) -> Option<VeyraUrl> {
    let shared = state.borrow().shared.clone();
    let (doc_url, doc_root) = {
        let shared = shared.borrow();
        (shared.document_url.clone(), shared.document_root.clone())
    };
    // M213: relative resolution honors `<base href>` (the
    // document base URL), like fetch/anchor/img in a browser.
    let doc_base = doc_url
        .as_ref()
        .map(|url| veyra_core::document_base_url_from_root(&doc_root, url));
    let base_url = base
        .and_then(|b| parse_url(b).ok())
        .or_else(|| doc_base.as_deref().and_then(|d| parse_url(d).ok()));
    match base_url {
        Some(base) => base.resolve(input).ok(),
        None => parse_url(input).ok(),
    }
}

/// Build a URL instance object around a parsed URL (shared
/// by the constructor and `URL.parse`, M241).
pub(crate) fn make_url_object(
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
    url: VeyraUrl,
) -> Result<JsObject, BoaError> {
    let proto = match get_from_refs(state, "__url_proto", ctx).and_then(|v| v.as_object()) {
        Some(proto) => proto,
        None => return Err(type_error("URL prototype not installed")),
    };
    Ok(ObjectInitializer::with_native_data_and_proto(
        UrlData {
            url: Rc::new(RefCell::new(url)),
            id: next_ref_id(state),
        },
        proto,
        ctx,
    )
    .build())
}

/// M241: parse for `URL.canParse`/`URL.parse` — explicit
/// base only, never the document base. Invalid base fails
/// even for absolute input (spec parses the base first).
fn parse_url_static(input: &str, base: Option<&str>) -> Option<VeyraUrl> {
    match base {
        Some(base) => parse_url(base).ok()?.resolve(input).ok(),
        None => parse_url(input).ok(),
    }
}

/// The `URL` constructor function: `new URL(url[, base])`.
/// Throws a `TypeError` on an unparseable input (no base to resolve
/// against, or an invalid base). Called with `new` it returns a
/// fresh object carrying `UrlData` + the URL prototype (a
/// constructor that returns an object uses that object, per spec).
pub(crate) fn build_url_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsFunction, JsError> {
    let native = make_native(state, |_this, args, state, ctx| {
        let input = arg_string(args, 0, ctx)?;
        let base = match args.get(1) {
            Some(v) if !v.is_undefined() && !v.is_null() => {
                Some(v.to_string(ctx)?.to_std_string_lossy())
            }
            _ => None,
        };
        let Some(url) = resolve_url_input(&input, base.as_deref(), state) else {
            return Err(type_error("Invalid URL"));
        };
        Ok(BoaValue::from(make_url_object(state, ctx, url)?))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("URL")
        .length(1)
        .constructor(true)
        .build();
    // M198: `URL.createObjectURL(blob)` /
    // `URL.revokeObjectURL(url)` statics (File API). Installed
    // on the constructor here so window and worker scope (both
    // call this builder) get them. A non-Blob argument is a
    // TypeError (no MediaSource in Veyra).
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let create = native_fn(ctx, "createObjectURL", 1, state, |_this, args, state, ctx| {
            let Some(blob) = args.first().and_then(crate::blob_bindings::blob_of) else {
                return Err(type_error(
                    "URL.createObjectURL requires a Blob argument",
                ));
            };
            match crate::blob_bindings::create_object_url(state, &blob) {
                Ok(url) => Ok(js_str(&url)),
                Err(message) => Err(throw_dom_exception(ctx, "QuotaExceededError", &message)),
            }
        });
        let _ = ctor_obj.set(js_string!("createObjectURL"), create, false, ctx);
        let revoke = native_fn(ctx, "revokeObjectURL", 1, state, |_this, args, state, ctx| {
            let url = arg_string(args, 0, ctx)?;
            crate::blob_bindings::revoke_object_url(state, &url);
            Ok(BoaValue::undefined())
        });
        let _ = ctor_obj.set(js_string!("revokeObjectURL"), revoke, false, ctx);
        // M241: URL.canParse / URL.parse (WHATWG URL statics).
        let can_parse = native_fn(ctx, "canParse", 1, state, |_this, args, state, ctx| {
            let input = arg_string(args, 0, ctx)?;
            let base = match args.get(1) {
                Some(v) if !v.is_undefined() && !v.is_null() => {
                    Some(v.to_string(ctx)?.to_std_string_lossy())
                }
                _ => None,
            };
            // No document-base fallback: canParse('/p') is
            // false without an explicit base (spec). An
            // invalid base is false even for absolute input.
            Ok(js_bool(parse_url_static(&input, base.as_deref()).is_some()))
        });
        let _ = ctor_obj.set(js_string!("canParse"), can_parse, false, ctx);
        let parse = native_fn(ctx, "parse", 1, state, |_this, args, state, ctx| {
            let input = arg_string(args, 0, ctx)?;
            let base = match args.get(1) {
                Some(v) if !v.is_undefined() && !v.is_null() => {
                    Some(v.to_string(ctx)?.to_std_string_lossy())
                }
                _ => None,
            };
            match parse_url_static(&input, base.as_deref()) {
                Some(url) => Ok(BoaValue::from(make_url_object(state, ctx, url)?)),
                None => Ok(BoaValue::null()),
            }
        });
        let _ = ctor_obj.set(js_string!("parse"), parse, false, ctx);
    }
    Ok(ctor)
}

/// Build a `Headers` object from raw header pairs (M166).
/// M170: the guard is a parameter now — `Immutable` for
/// fetch responses (the old `make_headers` behavior) and
/// `Response` for constructed responses.
fn make_headers(
    headers: Vec<(String, String)>,
    guard: HeadersGuard,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, BoaError> {
    make_headers_object(headers, guard, ctx, state)
}

/// The `Response` prototype: `text()` / `json()`, each returning a
/// `Promise`. Stored in `__veyra_refs` as `__response_proto`.
pub(crate) fn build_response_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = JsObject::with_object_proto(ctx.intrinsics());
    // M167: `bodyUsed` (Fetch §5.3) — get-only accessor: `true`
    // iff the body is non-null and its stream is disturbed
    // (i.e. the `used` flag); a null-body response is never
    // used. Assigning `r.bodyUsed = true` does not stick (no
    // setter; the property is get-only).
    let get = native_fn(ctx, "get bodyUsed", 0, state, |this, _args, state, ctx| {
        let Some(obj) = this.as_object() else {
            return Err(type_error("method called on a non-Response object"));
        };
        let Some(data) = obj.downcast_ref::<ResponseData>() else {
            return Err(type_error("method called on a non-Response object"));
        };
        let (disturbed, _) =
            crate::streams_bindings::body_stream_state(&data.body_stream, ctx, state);
        Ok(js_bool(data.used.get() || disturbed))
    });
    define_accessor(&proto, "bodyUsed", Some(get), None, ctx)?;
    // M253: `body` — ReadableStream over the buffered bytes
    // (null for a null body), same object every get.
    let get = native_fn(ctx, "get body", 0, state, |this, _args, state, ctx| {
        let Some(obj) = this.as_object() else {
            return Err(type_error("method called on a non-Response object"));
        };
        let Some(data) = obj.downcast_ref::<ResponseData>() else {
            return Err(type_error("method called on a non-Response object"));
        };
        crate::streams_bindings::body_stream(&data.body, &data.body_stream, ctx, state)
    });
    define_accessor(&proto, "body", Some(get), None, ctx)?;
    set_method(&proto, ctx, state, "text", 0, |this, _args, state, ctx| {
        let body = match try_consume_this(this, ctx, state)? {
            Ok(body) => body,
            Err(msg) => return reject_type_error(ctx, &msg),
        };
        let text = String::from_utf8_lossy(&body).into_owned();
        promise_resolve(ctx, js_str(&text))
    });
    set_method(&proto, ctx, state, "json", 0, |this, _args, state, ctx| {
        // Consume FIRST: the body is marked used before parsing
        // (consume-body's `successSteps` runs the converter
        // AFTER the stream is disturbed), so `json()` on
        // invalid JSON rejects with the `SyntaxError` from
        // `JSON.parse` AND leaves `bodyUsed` true (gate check
        // 10 pins both halves).
        let body = match try_consume_this(this, ctx, state)? {
            Ok(body) => body,
            Err(msg) => return reject_type_error(ctx, &msg),
        };
        // M170: the `JSON.parse` dance is shared with
        // `Request.json()` (`parse_json_bytes`).
        match parse_json_bytes(ctx, &body) {
            Ok(value) => promise_resolve(ctx, value),
            Err(err) => {
                let reason = err.into_opaque(ctx)?;
                promise_reject(ctx, reason)
            }
        }
    });
    // M170: `Response.blob()` (Fetch §5.3) — consume, then a
    // `Blob` of the bytes whose type is the response's
    // `Content-Type` (the body's MIME type). A null body
    // resolves an empty Blob with type `""`.
    set_method(&proto, ctx, state, "blob", 0, |this, _args, state, ctx| {
        let (body, type_) = {
            let Some(obj) = this.as_object() else {
                return Err(type_error("method called on a non-Response object"));
            };
            let Some(data) = obj.downcast_ref::<ResponseData>() else {
                return Err(type_error("method called on a non-Response object"));
            };
            let type_ = crate::headers::get_from_list(&data.headers, "content-type")
                .map(|v| crate::blob_bindings::sanitize_blob_type(&v))
                .unwrap_or_default();
            let (disturbed, locked) =
                crate::streams_bindings::body_stream_state(&data.body_stream, ctx, state);
            let body = match if disturbed || locked {
                Err("Response body already used".to_string())
            } else {
                try_consume(&data)
            } {
                Ok(body) => body,
                Err(msg) => return reject_type_error(ctx, &msg),
            };
            (body, type_)
        };
        let blob = crate::blob_bindings::make_blob_object(
            std::rc::Rc::new(body),
            type_,
            ctx,
            state,
        )?;
        promise_resolve(ctx, BoaValue::from(blob))
    });
    // M170: `Response.arrayBuffer()` (Fetch §5.3) — consume,
    // then an `ArrayBuffer` copy of the bytes.
    set_method(
        &proto,
        ctx,
        state,
        "arrayBuffer",
        0,
        |this, _args, state, ctx| {
            let body = match try_consume_this(this, ctx, state)? {
                Ok(body) => body,
                Err(msg) => return reject_type_error(ctx, &msg),
            };
            let buffer = crate::blob_bindings::make_array_buffer(&body, ctx)?;
            promise_resolve(ctx, buffer)
        },
    );
    // M152: `Response.clone()` (Fetch §5.5 + §2.2.6 "clone a
    // response") — a copy preserving type, URL list (hence
    // `redirected`), status, headers, and body bytes. The clone
    // gets a NEW `Headers` object from the same list (mutating
    // it does not affect the original). M167: the clone's `used`
    // is fresh `false` (a clone is a new body), and `clone()`
    // throws `TypeError` synchronously when "this is unusable"
    // (Fetch §5.5 `clone()` method step 1) — this closes the
    // deviation the M152 eval §5.2 recorded (no body-used
    // tracking then; `clone()` never threw). M170: the clone
    // also preserves `statusText` (a constructed response's
    // `""` survives) and the headers guard (a constructed
    // response's clone stays mutable). No `body` property
    // is added here.
    set_method(&proto, ctx, state, "clone", 0, |this, _args, state, ctx| {
        let Some(obj) = this.as_object() else {
            return Err(type_error("method called on a non-Response object"));
        };
        let Some(data) = obj.downcast_ref::<ResponseData>() else {
            return Err(type_error("method called on a non-Response object"));
        };
        let (disturbed, locked) =
            crate::streams_bindings::body_stream_state(&data.body_stream, ctx, state);
        if data.used.get() || disturbed || locked {
            return Err(type_error("Response body already used"));
        }
        let (body, status, status_text, url, response_type, redirected, headers, headers_guard) = (
            data.body.clone(),
            data.status,
            data.status_text.clone(),
            data.url.clone(),
            data.response_type.clone(),
            data.redirected,
            data.headers.clone(),
            data.headers_guard,
        );
        let clone = build_response_object(
            body,
            status,
            Some(&status_text),
            url,
            &response_type,
            redirected,
            headers,
            headers_guard,
            ctx,
            state,
        )?;
        Ok(BoaValue::from(clone))
    });
    Ok(proto)
}

/// Build a `Response` object from a `FetchResult`. `statusText`
/// comes from the static reason-phrase table, not the wire.
/// `tainting` is the Fetch §4.1 step 14 filtered response for
/// the request: `Cors(include)` = cross-origin `mode: 'cors'`
/// — `type` is `'cors'` and the projected headers are filtered
/// to the CORS-safelisted + exposed names; `Basic` =
/// same-origin — `type` is `'basic'`, headers unfiltered;
/// `Opaque` = cross-origin `mode: 'no-cors'` (M151) — Fetch
/// §2.2.6: `type` is `'opaque'`, status 0, statusText `""`,
/// headers empty, body null (empty here), url `""`.
/// M152: `redirected` (Fetch §5.5) is the plumbed
/// `FetchResult.redirected` on the `Basic` / `Cors` arms and
/// `false` on the `Opaque` arm — the opaque filtered
/// response's URL list is « » (size 0, never > 1).
#[derive(Debug, Clone, Copy)]
enum ResponseTainting {
    /// Same-origin — `type: "basic"`, headers unfiltered.
    Basic,
    /// Cross-origin `mode: "cors"` — `type: "cors"`, headers
    /// CORS-filtered; the bool is credentials mode `include`.
    Cors(bool),
    /// Cross-origin `mode: "no-cors"` — `type: "opaque"`,
    /// status 0, empty headers, null body, empty URL.
    Opaque,
}

/// Build a `Response` object from plain values (M152) — the
/// object-building tail shared by `make_response` (which decides
/// the values per tainting arm), `Response.clone()` (which
/// reads them off `this`), and the `Response` constructor +
/// statics (M170). `status_text`: `None` derives it from the
/// static reason-phrase table (fetch responses); `Some` uses
/// it verbatim (constructed responses — `""` by default, NOT
/// the reason phrase). `headers_guard` is `Immutable` for
/// fetch responses + `error()` / `redirect()`, `Response` for
/// constructed ones. The `headers` property is a NEW
/// `Headers` object from the list on every call.
pub(crate) fn build_response_object(
    body: Option<Vec<u8>>,
    status: u16,
    status_text: Option<&str>,
    url: String,
    response_type: &str,
    redirected: bool,
    headers: Vec<(String, String)>,
    headers_guard: HeadersGuard,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, BoaError> {
    let proto = match get_from_refs(state, "__response_proto", ctx).and_then(|v| v.as_object()) {
        Some(proto) => proto,
        None => return Err(type_error("Response prototype not installed")),
    };
    let status_text = status_text
        .map(str::to_string)
        .unwrap_or_else(|| reason_phrase(status).to_string());
    let obj = ObjectInitializer::with_native_data_and_proto(
        ResponseData {
            body,
            // M167: every fresh response starts unused; `clone()`
            // builds through here too, so the clone is unused
            // even when the original was used — except `clone()`
            // refuses a used original before reaching this.
            used: Cell::new(false),
            body_stream: Cell::new(0),
            status,
            status_text: status_text.clone(),
            url: url.clone(),
            response_type: response_type.to_string(),
            redirected,
            headers: headers.clone(),
            headers_guard,
        },
        proto,
        ctx,
    )
    .build();
    let headers = make_headers(headers, headers_guard, ctx, state)?;
    define_data(&obj, "ok", js_bool((200..300).contains(&status)), true, true, true, ctx)
        .map_err(|e| BoaError::from_native(JsNativeError::typ().with_message(e.message)))?;
    define_data(
        &obj,
        "status",
        BoaValue::from(f64::from(status)),
        true,
        true,
        true,
        ctx,
    )
    .map_err(|e| BoaError::from_native(JsNativeError::typ().with_message(e.message)))?;
    define_data(
        &obj,
        "statusText",
        js_str(&status_text),
        true,
        true,
        true,
        ctx,
    )
    .map_err(|e| BoaError::from_native(JsNativeError::typ().with_message(e.message)))?;
    define_data(&obj, "url", js_str(&url), true, true, true, ctx)
        .map_err(|e| BoaError::from_native(JsNativeError::typ().with_message(e.message)))?;
    define_data(
        &obj,
        "type",
        js_str(response_type),
        true,
        true,
        true,
        ctx,
    )
    .map_err(|e| BoaError::from_native(JsNativeError::typ().with_message(e.message)))?;
    define_data(
        &obj,
        "redirected",
        js_bool(redirected),
        true,
        true,
        true,
        ctx,
    )
    .map_err(|e| BoaError::from_native(JsNativeError::typ().with_message(e.message)))?;
    define_data(
        &obj,
        "headers",
        BoaValue::from(headers),
        true,
        true,
        true,
        ctx,
    )
    .map_err(|e| BoaError::from_native(JsNativeError::typ().with_message(e.message)))?;
    Ok(obj)
}

fn make_response(
    result: &FetchResult,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    tainting: ResponseTainting,
) -> Result<JsObject, BoaError> {
    let (response_type, headers, status, url, body, redirected) = match tainting {
        ResponseTainting::Cors(include) => (
            "cors",
            crate::cors::filter_response_headers(&result.headers, include),
            result.status,
            result.final_url.clone(),
            Some(result.body.clone()),
            result.redirected,
        ),
        ResponseTainting::Basic => (
            "basic",
            // M200 A200-H1: Set-Cookie never reaches JS.
            result.headers.iter()
                .filter(|(k, _)| !k.eq_ignore_ascii_case("set-cookie")
                    && !k.eq_ignore_ascii_case("set-cookie2"))
                .cloned().collect(),
            result.status,
            result.final_url.clone(),
            Some(result.body.clone()),
            result.redirected,
        ),
        // Fetch §2.2.6: an opaque filtered response has type
        // "opaque", status 0, status message "", header list
        // « », body null, URL list « » (so `url` is "") — and
        // `redirected` is false (the URL list's size is 0).
        // M167: the null body is `None`, not an empty `Vec` —
        // `text()` on it resolves `""` WITHOUT marking used
        // (Fetch §5.3 consume-body step 5).
        ResponseTainting::Opaque => ("opaque", Vec::new(), 0, String::new(), None, false),
    };
    build_response_object(
        body,
        status,
        None,
        url,
        response_type,
        redirected,
        headers,
        HeadersGuard::Immutable,
        ctx,
        state,
    )
}

/// Resolve a URL string against the document base (M170):
/// the base `fetch()` / `Request` / `Response.redirect`
/// share — the document URL when present, absolute-only
/// otherwise. `None` when the input does not parse.
pub(crate) fn resolve_request_url(
    input: &str,
    state: &Rc<RefCell<HostState>>,
) -> Option<VeyraUrl> {
    let doc_url = state.borrow().shared.borrow().document_url.clone();
    match &doc_url {
        Some(base) => parse_url(base)
            .ok()
            .and_then(|b| b.resolve(input).ok()),
        None => parse_url(input).ok(),
    }
}

/// A null-body status (Fetch §2.2, L1472): 101, 103, 204,
/// 205, 304 — a body with one of these statuses is a
/// `TypeError` in "initialize a response".
fn is_null_body_status(status: u16) -> bool {
    matches!(status, 101 | 103 | 204 | 205 | 304)
}

/// Fetch §5.5 "reason-phrase" token: HTAB / SP / VCHAR /
/// obs-text (RFC 7230 §3.1.2). Anything else in a
/// non-empty `statusText` is a `TypeError`.
fn is_valid_reason_phrase(text: &str) -> bool {
    text.bytes()
        .all(|b| b == 0x09 || b == 0x20 || (0x21..=0x7e).contains(&b) || b >= 0x80)
}

/// Fetch §5.5 "initialize a response" (M170): `init` + an
/// extracted body-with-type → the validated (status,
/// statusText, headers, body). `RangeError` for a status
/// outside 200–599, `TypeError` for a bad `statusText` or
/// a body with a null-body status. The header fill goes
/// through the `response` guard (`Set-Cookie` silently
/// dropped); the body's default `Content-Type` is appended
/// when absent (a direct list append — `Content-Type` is
/// never a forbidden response-header name).
/// `init` is `None` only for the statics that fix their
/// own fields (`error()` / `redirect()` build through
/// `build_response_object` directly instead).
fn initialize_response(
    init: Option<&JsObject>,
    body: Option<(Vec<u8>, Option<String>)>,
    ctx: &mut Context,
) -> Result<(u16, String, Vec<(String, String)>, Option<Vec<u8>>), BoaError> {
    let mut status: u16 = 200;
    let mut status_text = String::new();
    let mut headers: Vec<(String, String)> = Vec::new();
    if let Some(init) = init {
        let s = init.get(js_string!("status"), ctx)?;
        if !s.is_undefined() && !s.is_null() {
            // WebIDL `unsigned short` (modulo 2^16; NaN → 0).
            let n = s.to_number(ctx)?;
            status = if n.is_finite() {
                (n as i64).rem_euclid(65536) as u16
            } else {
                0
            };
        }
        if !(200..=599).contains(&status) {
            return Err(range_error(format!(
                "Response status {status} is outside the range 200–599"
            )));
        }
        let st = init.get(js_string!("statusText"), ctx)?;
        if !st.is_undefined() && !st.is_null() {
            status_text = st.to_string(ctx)?.to_std_string_lossy();
        }
        if !status_text.is_empty() && !is_valid_reason_phrase(&status_text) {
            return Err(type_error(
                "Response statusText is not a valid reason-phrase token",
            ));
        }
        let h = init.get(js_string!("headers"), ctx)?;
        if !h.is_undefined() && !h.is_null() {
            let pairs = crate::headers::pairs_from_init(&h, ctx)?;
            crate::headers::fill_guarded(&mut headers, pairs, HeadersGuard::Response)
                .map_err(type_error)?;
        }
    }
    let (body_bytes, content_type) = match body {
        Some((bytes, ct)) => (Some(bytes), ct),
        None => (None, None),
    };
    if body_bytes.is_some() {
        if is_null_body_status(status) {
            return Err(type_error(format!(
                "Response with status {status} cannot have a body"
            )));
        }
        if let Some(ct) = content_type {
            if !crate::headers::has_in_list(&headers, "content-type") {
                crate::headers::append_to_list(
                    &mut headers,
                    "Content-Type",
                    &ct,
                    HeadersGuard::Response,
                )
                .map_err(type_error)?;
            }
        }
    }
    Ok((status, status_text, headers, body_bytes))
}

/// The `Response` constructor (M170): `new Response(body?,
/// init?)` per Fetch §5.5 — extract the body, initialize
/// the response (guard `"response"` on its headers), and
/// build the object through `build_response_object` with
/// the explicit `statusText` (default `""`, NOT the reason
/// phrase). `new Response()` with no arguments is a 200
/// empty response. The prototype is looked up from
/// `__veyra_refs` at call time (the M169 rule — never
/// capture a `JsObject` in a `make_native` closure).
/// Statics `error()` / `redirect(url, status?)` /
/// `json(data, init?)` are set on the constructor object
/// (the `DOMRect.fromRect` pattern).
fn build_response_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsFunction, JsError> {
    let native = make_native(state, |this, args, state, ctx| {
        if !called_with_new(this, ctx) {
            return Err(type_error(
                "Response constructor cannot be called without 'new'",
            ));
        }
        let body_arg = args.first().cloned().unwrap_or(BoaValue::undefined());
        let init_obj = args.get(1).and_then(|v| v.as_object());
        let body = crate::shared_body::extract_request_body(&body_arg, ctx, state)?;
        let (status, status_text, headers, body_bytes) =
            initialize_response(init_obj.as_ref(), body, ctx)?;
        let obj = build_response_object(
            body_bytes,
            status,
            Some(&status_text),
            String::new(),
            "default",
            false,
            headers,
            HeadersGuard::Response,
            ctx,
            state,
        )?;
        Ok(BoaValue::from(obj))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("Response")
        .length(0)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let proto = match get_from_refs(state, "__response_proto", ctx).and_then(|v| v.as_object())
        {
            Some(proto) => proto,
            None => {
                return Err(boa_error_to_js(
                    &type_error("Response prototype not installed"),
                    None,
                ))
            }
        };
        let _ = ctor_obj.set(js_string!("prototype"), proto.clone(), false, ctx);
        let _ = proto.set(js_string!("constructor"), ctor.clone(), false, ctx);
        // `Response.error()`: a network-error response —
        // guard `"immutable"`, type `"error"`, status 0.
        let error_fn = native_fn(ctx, "error", 0, state, |_this, _args, state, ctx| {
            let obj = build_response_object(
                None,
                0,
                Some(""),
                String::new(),
                "error",
                false,
                Vec::new(),
                HeadersGuard::Immutable,
                ctx,
                state,
            )?;
            Ok(BoaValue::from(obj))
        });
        let _ = ctor_obj.set(js_string!("error"), BoaValue::from(error_fn), false, ctx);
        // `Response.redirect(url, status = 302)`: parse with
        // the document base, `RangeError` for a non-redirect
        // status, guard `"immutable"`, `Location` set to the
        // serialized URL.
        let redirect_fn =
            native_fn(ctx, "redirect", 1, state, |_this, args, state, ctx| {
                let url_arg = arg_string(args, 0, ctx)?;
                let status_arg = args.get(1).cloned().unwrap_or(BoaValue::undefined());
                let status: u16 = if status_arg.is_undefined() || status_arg.is_null() {
                    302
                } else {
                    let n = status_arg.to_number(ctx)?;
                    if n.is_finite() {
                        (n as i64).rem_euclid(65536) as u16
                    } else {
                        0
                    }
                };
                if !matches!(status, 301 | 302 | 303 | 307 | 308) {
                    return Err(range_error(format!(
                        "Response.redirect status {status} is not a redirect status"
                    )));
                }
                let parsed = resolve_request_url(&url_arg, state).ok_or_else(|| {
                    type_error(format!("Response.redirect: invalid URL '{url_arg}'"))
                })?;
                let headers = vec![("Location".to_string(), parsed.to_href())];
                let obj = build_response_object(
                    None,
                    status,
                    Some(""),
                    String::new(),
                    "default",
                    false,
                    headers,
                    HeadersGuard::Immutable,
                    ctx,
                    state,
                )?;
                Ok(BoaValue::from(obj))
            });
        let _ = ctor_obj.set(
            js_string!("redirect"),
            BoaValue::from(redirect_fn),
            false,
            ctx,
        );
        // `Response.json(data, init?)`: serialize the data
        // (a circular input throws the `TypeError` from
        // `JSON.stringify`), then initialize with body type
        // `application/json` and guard `"response"`.
        let json_fn = native_fn(ctx, "json", 1, state, |_this, args, state, ctx| {
            let data = args.first().cloned().unwrap_or(BoaValue::undefined());
            let json_text = stringify_json_value(ctx, &data)?;
            let init_obj = args.get(1).and_then(|v| v.as_object());
            let body = Some((
                json_text.into_bytes(),
                Some("application/json".to_string()),
            ));
            let (status, status_text, headers, body_bytes) =
                initialize_response(init_obj.as_ref(), body, ctx)?;
            let obj = build_response_object(
                body_bytes,
                status,
                Some(&status_text),
                String::new(),
                "default",
                false,
                headers,
                HeadersGuard::Response,
                ctx,
                state,
            )?;
            Ok(BoaValue::from(obj))
        });
        let _ = ctor_obj.set(js_string!("json"), BoaValue::from(json_fn), false, ctx);
    }
    Ok(ctor)
}

/// Install the `Response` global (M170; called from
/// `install_globals`, right after `Headers` — the
/// fetch-companions order).
pub(crate) fn install_response(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let ctor = build_response_constructor(ctx, state)?;
    ctx.global_object()
        .set(js_string!("Response"), ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    Ok(())
}

/// Static reason-phrase table for `Response.statusText`. Only the
/// codes the engine can plausibly surface; anything else is `""`.
pub(crate) fn reason_phrase(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        204 => "No Content",
        301 => "Moved Permanently",
        302 => "Found",
        304 => "Not Modified",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "",
    }
}

/// The global `Promise` constructor object.
fn promise_constructor(ctx: &mut Context) -> Result<JsObject, BoaError> {
    let value = ctx.global_object().get(js_string!("Promise"), ctx)?;
    value
        .as_object()
        .ok_or_else(|| type_error("Promise constructor missing"))
}

/// Call a static method of the `Promise` constructor.
fn promise_static(ctx: &mut Context, name: &str, arg: BoaValue) -> Result<BoaValue, BoaError> {
    let promise = promise_constructor(ctx)?;
    let method = promise.get(JsString::from(name), ctx)?;
    let Some(func) = method.as_object().and_then(JsFunction::from_object) else {
        return Err(type_error(format!("Promise.{name} is not available")));
    };
    func.call(&BoaValue::from(promise), &[arg], ctx)
}

/// `Promise.resolve(value)`.
pub(crate) fn promise_resolve(ctx: &mut Context, value: BoaValue) -> Result<BoaValue, BoaError> {
    promise_static(ctx, "resolve", value)
}

/// `Promise.reject(reason)`. `pub(crate)` (M147): the media
/// `play()` rejection is built in `media_bindings`.
pub(crate) fn promise_reject(ctx: &mut Context, reason: BoaValue) -> Result<BoaValue, BoaError> {
    promise_static(ctx, "reject", reason)
}

/// Create a pending promise and return it with its resolver id.
/// The executor stores the `resolve` / `reject` functions in
/// `__veyra_refs` (`__deferred_resolve_<id>` /
/// `__deferred_reject_<id>`); `resolve_deferred` /
/// `reject_deferred` call and delete them. Used by
/// `Blob.text()` / `Blob.arrayBuffer()` and by `fetch()` when a
/// signal is passed — the promise settles through a `GenericJob`
/// on `drain_jobs`, never synchronously inside the native call
/// (the M81 shape).
pub(crate) fn deferred_promise(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(BoaValue, u64), BoaError> {
    let id = next_ref_id(state);
    let executor = FunctionObjectBuilder::new(
        ctx.realm(),
        make_native_id(state, id, |_this, args, state, id, ctx| {
            if let Some(resolve) = args.first() {
                store_in_refs(
                    state,
                    &format!("__deferred_resolve_{id}"),
                    resolve.clone(),
                    ctx,
                );
            }
            if let Some(reject) = args.get(1) {
                store_in_refs(
                    state,
                    &format!("__deferred_reject_{id}"),
                    reject.clone(),
                    ctx,
                );
            }
            Ok(BoaValue::undefined())
        }),
    )
    .name("")
    .length(2)
    .build();
    let ctor = promise_constructor(ctx)?;
    let promise = ctor.construct(&[BoaValue::from(executor)], None, ctx)?;
    Ok((BoaValue::from(promise), id))
}

/// Resolve a deferred promise (and drop its stored resolvers).
pub(crate) fn resolve_deferred(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    id: u64,
    value: BoaValue,
) {
    if let Some(resolve) = get_from_refs(state, &format!("__deferred_resolve_{id}"), ctx)
        .and_then(|v| v.as_object())
        .and_then(JsFunction::from_object)
    {
        let _ = resolve.call(&BoaValue::undefined(), &[value], ctx);
    }
    delete_from_refs(state, &format!("__deferred_resolve_{id}"), ctx);
    delete_from_refs(state, &format!("__deferred_reject_{id}"), ctx);
}

/// Reject a deferred promise (and drop its stored resolvers).
pub(crate) fn reject_deferred(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    id: u64,
    reason: BoaValue,
) {
    if let Some(reject) = get_from_refs(state, &format!("__deferred_reject_{id}"), ctx)
        .and_then(|v| v.as_object())
        .and_then(JsFunction::from_object)
    {
        let _ = reject.call(&BoaValue::undefined(), &[reason], ctx);
    }
    delete_from_refs(state, &format!("__deferred_resolve_{id}"), ctx);
    delete_from_refs(state, &format!("__deferred_reject_{id}"), ctx);
}

/// Request-body extraction lives in `crate::shared_body`
/// (M83 follow-up: `bindings.rs` is orchestration only —
/// `install_globals` + `fetch()` registration).

/// A rejected promise carrying a `TypeError` with `message`.
/// `fetch()` never throws synchronously for bad input / wrong
/// origin / missing hook — it rejects, per the plan.
/// `pub(crate)` in M170: the `Request` body methods reject
/// the same way (`request_bindings`).
pub(crate) fn reject_type_error(ctx: &mut Context, message: &str) -> Result<BoaValue, BoaError> {
    let err = BoaError::from_native(JsNativeError::typ().with_message(message.to_string()));
    let value = err.into_opaque(ctx)?;
    promise_reject(ctx, value)
}

/// A rejected promise carrying a real `DOMException`
/// (M203: clipboard `NotAllowedError` / `QuotaExceededError`
/// rejections — the spec rejection shape, not a TypeError).
pub(crate) fn reject_dom_exception(
    ctx: &mut Context,
    name: &str,
    message: &str,
) -> Result<BoaValue, BoaError> {
    let value = construct_dom_exception(ctx, name, message)?;
    promise_reject(ctx, value)
}

/// `JSON.parse(text)` via the context's `JSON` global (M170):
/// shared by `Response.json()` / `Request.json()`. A parse
/// failure returns the `SyntaxError` as a `BoaError` (via
/// `from_opaque`, so the caller's `promise_reject` carries
/// the real JS error object).
pub(crate) fn parse_json_bytes(ctx: &mut Context, bytes: &[u8]) -> Result<BoaValue, BoaError> {
    let text = String::from_utf8_lossy(bytes).into_owned();
    let json = ctx.global_object().get(js_string!("JSON"), ctx)?;
    let Some(json_obj) = json.as_object() else {
        return Err(type_error("JSON is not available"));
    };
    let parse = json_obj.get(js_string!("parse"), ctx)?;
    let Some(parse_fn) = parse.as_object().and_then(JsFunction::from_object) else {
        return Err(type_error("JSON.parse is not available"));
    };
    match parse_fn.call(&BoaValue::from(json_obj), &[js_str(&text)], ctx) {
        Ok(value) => Ok(value),
        Err(err) => Err(BoaError::from_opaque(err.into_opaque(ctx)?)),
    }
}

/// `JSON.stringify(value)` via the context's `JSON` global
/// (M170): shared by `Response.json(data, init)`. A circular
/// input throws the `TypeError` from `JSON.stringify` (the
/// caller propagates it). `undefined` / functions stringify
/// to the JS value `undefined`, which stringifies here to the
/// text `"undefined"` — the same body Chrome produces for
/// `Response.json(undefined)`.
pub(crate) fn stringify_json_value(
    ctx: &mut Context,
    value: &BoaValue,
) -> Result<String, BoaError> {
    let json = ctx.global_object().get(js_string!("JSON"), ctx)?;
    let Some(json_obj) = json.as_object() else {
        return Err(type_error("JSON is not available"));
    };
    let stringify = json_obj.get(js_string!("stringify"), ctx)?;
    let Some(stringify_fn) = stringify
        .as_object()
        .and_then(JsFunction::from_object)
    else {
        return Err(type_error("JSON.stringify is not available"));
    };
    match stringify_fn.call(&BoaValue::from(json_obj), &[value.clone()], ctx) {
        Ok(v) => Ok(v.to_string(ctx)?.to_std_string_lossy()),
        Err(err) => Err(BoaError::from_opaque(err.into_opaque(ctx)?)),
    }
}

/// Read `init.headers` into pairs. A missing / non-object
/// `headers` is empty, not an error. M166: a `Headers` instance
/// is downcast FIRST and its list copied verbatim — a Headers
/// object has no own string-keyed properties, so the
/// plain-object path below would read zero headers from it.
fn read_init_headers(
    init: Option<&JsObject>,
    ctx: &mut Context,
) -> Result<Vec<(String, String)>, BoaError> {
    let mut headers = Vec::new();
    let Some(obj) = init else {
        return Ok(headers);
    };
    if let Some(data) = obj.downcast_ref::<HeadersData>() {
        return Ok(data.headers.clone());
    }
    for key in obj.own_property_keys(ctx)? {
        let PropertyKey::String(name) = key else {
            continue;
        };
        let value = obj.get(name.clone(), ctx)?;
        let value_str = value.to_string(ctx)?.to_std_string_lossy();
        headers.push((name.to_std_string_lossy(), value_str));
    }
    Ok(headers)
}

/// The `fetch(input, init?)` binding. Same-origin GET/POST
/// (M8 GET, M65 POST with a string body, M83 non-string bodies)
/// plus, since M138, CORS Tier 1 for `fetch()`: `mode` +
/// `credentials` are parsed, any method is accepted, and
/// cross-origin requests in `mode: 'cors'` (the default) go
/// through Origin + preflight (+ cache) + the §4.10 CORS check
/// + response-header filtering. `mode: 'same-origin'` keeps
/// the OLD behavior exactly (cross-origin rejects with the old
/// message); `no-cors` / `navigate` reject honestly (opaque
/// responses are Tier 3). Unsupported-body, unresolvable-URL
/// and missing-hook calls all reject with a `TypeError`.
/// The host hook runs synchronously (blocking the engine —
/// documented); without a signal the returned promise is
/// settled before `fetch()` returns, and `.then` / `await`
/// reactions run on `drain_jobs` like any other microtask. With
/// an `init.signal` the promise settles through a delivery job
/// that re-checks the signal first (M83 §2.4).
/// M201 H9: SRI integrity verification for fetch(). Parses
/// whitespace-separated `sha256|sha384|sha512-<base64>` tokens
/// (options after `?` ignored); strongest algorithm present
/// wins per SRI spec. Empty metadata passes; metadata with no
/// recognized algorithm fails closed.
fn verify_integrity(metadata: &str, body: &[u8]) -> bool {
    use sha2::Digest as _;
    let mut best: Option<(u8, Vec<String>)> = None;
    for token in metadata.split_whitespace() {
        let token = token.split('?').next().unwrap_or("");
        let Some((algo, hash)) = token.split_once('-') else { continue };
        let strength = match algo.to_ascii_lowercase().as_str() {
            "sha256" => 1,
            "sha384" => 2,
            "sha512" => 3,
            _ => continue,
        };
        match &mut best {
            Some((s, hashes)) if *s == strength => hashes.push(hash.to_string()),
            Some((s, _)) if *s > strength => {}
            _ => best = Some((strength, vec![hash.to_string()])),
        }
    }
    if metadata.trim().is_empty() {
        return true;
    }
    let Some((strength, hashes)) = best else { return false };
    let digest: Vec<u8> = match strength {
        1 => sha2::Sha256::digest(body).to_vec(),
        2 => sha2::Sha384::digest(body).to_vec(),
        _ => sha2::Sha512::digest(body).to_vec(),
    };
    let encoded = crate::file_reader_bindings::base64_encode(&digest);
    hashes.iter().any(|h| h == &encoded)
}


/// M208 (A200-H11): one in-flight async `fetch()` / XHR
/// request of this realm, registered by `fetch_binding` /
/// the XHR `send()` when the host's async hook accepted the
/// request, and polled by `poll_async_fetch` from
/// `BoaRuntime::tick` (the `poll_ws_inbound` shape). The
/// completion order is arrival order (spec). Dropping an
/// entry (abort / XHR generation bump) drops the receiver:
/// the host thread finishes into the void, bounded by its
/// transport timeout — the promise / XHR stops waiting
/// immediately, the socket is not cancelled (honest limit).
pub(crate) enum PendingAsync {
    Fetch {
        /// Deferred-promise resolver id (`deferred_promise`).
        id: u64,
        rx: std::sync::mpsc::Receiver<Result<FetchResult, String>>,
        signal: Option<Rc<RefCell<crate::abort_bindings::AbortSignalState>>>,
        integrity: String,
        /// `Some((origin, credentials_include))` when the
        /// §4.10 CORS check applies (cross-origin `cors`).
        cors: Option<(String, bool)>,
        tainting: ResponseTainting,
        /// Keepalive quota bytes held until settlement.
        keepalive_bytes: usize,
    },
    Xhr {
        xhr_state: Rc<RefCell<crate::xhr_bindings::XhrState>>,
        generation: u64,
        rx: std::sync::mpsc::Receiver<Result<FetchResult, String>>,
        /// `Some((origin, with_credentials))` when the CORS
        /// check + header filter apply (cross-origin XHR).
        cors: Option<(String, bool)>,
    },
}

/// Register one pending async request on this realm.
pub(crate) fn register_pending_async(state: &Rc<RefCell<HostState>>, entry: PendingAsync) {
    state.borrow_mut().pending_async.push(entry);
}

/// Release keepalive quota bytes held by a settled/aborted
/// async fetch (the sync path releases around the hook call).
fn release_keepalive(state: &Rc<RefCell<HostState>>, bytes: usize) {
    if bytes > 0 {
        let state_ref = state.borrow();
        let mut shared = state_ref.shared.borrow_mut();
        shared.keepalive_inflight_bytes =
            shared.keepalive_inflight_bytes.saturating_sub(bytes);
    }
}

/// Settle a deferred fetch promise from a transformed
/// outcome (shared by the sync signal job and the async
/// poll): `Ok` builds the `Response`, `Err` rejects with a
/// `TypeError` carrying the message.
fn settle_deferred_fetch(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    id: u64,
    outcome: Result<FetchResult, String>,
    tainting: ResponseTainting,
) {
    match outcome {
        Ok(result) => match make_response(&result, ctx, state, tainting) {
            Ok(response) => resolve_deferred(ctx, state, id, BoaValue::from(response)),
            Err(err) => {
                let reason = err.into_opaque(ctx).unwrap_or(BoaValue::undefined());
                reject_deferred(ctx, state, id, reason);
            }
        },
        Err(message) => {
            let err =
                BoaError::from_native(JsNativeError::typ().with_message(message));
            let reason = err.into_opaque(ctx).unwrap_or(BoaValue::undefined());
            reject_deferred(ctx, state, id, reason);
        }
    }
}

/// Poll this realm's pending async fetch/XHR requests
/// (called from `BoaRuntime::tick`, next to the WS poll).
/// Never blocks: `try_recv` only. An aborted fetch signal
/// rejects immediately with the signal's reason; an XHR
/// whose generation moved on (`open()` / `abort()`) is
/// dropped silently — the abort arm already fired its
/// events. A disconnected channel (host thread died without
/// sending) settles as a network error, never a hang.
pub(crate) fn poll_async_fetch(ctx: &mut Context, state: &Rc<RefCell<HostState>>) {
    let pending = std::mem::take(&mut state.borrow_mut().pending_async);
    if pending.is_empty() {
        return;
    }
    let mut still: Vec<PendingAsync> = Vec::new();
    for entry in pending {
        match entry {
            PendingAsync::Fetch {
                id,
                rx,
                signal,
                integrity,
                cors,
                tainting,
                keepalive_bytes,
            } => {
                if let Some(signal_state) = &signal {
                    if signal_state.borrow().aborted {
                        release_keepalive(state, keepalive_bytes);
                        let reason =
                            crate::abort_bindings::signal_reason(ctx, state, signal_state);
                        reject_deferred(ctx, state, id, reason);
                        continue;
                    }
                }
                match rx.try_recv() {
                    Ok(outcome) => {
                        release_keepalive(state, keepalive_bytes);
                        // Same transform order as the sync
                        // path: integrity, then the §4.10
                        // CORS check (304/407 exempt).
                        let outcome = match outcome {
                            Ok(result) => {
                                if !verify_integrity(&integrity, &result.body) {
                                    Err("Failed to fetch: integrity check failed"
                                        .to_string())
                                } else if let Some((origin, include)) = &cors {
                                    if result.status != 304 && result.status != 407 {
                                        match crate::cors::cors_check(
                                            origin,
                                            *include,
                                            &result.headers,
                                        ) {
                                            Ok(()) => Ok(result),
                                            Err(message) => Err(message),
                                        }
                                    } else {
                                        Ok(result)
                                    }
                                } else {
                                    Ok(result)
                                }
                            }
                            Err(message) => Err(message),
                        };
                        settle_deferred_fetch(ctx, state, id, outcome, tainting);
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        still.push(PendingAsync::Fetch {
                            id,
                            rx,
                            signal,
                            integrity,
                            cors,
                            tainting,
                            keepalive_bytes,
                        });
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        release_keepalive(state, keepalive_bytes);
                        settle_deferred_fetch(
                            ctx,
                            state,
                            id,
                            Err("Failed to fetch".to_string()),
                            tainting,
                        );
                    }
                }
            }
            PendingAsync::Xhr {
                xhr_state,
                generation,
                rx,
                cors,
            } => {
                if xhr_state.borrow().generation != generation {
                    continue;
                }
                match rx.try_recv() {
                    Ok(outcome) => {
                        let outcome = match (outcome, &cors) {
                            (Ok(result), Some((origin, with_credentials))) => {
                                match crate::cors::cors_check(
                                    origin,
                                    *with_credentials,
                                    &result.headers,
                                ) {
                                    Ok(()) => Ok(FetchResult {
                                        headers: crate::cors::filter_response_headers(
                                            &result.headers,
                                            *with_credentials,
                                        ),
                                        ..result
                                    }),
                                    Err(message) => Err(message),
                                }
                            }
                            (outcome, _) => outcome,
                        };
                        crate::xhr_bindings::schedule_xhr_delivery(
                            ctx,
                            state,
                            &xhr_state,
                            generation,
                            outcome,
                        );
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        still.push(PendingAsync::Xhr {
                            xhr_state,
                            generation,
                            rx,
                            cors,
                        });
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        crate::xhr_bindings::schedule_xhr_delivery(
                            ctx,
                            state,
                            &xhr_state,
                            generation,
                            Err("Failed to load".to_string()),
                        );
                    }
                }
            }
        }
    }
    if !still.is_empty() {
        // Entries registered while settling (a resolve
        // reaction cannot run here — reactions are jobs —
        // but keep registration order regardless).
        let mut rest = std::mem::take(&mut state.borrow_mut().pending_async);
        still.append(&mut rest);
        state.borrow_mut().pending_async = still;
    }
}

/// M270: URL + URLSearchParams for worker/SW realms.
pub(crate) fn install_url(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let proto = build_url_proto(ctx, state)?;
    store_in_refs(state, "__url_proto", BoaValue::from(proto), ctx);
    crate::url_search_params::install_url_search_params(ctx, state)?;
    let ctor = build_url_constructor(ctx, state)?;
    ctx.global_object()
        .set(js_string!("URL"), ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    Ok(())
}

pub(crate) fn install_fetch(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let global = ctx.global_object();
    set_method(&global, ctx, state, "fetch", 1, |_this, args, state, ctx| {
        fetch_binding(args, state, ctx)
    });
    Ok(())
}

fn fetch_binding(
    args: &[BoaValue],
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    // Input: a string, or a `URL` object (whose `href` is used).
    let Some(input) = args.first() else {
        return reject_type_error(ctx, "fetch requires a URL");
    };
    // M170: `fetch(Request)` — a `Request` object as input
    // runs the `Request` constructor steps over (input,
    // init) first (Fetch §4.1: the input request + `init`
    // produce the effective request), and the rest of this
    // function runs on that record. `init` overrides
    // field-by-field exactly as the constructor does
    // (method, headers REPLACE, body, signal, mode,
    // credentials, redirect). A construction failure
    // rejects (never throws synchronously), like every
    // other `fetch()` failure. `fetch(url, init)` below
    // is unchanged.
    let mut request_record: Option<crate::request_bindings::RequestData> = None;
    if let Some(req_obj) = input.as_object() {
        if req_obj
            .downcast_ref::<crate::request_bindings::RequestData>()
            .is_some()
        {
            let init_obj = args.get(1).and_then(|v| v.as_object());
            match crate::request_bindings::construct_request(input, init_obj.as_ref(), ctx, state) {
                Ok(req) => request_record = Some(req),
                Err(msg) => return reject_type_error(ctx, &msg),
            }
        }
    }
    let input_str = if let Some(req) = &request_record {
        req.url.clone()
    } else if let Some(obj) = input.as_object() {
        if let Some(data) = obj.downcast_ref::<UrlData>() {
            data.url.borrow().to_display()
        } else {
            input.to_string(ctx)?.to_std_string_lossy()
        }
    } else {
        input.to_string(ctx)?.to_std_string_lossy()
    };

    // `init`: `method` (default GET), `headers`, `body`,
    // `signal`, `mode` and `credentials` are read; every other
    // field is ignored (documented). M83: bodies may be strings,
    // `FormData`, `URLSearchParams`, `Blob`s, `ArrayBuffer`s and
    // views — anything else rejects instead of silently
    // stringifying to `"[object Object]"` (the M65 rule, kept).
    // M138: `mode` is `cors` (default), `same-origin`,
    // `no-cors` (M151 — Tier 3, opaque filtered response),
    // `navigate` (WebIDL enum — exact match, an unknown value
    // rejects); `credentials` is `same-origin` (default),
    // `include`, `omit`. M151: `redirect` is read ONLY for the
    // no-cors rule (Fetch §4.1 step 12 rule 5 — no-cors +
    // redirect mode not `follow` is a network error); every
    // other mode ignores it exactly as before.
    let mut method = "GET".to_string();
    let mut mode = "cors".to_string();
    let mut credentials = "same-origin".to_string();
    let mut redirect = "follow".to_string();
    let mut headers: Vec<(String, String)> = Vec::new();
    let mut body: Option<Vec<u8>> = None;
    let mut body_content_type: Option<String> = None;
    let mut signal: Option<Rc<RefCell<crate::abort_bindings::AbortSignalState>>> = None;
    let mut integrity = String::new();
    let mut keepalive = false;
    if let Some(req) = request_record {
        // The effective record from (input Request, init):
        // the constructor already validated method/mode/
        // GET+body and sanitized the headers through the
        // guard, and the headers already carry the body's
        // default `Content-Type` (appended at construction),
        // so `body_content_type` stays `None` and the
        // downstream strips / no-cors checks below are
        // no-ops for this path.
        method = req.method;
        mode = req.mode;
        credentials = req.credentials;
        redirect = req.redirect;
        headers = req.headers;
        body = req.body;
        signal = req.signal_state;
        integrity = req.integrity;
        keepalive = req.keepalive;
    } else if let Some(init) = args.get(1).and_then(|v| v.as_object()) {
        let m = init.get(js_string!("method"), ctx)?;
        if !m.is_undefined() && !m.is_null() {
            method = m
                .to_string(ctx)?
                .to_std_string_lossy()
                .to_ascii_uppercase();
        }
        let mo = init.get(js_string!("mode"), ctx)?;
        if !mo.is_undefined() && !mo.is_null() {
            let mode_str = mo.to_string(ctx)?.to_std_string_lossy();
            match mode_str.as_str() {
                // M151: `no-cors` is accepted now (Tier 3) —
                // the opaque arm below; `navigate` still
                // rejects honestly (no navigation fetch).
                "cors" | "same-origin" | "no-cors" => mode = mode_str,
                "navigate" => {
                    return reject_type_error(
                        ctx,
                        &format!("fetch() mode '{mode_str}' is not supported yet"),
                    )
                }
                _ => {
                    return reject_type_error(
                        ctx,
                        &format!("fetch() mode '{mode_str}' is not supported"),
                    )
                }
            }
        }
        let cr = init.get(js_string!("credentials"), ctx)?;
        if !cr.is_undefined() && !cr.is_null() {
            let cred_str = cr.to_string(ctx)?.to_std_string_lossy();
            match cred_str.as_str() {
                "same-origin" | "include" | "omit" => credentials = cred_str,
                _ => {
                    return reject_type_error(
                        ctx,
                        &format!("fetch() credentials '{cred_str}' is not supported"),
                    )
                }
            }
        }
        // M151: `redirect` is read only for the no-cors rule
        // below (Fetch §4.1 step 12 rule 5). Any other mode
        // ignores it, exactly as before — including an unknown
        // value, which is never validated outside no-cors.
        let rd = init.get(js_string!("redirect"), ctx)?;
        if !rd.is_undefined() && !rd.is_null() {
            redirect = rd.to_string(ctx)?.to_std_string_lossy();
        }
        headers = {
            let h = init.get(js_string!("headers"), ctx)?;
            match h.as_object() {
                Some(hobj) => read_init_headers(Some(&hobj), ctx)?,
                None => Vec::new(),
            }
        };
        let b = init.get(js_string!("body"), ctx)?;
        match crate::shared_body::extract_request_body(&b, ctx, state) {
            Ok(Some((bytes, content_type))) => {
                body = Some(bytes);
                body_content_type = content_type;
            }
            Ok(None) => {}
            Err(_) => {
                return reject_type_error(ctx, "fetch() body has an unsupported type");
            }
        }
        let s = init.get(js_string!("signal"), ctx)?;
        if !s.is_undefined() && !s.is_null() {
            match crate::abort_bindings::signal_state_of(&s) {
                Some(signal_state) => signal = Some(signal_state),
                None => {
                    return reject_type_error(ctx, "fetch() signal is not an AbortSignal");
                }
            }
        }
        let ig = init.get(js_string!("integrity"), ctx)?;
        if !ig.is_undefined() && !ig.is_null() {
            integrity = ig.to_string(ctx)?.to_std_string_lossy();
        }
        let ka = init.get(js_string!("keepalive"), ctx)?;
        if !ka.is_undefined() && !ka.is_null() {
            keepalive = ka.to_boolean();
        }
    }
    // M138: the GET/POST-only restriction is LIFTED — any method
    // is accepted (PUT/DELETE/PATCH/HEAD/OPTIONS included). A
    // body with GET/HEAD rejects (spec — one line, in the init
    // path). Forbidden request-headers are stripped silently
    // (spec §2.2.2 — the header is dropped, not an error) before
    // the default content-type is applied, so the preflight
    // decision below sees the final headers.
    if body.is_some() && (method == "GET" || method == "HEAD") {
        return reject_type_error(ctx, "fetch() GET/HEAD requests cannot have a body");
    }
    // M201/M202 H9 keepalive: the spec's 64 KiB quota is
    // cumulative in-flight, enforced at dispatch below (held
    // until settlement on the M208 async path, around the
    // hook call on the sync fallback); this is the per-body
    // fast reject.
    if keepalive && body.as_ref().is_some_and(|b| b.len() > 64 * 1024) {
        return reject_type_error(ctx, "fetch() keepalive body exceeds 64 KiB quota");
    }
    // M151 (Tier 3, Fetch §5.4 step 32 + §4.1 step 12 rule
    // 5): `mode: 'no-cors'` restricts the method to
    // CORS-safelisted ones (otherwise a TypeError at
    // construction — this is the construction point, Veyra has
    // no `Request` constructor) and requires redirect mode
    // `"follow"` (otherwise a network error, surfaced here as
    // the same TypeError rejection).
    if mode == "no-cors" {
        if !crate::cors::is_cors_safelisted_method(&method) {
            return reject_type_error(
                ctx,
                "fetch() mode 'no-cors' only allows CORS-safelisted methods",
            );
        }
        if redirect != "follow" {
            return reject_type_error(
                ctx,
                "fetch() mode 'no-cors' requires redirect mode 'follow'",
            );
        }
    }
    crate::cors::strip_forbidden_headers(&mut headers);
    // A body with a default content-type gets it when the
    // caller did not supply one (a caller-supplied
    // `Content-Type` wins — spec; shared with XHR in
    // `crate::shared_body`).
    crate::shared_body::apply_default_content_type(
        &mut headers,
        body.as_deref(),
        body_content_type,
        "content-type",
    );
    // M151: the `request-no-cors` guard (Fetch §5.1/§5.4) —
    // non-safelisted headers are dropped silently. Runs after
    // the default content-type so the default `text/plain`
    // survives; a caller `Content-Type: application/json` is
    // dropped (the body is still sent).
    if mode == "no-cors" {
        crate::cors::strip_non_no_cors_safelisted_headers(&mut headers);
    }

    // Resolve against the document URL; without one only absolute
    // URLs work. (M170: the shared `resolve_request_url` —
    // `Request` / `Response.redirect` use the same base.)
    let doc_url = state.borrow().shared.borrow().document_url.clone();
    let resolved = resolve_request_url(&input_str, state);
    let Some(resolved) = resolved else {
        return reject_type_error(ctx, "Invalid URL");
    };

    // M198: `blob:` URLs resolve against the document's blob
    // registry, never the network hook / CORS path. GET/HEAD
    // only (Fetch blob rule); an unknown or revoked URL is a
    // network-error rejection, honestly.
    if resolved.scheme == "blob" {
        if let Some(signal_state) = &signal {
            if signal_state.borrow().aborted {
                let reason = crate::abort_bindings::signal_reason(ctx, state, signal_state);
                return promise_reject(ctx, reason);
            }
        }
        if method != "GET" && method != "HEAD" {
            return reject_type_error(ctx, "Failed to fetch");
        }
        let Some((bytes, type_)) =
            crate::blob_bindings::lookup_blob_url(state, &resolved.to_display())
        else {
            return reject_type_error(ctx, "Failed to fetch");
        };
        let mut headers = Vec::new();
        if !type_.is_empty() {
            headers.push(("content-type".to_string(), type_));
        }
        headers.push(("content-length".to_string(), bytes.len().to_string()));
        let result = FetchResult {
            status: 200,
            headers,
            body: if method == "HEAD" {
                Vec::new()
            } else {
                bytes.as_ref().clone()
            },
            final_url: resolved.to_display(),
            redirected: false,
        };
        if !verify_integrity(&integrity, &result.body) {
            return reject_type_error(ctx, "Failed to fetch: integrity check failed");
        }
        let response = make_response(&result, ctx, state, ResponseTainting::Basic)?;
        return promise_resolve(ctx, BoaValue::from(response));
    }

    // Same-origin (scheme + host + effective port) against the
    // document URL. No document URL means no origin to match, so
    // every fetch rejects — fail closed (all modes).
    let same_origin = match &doc_url {
        Some(doc) => parse_url(doc)
            .map(|d| {
                d.scheme == resolved.scheme
                    && d.host == resolved.host
                    && d.effective_port() == resolved.effective_port()
            })
            .unwrap_or(false),
        None => false,
    };
    let cross_origin = !same_origin;
    if doc_url.is_none() {
        return reject_type_error(ctx, "cross-origin fetch not supported");
    }
    // `mode: 'same-origin'` keeps the OLD behavior exactly:
    // cross-origin rejects with the OLD message.
    if cross_origin && mode == "same-origin" {
        return reject_type_error(ctx, "cross-origin fetch not supported");
    }
    // The serialized document origin (scheme + host + effective
    // port, no trailing slash, no path; the port is omitted when
    // it is the scheme default) — the `Origin` header value and
    // the CORS check's expected origin.
    let origin = match &doc_url {
        Some(doc) => parse_url(doc).ok().map(|d| d.serialize_origin()),
        None => None,
    };
    let Some(origin) = origin else {
        return reject_type_error(ctx, "cross-origin fetch not supported");
    };

    // M202: upgrade-insecure-requests rewrites http -> https
    // before the CSP check; block-all-mixed-content blocks
    // https-doc -> http outright (incl. loopback, which the
    // net-layer mixed rule exempts).
    let mut resolved = resolved;
    {
        let policy = state.borrow().shared.borrow().policy.clone();
        if policy.upgrade_insecure_requests() && resolved.scheme == "http" {
            if let Some(up) = veyra_core::upgraded_url(&resolved.to_display()) {
                if let Ok(parsed) = parse_url(&up) {
                    resolved = parsed;
                }
            }
        } else if policy.block_all_mixed_content()
            && doc_url.as_deref().is_some_and(|d| d.starts_with("https://"))
            && resolved.scheme == "http"
        {
            return reject_type_error(ctx, "Failed to fetch: blocked by Content Security Policy");
        }
    }
    // M201 H3: CSP connect-src.
    if let Some(doc) = &doc_url {
        let allowed = state
            .borrow()
            .shared
            .borrow()
            .policy
            .allows_url("connect-src", doc, &resolved.to_display());
        if !allowed {
            state
                .borrow()
                .shared
                .borrow_mut()
                .csp_reports
                .push(("connect-src".to_string(), resolved.to_display()));
            return reject_type_error(ctx, "Failed to fetch: blocked by Content Security Policy");
        }
    }
    // M270: service-worker fetch interception (page realm
    // only; the SW realm's own fetch goes to the network).
    {
        let shared = state.borrow().shared.clone();
        let (sw_store, sw_context, sw_client, sw_scope) = {
            let s = shared.borrow();
            (
                s.sw_store.clone(),
                s.sw_context.clone(),
                s.sw_client_id.clone(),
                s.sw_scope.clone(),
            )
        };
        if sw_scope.is_empty() {
            if let Some(store) = sw_store {
                if let Some(result) = crate::service_worker::intercept_fetch(
                    &store,
                    &sw_context,
                    &resolved.to_display(),
                    &method,
                    &headers,
                    body.as_deref(),
                    &mode,
                    &sw_client,
                    "",
                ) {
                    return match result {
                        Ok(fr) => {
                            let obj = build_response_object(
                                Some(fr.body),
                                fr.status,
                                None,
                                fr.final_url,
                                "basic",
                                fr.redirected,
                                fr.headers,
                                crate::headers::HeadersGuard::Immutable,
                                ctx,
                                state,
                            )?;
                            promise_resolve(ctx, BoaValue::from(obj))
                        }
                        Err(e) => reject_type_error(ctx, &e),
                    };
                }
            }
        }
    }
    if state.borrow().shared.borrow().offline.get()
        && (resolved.scheme == "http" || resolved.scheme == "https")
    {
        return reject_type_error(ctx, "Failed to fetch");
    }
    let Some(hook) = state.borrow().shared.borrow().fetch_hook.clone() else {
        return reject_type_error(ctx, "fetch is not available: no fetch hook installed");
    };
    // M138: CORS preflight (mode 'cors', cross-origin only). The
    // decision is made on the FINAL headers BEFORE `Origin` is
    // added — `Origin` is UA-set, never a CORS-unsafe
    // request-header. M151: the orchestration lives in
    // `crate::cors::maybe_preflight` (shared with XHR); this
    // call site only passes the final headers + the
    // per-document cache. `use-CORS-preflight` is never set
    // in Tier 1.
    let credentials_include = credentials == "include";
    // M140: the credentials mode for the MAIN hook call — the
    // parsed `init.credentials` string (already validated above;
    // anything else is `SameOrigin`, the default). The preflight
    // call below always passes `Omit`.
    let credentials_mode = match credentials.as_str() {
        "omit" => CredentialsMode::Omit,
        "include" => CredentialsMode::Include,
        _ => CredentialsMode::SameOrigin,
    };
    if cross_origin && mode == "cors" {
        let preflight = {
            let state_ref = state.borrow();
            let mut shared = state_ref.shared.borrow_mut();
            crate::cors::maybe_preflight(
                &hook,
                &mut shared.preflight_cache,
                &origin,
                &resolved.to_display(),
                &method,
                &headers,
                credentials_include,
                false,
            )
        };
        if let Err(message) = preflight {
            return reject_type_error(ctx, &message);
        }
    }
    // Send `Origin` on cross-origin requests (after the
    // forbidden-strip above, so a caller-set `Origin` never
    // survives — the engine's value always wins). Same-origin
    // requests do NOT get `Origin` in Tier 1 (follow-up, §5.3).
    if cross_origin {
        headers.push(("Origin".to_string(), origin.clone()));
    }

    // M83: `init.signal` — already-aborted rejects immediately
    // with the signal's reason. M208: on the async path a live
    // signal is re-checked at every tick poll and rejects the
    // moment it aborts (the host thread finishes into the
    // void); on the sync fallback settlement defers to a
    // delivery job that re-checks before resolving. The CORS
    // check applies to the result in BOTH paths.
    if let Some(signal_state) = &signal {
        if signal_state.borrow().aborted {
            let reason = crate::abort_bindings::signal_reason(ctx, state, signal_state);
            return promise_reject(ctx, reason);
        }
    }
    // M202 H9: cumulative keepalive quota (64 KiB in flight
    // per document). On the sync path it is held around the
    // hook call; on the async path (M208) until settlement
    // or abort — never released at `fetch()` return.
    let keepalive_bytes = if keepalive {
        body.as_ref().map_or(0, |b| b.len())
    } else {
        0
    };
    if keepalive_bytes > 0 {
        let state_ref = state.borrow();
        let mut shared = state_ref.shared.borrow_mut();
        if shared.keepalive_inflight_bytes + keepalive_bytes > 64 * 1024 {
            return reject_type_error(ctx, "fetch() keepalive body exceeds 64 KiB quota");
        }
        shared.keepalive_inflight_bytes += keepalive_bytes;
    }
    // `Response.type` + header filtering ride along to
    // `make_response` (both paths): `Cors(include)` =
    // cross-origin `mode: 'cors'` response (`type` is
    // `'cors'`, headers filtered); `Opaque` = cross-origin
    // `mode: 'no-cors'` (Fetch §2.2.6 — status 0, no
    // headers, no body, no URL); `Basic` = same-origin
    // (`type` is `'basic'`, unfiltered). A same-origin
    // `no-cors` fetch is `Basic` too (Fetch §4.1 step 12
    // rule 1 — the trap: same-origin no-cors keeps its body
    // and headers).
    let cors_info = if cross_origin && mode == "no-cors" {
        ResponseTainting::Opaque
    } else if cross_origin && mode == "cors" {
        ResponseTainting::Cors(credentials_include)
    } else {
        ResponseTainting::Basic
    };
    // M208 (A200-H11): async dispatch. When the host's async
    // hook accepts the request, `fetch()` returns a pending
    // promise immediately and `poll_async_fetch` (tick)
    // settles it on arrival / abort. A `None` return (host
    // cannot fork, queue full) falls through to the
    // synchronous hook below, byte-for-byte the pre-M208
    // path. Honest remainder: the CORS preflight above still
    // runs synchronously through the sync hook.
    let async_hook = state.borrow().shared.borrow().async_fetch_hook.clone();
    if let Some(async_hook) = async_hook {
        let request = AsyncFetchRequest {
            url: resolved.to_display(),
            method: method.clone(),
            headers: headers.clone(),
            body: body.clone(),
            credentials: credentials_mode,
        };
        if let Some(rx) = async_hook(request) {
            let (promise, id) = match deferred_promise(ctx, state) {
                Ok(pair) => pair,
                Err(err) => {
                    release_keepalive(state, keepalive_bytes);
                    return Err(err);
                }
            };
            register_pending_async(
                state,
                PendingAsync::Fetch {
                    id,
                    rx,
                    signal,
                    integrity,
                    cors: if cross_origin && mode == "cors" {
                        Some((origin.clone(), credentials_include))
                    } else {
                        None
                    },
                    tainting: cors_info,
                    keepalive_bytes,
                },
            );
            return Ok(promise);
        }
    }
    let outcome: Result<FetchResult, String> = hook(
        &resolved.to_display(),
        &method,
        &headers,
        body.as_deref(),
        credentials_mode,
    );
    if keepalive_bytes > 0 {
        let state_ref = state.borrow();
        let mut shared = state_ref.shared.borrow_mut();
        shared.keepalive_inflight_bytes =
            shared.keepalive_inflight_bytes.saturating_sub(keepalive_bytes);
    }
    let outcome = match outcome {
        Ok(result) => {
            if !verify_integrity(&integrity, &result.body) {
                return reject_type_error(ctx, "Failed to fetch: integrity check failed");
            }
            // The CORS check (§4.10) runs on the FINAL response's
            // headers, for cross-origin `mode: 'cors'` requests
            // only. A 304/407 response is EXEMPT (spec §4.4).
            if cross_origin && mode == "cors" && result.status != 304 && result.status != 407 {
                match crate::cors::cors_check(&origin, credentials_include, &result.headers) {
                    Ok(()) => Ok(result),
                    Err(message) => Err(message),
                }
            } else {
                Ok(result)
            }
        }
        Err(message) => Err(message),
    };
    match signal {
        Some(signal_state) => {
            let (promise, id) = deferred_promise(ctx, state)?;
            let state2 = state.clone();
            let realm = ctx.realm().clone();
            ctx.enqueue_job(
                boa_engine::job::GenericJob::new(
                    move |ctx: &mut Context| {
                        if signal_state.borrow().aborted {
                            let reason = crate::abort_bindings::signal_reason(
                                ctx,
                                &state2,
                                &signal_state,
                            );
                            reject_deferred(ctx, &state2, id, reason);
                        } else {
                            settle_deferred_fetch(ctx, &state2, id, outcome, cors_info);
                        }
                        state2.borrow_mut().host_jobs_run += 1;
                        Ok(BoaValue::undefined())
                    },
                    realm,
                )
                .into(),
            );
            return Ok(promise);
        }
        None => {}
    }
    match outcome {
        Ok(result) => {
            let response = make_response(&result, ctx, state, cors_info)?;
            promise_resolve(ctx, BoaValue::from(response))
        }
        Err(message) => reject_type_error(ctx, &message),
    }
}

// ---------------------------------------------------------------------------
// console / location / timers
// ---------------------------------------------------------------------------

/// Format console arguments the way browsers do: each argument
/// stringified, joined with a single space.
fn format_console_args(args: &[BoaValue], ctx: &mut Context) -> Result<String, BoaError> {
    let mut parts: Vec<String> = Vec::with_capacity(args.len());
    for arg in args {
        parts.push(arg.to_string(ctx)?.to_std_string_lossy());
    }
    Ok(parts.join(" "))
}

pub(crate) fn build_console(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let mut init = ObjectInitializer::new(ctx);
    for (name, level) in [
        ("log", ConsoleLevel::Log),
        ("info", ConsoleLevel::Info),
        ("warn", ConsoleLevel::Warn),
        ("error", ConsoleLevel::Error),
        // M161: `console.debug` — a real level (see
        // `ConsoleLevel::Debug`): Playwright's `setContent`
        // tags its evaluate with `console.debug(tag)` and
        // only honors the tag on a `"debug"` console message.
        ("debug", ConsoleLevel::Debug),
    ] {
        let native = make_native(state, move |_this, args, state, ctx| {
            let message = format_console_args(args, ctx)?;
            // M203 A200-H8: cap one burst's staging — a
            // console loop in a single task drops entries
            // beyond the cap instead of growing unbounded
            // before the drain. (The drain caps retention
            // across tasks; see `drain_staging`.)
            let mut borrowed = state.borrow_mut();
            if borrowed.console_staging.len() < crate::runtime::MAX_CONSOLE_ENTRIES {
                borrowed.console_staging.push(ConsoleEntry {
                    level,
                    message,
                });
            }
            Ok(BoaValue::undefined())
        });
        init.function(native, js_string!(name), 0);
    }
    // M204 H15: console.time/timeEnd/timeLog — real timers
    // producing a console entry "label: X.XXXms".
    for name in ["time", "timeEnd", "timeLog"] {
        let native = make_native(state, move |_this, args, state, ctx| {
            let label = match args.first() {
                Some(v) if !v.is_undefined() => v.to_string(ctx)?.to_std_string_escaped(),
                _ => "default".to_string(),
            };
            let mut borrowed = state.borrow_mut();
            match name {
                "time" => { borrowed.console_timers.entry(label).or_insert_with(std::time::Instant::now); }
                _ => {
                    let start = if name == "timeEnd" { borrowed.console_timers.remove(&label) }
                        else { borrowed.console_timers.get(&label).copied() };
                    if let Some(t) = start {
                        let ms = t.elapsed().as_secs_f64() * 1000.0;
                        if borrowed.console_staging.len() < crate::runtime::MAX_CONSOLE_ENTRIES {
                            borrowed.console_staging.push(ConsoleEntry {
                                level: ConsoleLevel::Log,
                                message: format!("{label}: {ms:.3}ms"),
                            });
                        }
                    }
                }
            }
            Ok(BoaValue::undefined())
        });
        init.function(native, js_string!(name), 0);
    }
    let console = init.build();
    // M234: console batch (trace/dir/table/group/count/
    // assert/clear) — shared by window and worker consoles.
    crate::navigator_window_bindings::augment_console(&console, ctx, state);
    Ok(console)
}

/// M100: the document URL as a parsed `VeyraUrl` for the
/// `window.location` getters. `document_url` is always
/// engine-minted (the href form, fragment included), so a
/// parse failure is impossible in practice — the
/// `about:blank` fallback only keeps the getters total.
fn location_url(state: &Rc<RefCell<HostState>>) -> VeyraUrl {
    state
        .borrow()
        .shared.borrow()
        .document_url
        .as_deref()
        .and_then(|u| parse_url(u).ok())
        .unwrap_or_else(|| parse_url("about:blank").expect("about:blank parses"))
}

/// Shared `Location`-object navigation for the `href` setter
/// (M125), `assign()` and `replace()` (M174): resolve against
/// the document URL; an unparseable value throws `SyntaxError`
/// (live HTML Standard §7.2.4 step 3); `javascript:` never
/// queues (the engine has no `javascript:` execution path);
/// otherwise queue a `NavigateAction` for the engine drain —
/// never navigate inline from a binding. `replace` marks a
/// `replace()` navigation (no new history entry, the current
/// entry is replaced).
fn location_navigate(
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
    raw: &str,
    replace: bool,
) -> Result<(), BoaError> {
    let url = match resolve_url_input(raw, None, state) {
        Some(u) => u,
        None => {
            return Err(throw_named(
                ctx,
                "SyntaxError",
                &format!("failed to parse URL from {raw:?}"),
            ));
        }
    };
    if url.scheme == "javascript" {
        return Ok(());
    }
    crate::form::queue_navigate(
        state,
        NavigateAction {
            url: url.to_href(),
            replace,
            target: None,
            referrer_policy: None,
            window_id: None,
            noopener: false,
        },
    );
    Ok(())
}

/// `window.location` (M8: `href` only — M99 proved that gap
/// stalls React Router; M100 adds the full surface). Every
/// getter derives from `document_url` via the URL parser, so
/// a pushState / traversal / fragment-only click that updates
/// `document_url` is visible here immediately. `href` keeps
/// returning `document_url` as-is (now the href form, fragment
/// included). `href` gained its setter in M125 and `hash` in
/// M174; `assign` / `replace` / `reload` are methods (M174).
/// The other accessors stay getter-only: assigning them is a
/// navigation and belongs to a later item.
/// M241: serialized origins of this realm's ancestor frames,
/// parent first, top last; empty for the top window. Opaque
/// ancestor origins serialize as "null" (spec).
fn ancestor_origins(state: &Rc<RefCell<HostState>>) -> Vec<String> {
    let shared = state.borrow().shared.clone();
    let shared = shared.borrow();
    let Some(mut frame_id) = shared.frame_id else {
        return Vec::new();
    };
    let Some(registry) = shared.frames.clone() else {
        return Vec::new();
    };
    let registry = registry.borrow();
    let mut origins = Vec::new();
    loop {
        let parent = registry.parent_of(frame_id);
        let url = registry
            .resolve(parent)
            .map(|(_, _, url)| url)
            .unwrap_or_default();
        let origin = parse_url(&url)
            .ok()
            .filter(|u| {
                matches!(u.scheme.as_str(), "http" | "https" | "ws" | "wss")
                    && !u.host.is_empty()
            })
            .map(|u| u.serialize_origin())
            .unwrap_or_else(|| "null".to_string());
        origins.push(origin);
        if parent == 0 {
            break;
        }
        frame_id = parent;
    }
    origins
}

fn build_location(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    // Build the getters first: `ObjectInitializer::new(ctx)`
    // borrows `ctx` mutably for the initializer's lifetime.
    let get_href = native_fn(ctx, "get href", 0, state, |_this, _args, state, _ctx| {
        let href = state
            .borrow()
            .shared.borrow()
            .document_url
            .clone()
            .unwrap_or_else(|| "about:blank".to_string());
        Ok(js_str(&href))
    });
    // `hash`: the fragment with a leading '#', `""` when absent
    // (an empty fragment serializes as `""` here — the `#` only
    // shows in `href`).
    let get_hash = native_fn(ctx, "get hash", 0, state, |_this, _args, state, _ctx| {
        let url = location_url(state);
        Ok(js_str(&match url.fragment.as_ref() {
            Some(f) if !f.is_empty() => format!("#{f}"),
            _ => String::new(),
        }))
    });
    let get_pathname =
        native_fn(ctx, "get pathname", 0, state, |_this, _args, state, _ctx| {
            Ok(js_str(&location_url(state).path))
        });
    // `search`: the query with a leading '?', `""` when absent.
    let get_search = native_fn(ctx, "get search", 0, state, |_this, _args, state, _ctx| {
        let url = location_url(state);
        Ok(js_str(&match url.query.as_ref() {
            Some(q) => format!("?{q}"),
            None => String::new(),
        }))
    });
    // `protocol`: the scheme with a trailing ':'.
    let get_protocol =
        native_fn(ctx, "get protocol", 0, state, |_this, _args, state, _ctx| {
            Ok(js_str(&format!("{}:", location_url(state).scheme)))
        });
    // `host`: host + `:port` when the port is explicit and
    // non-default (same shape as `URL.prototype.host`).
    let get_host = native_fn(ctx, "get host", 0, state, |_this, _args, state, _ctx| {
        let url = location_url(state);
        let host = match url.port {
            Some(p) if Some(p) != url.default_port() => format!("{}:{p}", url.host),
            _ => url.host.clone(),
        };
        Ok(js_str(&host))
    });
    let get_hostname =
        native_fn(ctx, "get hostname", 0, state, |_this, _args, state, _ctx| {
            Ok(js_str(&location_url(state).host))
        });
    // `port`: the explicit non-default port, `""` otherwise.
    let get_port = native_fn(ctx, "get port", 0, state, |_this, _args, state, _ctx| {
        let url = location_url(state);
        let port = match url.port {
            Some(p) if Some(p) != url.default_port() => p.to_string(),
            _ => String::new(),
        };
        Ok(js_str(&port))
    });
    // `origin`: the serialized origin for http(s) (explicit
    // non-default port included); `"null"` for opaque origins
    // (`about:blank`, `data:`, ...), per WHATWG.
    let get_origin = native_fn(ctx, "get origin", 0, state, |_this, _args, state, _ctx| {
        let url = location_url(state);
        let origin = match url.scheme.as_str() {
            "http" | "https" => {
                let mut out = format!("{}://{}", url.scheme, url.host);
                if let Some(p) = url.port {
                    if Some(p) != url.default_port() {
                        out.push_str(&format!(":{p}"));
                    }
                }
                out
            }
            _ => "null".to_string(),
        };
        Ok(js_str(&origin))
    });
    // M125: `location.href = <url>` navigates (HTML §7.2.4 `href`
    // setter steps = `Location`-object navigate, i.e. `assign()`:
    // push, not replace). Resolve against the document URL; an
    // unparseable value throws `SyntaxError` (live-standard step
    // 3 — this OVERTURNS the plan's no-op pin, see eval §2.5).
    // `javascript:` never queues: the engine has no `javascript:`
    // execution path (spec §7.4.2.3.2 would execute it — recorded
    // deviation, eval §2.5). Never navigate inline from a
    // binding: queue only; the engine drain (`after_js_for`)
    // navigates, fragment-only via `apply_fragment_only` (M104).
    let set_href = native_fn(ctx, "set href", 1, state, |_this, args, state, ctx| {
        let raw = arg_string(args, 0, ctx)?;
        location_navigate(state, ctx, &raw, false)?;
        Ok(BoaValue::undefined())
    });
    // M174: `location.hash = <value>` (HTML §7.2.4 `hash`
    // setter): strip a single leading `#`, parse the rest in
    // fragment state against a copy of the current URL
    // (`encode_fragment` percent-encodes it, so `"a b"`
    // becomes `"a%20b"`), and queue a `NavigateAction` for the
    // drain (fragment-only via `apply_fragment_only`: push +
    // carry `history.state` + `hashchange`). Spec step 8
    // bailout: when the parsed fragment equals the current
    // fragment, return without queuing anything (no push, no
    // `hashchange`) — this bailout is specific to the hash
    // setter and does NOT apply to `href` / `assign`. Empty
    // string is NOT special-cased: it removes the fragment
    // and navigates (fires `hashchange`).
    let set_hash = native_fn(ctx, "set hash", 1, state, |_this, args, state, ctx| {
        let raw = arg_string(args, 0, ctx)?;
        let input = raw.strip_prefix('#').unwrap_or(&raw);
        let current = location_url(state);
        let this_fragment = current.fragment.clone().unwrap_or_default();
        let new_fragment = encode_fragment(input);
        if new_fragment == this_fragment {
            return Ok(BoaValue::undefined());
        }
        let target = if new_fragment.is_empty() {
            current.to_display()
        } else {
            format!("{}#{new_fragment}", current.to_display())
        };
        crate::form::queue_navigate(
            state,
            NavigateAction {
                url: target,
                replace: false,
                target: None,
                referrer_policy: None,
                window_id: None,
                noopener: false,
            },
        );
        Ok(BoaValue::undefined())
    });
    // M241: `location.ancestorOrigins` — DOMStringList of
    // ancestor origins, parent first (empty at top level),
    // computed live from the frame registry.
    let get_ancestor_origins = native_fn(
        ctx,
        "get ancestorOrigins",
        0,
        state,
        |_this, _args, state, ctx| {
            let origins = ancestor_origins(state);
            let list = ObjectInitializer::new(ctx).build();
            set_to_string_tag(&list, "DOMStringList", ctx);
            for (i, origin) in origins.iter().enumerate() {
                let _ = list.set(
                    JsString::from(i.to_string()),
                    js_str(origin),
                    false,
                    ctx,
                );
            }
            let len = origins.len();
            let get_len = native_fn(ctx, "get length", 0, state, move |_t, _a, _s, _c| {
                Ok(BoaValue::from(len as f64))
            });
            let _ = define_accessor(&list, "length", Some(get_len), None, ctx);
            let items = origins.clone();
            set_method(&list, ctx, state, "item", 1, move |_t, args, _s, ctx| {
                let n = args
                    .first()
                    .and_then(|v| v.to_number(ctx).ok())
                    .unwrap_or(f64::NAN);
                if !n.is_finite() || n < 0.0 {
                    return Ok(BoaValue::null());
                }
                match items.get(n.trunc() as usize) {
                    Some(origin) => Ok(js_str(origin)),
                    None => Ok(BoaValue::null()),
                }
            });
            let items = origins;
            set_method(&list, ctx, state, "contains", 1, move |_t, args, _s, ctx| {
                let needle = arg_string(args, 0, ctx)?;
                Ok(js_bool(items.iter().any(|o| o == &needle)))
            });
            Ok(BoaValue::from(list))
        },
    );
    let mut init = ObjectInitializer::new(ctx);
    // The other seven accessors stay getter-only: assigning a
    // Location property is a navigation and belongs to a later
    // item. In sloppy mode the assignment is silently ignored;
    // in strict mode it throws a TypeError. (`href` gained its
    // setter in M125, `hash` in M174.)
    let attrs = Attribute::ENUMERABLE | Attribute::CONFIGURABLE;
    init.accessor(js_string!("href"), Some(get_href), Some(set_href), attrs);
    init.accessor(js_string!("hash"), Some(get_hash), Some(set_hash), attrs);
    init.accessor(js_string!("pathname"), Some(get_pathname), None, attrs);
    init.accessor(js_string!("search"), Some(get_search), None, attrs);
    init.accessor(js_string!("protocol"), Some(get_protocol), None, attrs);
    init.accessor(js_string!("host"), Some(get_host), None, attrs);
    init.accessor(js_string!("hostname"), Some(get_hostname), None, attrs);
    init.accessor(js_string!("port"), Some(get_port), None, attrs);
    init.accessor(js_string!("origin"), Some(get_origin), None, attrs);
    init.accessor(
        js_string!("ancestorOrigins"),
        Some(get_ancestor_origins),
        None,
        attrs,
    );
    let location = init.build();
    // M174: `assign(url)` is the `href` setter as a method
    // (push navigation); `replace(url)` navigates with
    // REPLACEMENT (no new history entry); `reload()` re-runs
    // the current document via the engine reload path (the CDP
    // `Page.reload` path) — queue only, the drain reloads.
    // `reload` takes no arguments in the modern IDL; extra
    // arguments are ignored per WebIDL (`reload(true)` is
    // `reload()`).
    set_method(&location, ctx, state, "assign", 1, |_this, args, state, ctx| {
        let raw = arg_string(args, 0, ctx)?;
        location_navigate(state, ctx, &raw, false)?;
        Ok(BoaValue::undefined())
    });
    set_method(&location, ctx, state, "replace", 1, |_this, args, state, ctx| {
        let raw = arg_string(args, 0, ctx)?;
        location_navigate(state, ctx, &raw, true)?;
        Ok(BoaValue::undefined())
    });
    set_method(&location, ctx, state, "reload", 0, |_this, _args, state, _ctx| {
        crate::form::queue_reload(state);
        Ok(BoaValue::undefined())
    });
    Ok(location)
}

/// Queue one deferred history action (M203 A200-H7/H8):
/// traversals never coalesce (each fires its own
/// popstate); the pending
/// queue is capped — beyond the cap the call throws
/// `SecurityError` (Chrome throttles `pushState` the same
/// way) instead of queueing unbounded cloned states.
fn queue_history_action(
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
    action: HistoryAction,
) -> Result<(), BoaError> {
    let shared = state.borrow().shared.clone();
    let shared = shared.borrow();
    let mut queue = shared.history_actions.borrow_mut();
    // M203 adjudication (battery): traversals do NOT
    // coalesce — each back()/forward()/go() fires its own
    // popstate (two_back_calls_in_one_evaluate). The queue
    // cap below is the H7 bound.
    if queue.len() >= crate::runtime::MAX_PENDING_HISTORY_ACTIONS {
        return Err(throw_dom_exception(
            ctx,
            "SecurityError",
            "history: too many pending history actions in one task",
        ));
    }
    queue.push(action);
    Ok(())
}

/// `window.history` (M57): the full JS history API. `length`
/// and `state` read the engine-owned per-tab state (injected at
/// setup); `back` / `forward` / `go` / `pushState` /
/// `replaceState` NEVER navigate inline — they append a
/// `HistoryAction` to `HostState::history_actions`, which
/// `Engine::after_js_for` drains in call order after the script
/// task (the engine is mid-evaluation when JS runs, so an inline
/// traversal would re-enter the loader mid-script). Validation
/// that must throw synchronously (structured-clone failure,
/// cross-origin URL) happens HERE, at call time; the mutation
/// itself is deferred. `scrollRestoration` is a stored
/// attribute only (M88: scrolling exists now, but restoration
/// across navigations is still unimplemented — the attribute
/// is stored and read back, nothing more).
fn build_history(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let get_length = native_fn(ctx, "get length", 0, state, |_this, _args, state, _ctx| {
        Ok(BoaValue::from(state.borrow().shared.borrow().history_length.get() as f64))
    });
    let get_state = native_fn(ctx, "get state", 0, state, |_this, _args, state, ctx| {
        match state.borrow().shared.borrow().history_state.clone() {
            Some(value) => crate::indexed_db_bindings::idb_value_to_boa(&value, ctx),
            None => Ok(BoaValue::null()),
        }
    });
    let get_scroll = native_fn(
        ctx,
        "get scrollRestoration",
        0,
        state,
        |_this, _args, state, _ctx| {
            Ok(js_str(if state.borrow().shared.borrow().history_scroll_restoration_manual.get() {
                "manual"
            } else {
                "auto"
            }))
        },
    );
    let set_scroll = native_fn(
        ctx,
        "set scrollRestoration",
        1,
        state,
        |_this, args, state, ctx| {
            let value = match args.first() {
                Some(v) => v.to_string(ctx)?.to_std_string_lossy(),
                None => return Ok(BoaValue::undefined()),
            };
            // Invalid values are ignored (spec), not thrown.
            match value.as_str() {
                "auto" => state.borrow().shared.borrow().history_scroll_restoration_manual.set(false),
                "manual" => state.borrow().shared.borrow().history_scroll_restoration_manual.set(true),
                _ => {}
            }
            Ok(BoaValue::undefined())
        },
    );
    let mut init = ObjectInitializer::new(ctx);
    init.accessor(
        js_string!("length"),
        Some(get_length),
        None,
        Attribute::ENUMERABLE | Attribute::CONFIGURABLE,
    );
    init.accessor(
        js_string!("state"),
        Some(get_state),
        None,
        Attribute::ENUMERABLE | Attribute::CONFIGURABLE,
    );
    init.accessor(
        js_string!("scrollRestoration"),
        Some(get_scroll),
        Some(set_scroll),
        Attribute::ENUMERABLE | Attribute::CONFIGURABLE,
    );
    let history = init.build();
    set_method(&history, ctx, state, "back", 0, |_this, _args, state, ctx| {
        queue_history_action(state, ctx, HistoryAction::Traverse { delta: -1 })?;
        Ok(BoaValue::undefined())
    });
    set_method(&history, ctx, state, "forward", 0, |_this, _args, state, ctx| {
        queue_history_action(state, ctx, HistoryAction::Traverse { delta: 1 })?;
        Ok(BoaValue::undefined())
    });
    set_method(&history, ctx, state, "go", 1, |_this, args, state, ctx| {
        // `ToIntegerOrInfinity` (Tier 2, one line): `to_number`
        // coerces strings/objects like the spec; `NaN` → 0
        // (reload); fractions truncate toward zero; the saturating
        // `as i32` keeps out-of-range deltas as drain no-ops.
        let delta = match args.first() {
            Some(v) => v.to_number(ctx)?,
            None => 0.0,
        };
        queue_history_action(
            state,
            ctx,
            HistoryAction::Traverse { delta: delta.trunc() as i32 },
        )?;
        Ok(BoaValue::undefined())
    });
    set_method(
        &history,
        ctx,
        state,
        "pushState",
        3,
        |_this, args, state, ctx| {
            push_or_replace_state(args, state, ctx, true)
        },
    );
    set_method(
        &history,
        ctx,
        state,
        "replaceState",
        3,
        |_this, args, state, ctx| {
            push_or_replace_state(args, state, ctx, false)
        },
    );
    Ok(history)
}

/// Shared `pushState` / `replaceState` body (M57). The state is
/// structured-cloned NOW (a clone failure throws a
/// `DataCloneError` synchronously, like Chrome); the URL is
/// resolved + same-origin-checked NOW (a cross-origin URL throws
/// a `SecurityError` synchronously); only the engine-side
/// mutation itself is deferred to the `after_js_for` drain.
/// (M160: the JS-visible cells — `document_url`,
/// `history_length` / `history_index`, `history_state` — are
/// folded synchronously HERE, so a read in the same script
/// sees the new values, HTML §7.4.4; the drain overwrites
/// them with the engine's final values.)
fn push_or_replace_state(
    args: &[BoaValue],
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
    push: bool,
) -> Result<BoaValue, BoaError> {
    let method = if push { "pushState" } else { "replaceState" };
    let cloned = crate::indexed_db_bindings::clone_js_value(
        args.first().unwrap_or(&BoaValue::undefined()),
        ctx,
    )?;
    let url = resolve_history_url(args.get(2), state, ctx, method)?;
    // M160: the synchronous fold below needs the cloned state
    // and the resolved URL after they move into the action.
    let folded_state = cloned.clone();
    let folded_url = url.clone();
    let action = if push {
        HistoryAction::PushState { state: cloned, url }
    } else {
        HistoryAction::ReplaceState { state: cloned, url }
    };
    queue_history_action(state, ctx, action)?;
    // M160: fold the action into the JS-visible cells NOW.
    // `back()` / `forward()` / `go()` are NOT folded here:
    // traversal is async, so `history.length` after `back()`
    // in the same script correctly stays unchanged.
    {
        let shared = state.borrow().shared.clone();
        let (new_len, new_index) = {
            let s = shared.borrow();
            crate::runtime::fold_history_action(
                s.history_length.get(),
                s.history_index.get(),
                push,
            )
        };
        let mut s = shared.borrow_mut();
        s.history_length.set(new_len);
        s.history_index.set(new_index);
        s.history_state = Some(folded_state);
        if let Some(new_url) = folded_url {
            s.document_url = Some(new_url);
        }
    }
    Ok(BoaValue::undefined())
}

/// Resolve a `pushState` / `replaceState` URL argument against
/// the document URL and same-origin-check it (M57). `None` =
/// no URL argument (or `undefined` / `null`) — the entry keeps
/// the current URL, no check. The fragment is split off first:
/// `VeyraUrl::resolve` drops fragments, but `pushState` must
/// keep them in the entry URL (`#s` alone still creates an
/// entry). An opaque-origin document (`about:blank`, `data:`, …)
/// rejects ANY URL argument, like Chrome.
fn resolve_history_url(
    arg: Option<&BoaValue>,
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
    method: &str,
) -> Result<Option<String>, BoaError> {
    let Some(arg) = arg else { return Ok(None) };
    if arg.is_undefined() || arg.is_null() {
        return Ok(None);
    }
    let raw = arg.to_string(ctx)?.to_std_string_lossy();
    let doc_url = state
        .borrow()
        .shared.borrow()
        .document_url
        .clone()
        .unwrap_or_else(|| "about:blank".to_string());
    let (base_part, fragment) = match raw.split_once('#') {
        Some((before, after)) => (before, Some(after)),
        None => (raw.as_str(), None),
    };
    let base = parse_url(&doc_url).map_err(|_| {
        throw_dom_exception(ctx, "SecurityError", &format!("history.{method}: the document URL is not a valid URL"))
    })?;
    let resolved = base.resolve(base_part).map_err(|_| {
        throw_dom_exception(ctx, "SecurityError", &format!("history.{method}: the URL cannot be resolved"))
    })?;
    let resolved_display = resolved.to_display();
    // Opaque origins never match; non-http(s) resolved URLs have
    // no origin either. Both cases throw, like Chrome.
    let same_origin = match (origin_of(&doc_url), origin_of(&resolved_display)) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    };
    if !same_origin {
        return Err(throw_dom_exception(ctx, "SecurityError", &format!("history.{method}: the URL is not same-origin with the document")));
    }
    let mut out = resolved_display;
    if let Some(f) = fragment {
        out.push('#');
        out.push_str(f);
    }
    Ok(Some(out))
}

pub(crate) fn set_timer(
    kind: TimerKind,
    args: &[BoaValue],
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    // M202: string handler — CSP 'unsafe-eval' governs it.
    // Blocked: EvalError (Chrome) + violation report.
    // Allowed: compile through the realm Function constructor
    // (the intrinsic, untouched when eval is allowed).
    let callback = match args.first() {
        Some(v) if v.is_string() => {
            let code = v
                .as_string()
                .map(|s| s.to_std_string_lossy())
                .unwrap_or_default();
            let allowed = state
                .borrow()
                .shared
                .borrow()
                .policy
                .allows_eval();
            if !allowed {
                state
                    .borrow()
                    .shared
                    .borrow_mut()
                    .csp_reports
                    .push(("script-src".to_string(), "eval".to_string()));
                return Err(throw_named(
                    ctx,
                    "EvalError",
                    "Refused to evaluate a string as JavaScript because 'unsafe-eval' is not an allowed source of script in the following Content Security Policy directive",
                ));
            }
            let global = ctx.global_object();
            let ctor = global
                .get(js_string!("Function"), ctx)
                .ok()
                .and_then(|v| v.as_object())
                .and_then(JsFunction::from_object)
                .ok_or_else(|| type_error("Function constructor unavailable"))?;
            let compiled = ctor
                .call(
                    &BoaValue::undefined(),
                    &[js_str(&code)],
                    ctx,
                )
                .map_err(|e| e)?;
            compiled
                .as_object()
                .ok_or_else(|| type_error("string timer did not compile"))?
        }
        _ => {
            let Some(callback) = args.first().and_then(|v| v.as_object()) else {
                return Err(type_error(
                    "setTimeout/setInterval requires a function argument",
                ));
            };
            if JsFunction::from_object(callback.clone()).is_none() {
                return Err(type_error(
                    "setTimeout/setInterval requires a function argument",
                ));
            }
            callback
        }
    };
    // Delay in ms; NaN / negative clamp to 0, huge delays clamp to
    // 24 h (avoids `Instant + Duration` overflow on absurd values).
    let delay_ms = args
        .get(1)
        .and_then(|v| v.as_number())
        .unwrap_or(0.0)
        .clamp(0.0, 86_400_000.0);
    let delay = Duration::from_millis(delay_ms as u64);
    let ref_id = next_ref_id(state);
    store_in_refs(
        state,
        &format!("__cb_{ref_id}"),
        BoaValue::from(callback),
        ctx,
    );
    let mut borrowed = state.borrow_mut();
    let id = borrowed.next_timer_id;
    borrowed.next_timer_id += 1;
    let due = borrowed.now + delay;
    borrowed.timers.insert(
        id,
        Timer {
            kind,
            due,
            interval: delay,
            ref_id,
        },
    );
    Ok(BoaValue::from(id as f64))
}

pub(crate) fn clear_timer(args: &[BoaValue], state: &Rc<RefCell<HostState>>, ctx: &mut Context) {
    let Some(id) = args.first().and_then(|v| v.as_number()) else {
        return;
    };
    let ref_id = state
        .borrow_mut()
        .timers
        .remove(&(id as u64))
        .map(|t| t.ref_id);
    if let Some(ref_id) = ref_id {
        delete_from_refs(state, &format!("__cb_{ref_id}"), ctx);
    }
}

// ---------------------------------------------------------------------------
// requestAnimationFrame / cancelAnimationFrame + performance (M35)
// ---------------------------------------------------------------------------

/// `requestAnimationFrame(cb)`: store `cb` and return a numeric
/// rAF id (counter from 1, like timers). The callback is one-shot
/// and invoked by `BoaRuntime::tick` with one argument, the
/// `performance.now()` timestamp at call time. A non-function
/// argument is a `TypeError` (same as `set_timer`).
fn request_animation_frame(
    args: &[BoaValue],
    state: &Rc<RefCell<HostState>>,
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let Some(callback) = args.first().and_then(|v| v.as_object()) else {
        return Err(type_error(
            "requestAnimationFrame requires a function argument",
        ));
    };
    if JsFunction::from_object(callback.clone()).is_none() {
        return Err(type_error(
            "requestAnimationFrame requires a function argument",
        ));
    }
    let ref_id = next_ref_id(state);
    store_in_refs(
        state,
        &format!("__cb_{ref_id}"),
        BoaValue::from(callback),
        ctx,
    );
    let mut borrowed = state.borrow_mut();
    let id = borrowed.next_raf_id;
    borrowed.next_raf_id += 1;
    borrowed.raf_callbacks.insert(id, ref_id);
    Ok(BoaValue::from(id as f64))
}

/// `cancelAnimationFrame(id)`: remove the pending callback, if
/// any. An unknown id is a no-op (spec).
fn cancel_animation_frame(args: &[BoaValue], state: &Rc<RefCell<HostState>>, ctx: &mut Context) {
    let Some(id) = args.first().and_then(|v| v.as_number()) else {
        return;
    };
    let ref_id = state.borrow_mut().raf_callbacks.remove(&(id as u64));
    if let Some(ref_id) = ref_id {
        delete_from_refs(state, &format!("__cb_{ref_id}"), ctx);
    }
}

/// The global `performance` object (M35): `now()` is the number
/// of ms (float) since the time origin captured when `HostState`
/// was created; `timeOrigin` is that origin as epoch ms. Both
/// come from the same clock as the timers (`state.now` /
/// `time_origin`), never from the wall clock per call.
fn build_performance(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let now_fn = make_native(state, |_this, _args, state, _ctx| {
        let borrowed = state.borrow();
        let shared = borrowed.shared.borrow();
        Ok(BoaValue::from(
            (borrowed.now - shared.time_origin).as_secs_f64() * 1000.0,
        ))
    });
    let time_origin = state.borrow().shared.borrow().time_origin_epoch_ms;
    let mut init = ObjectInitializer::new(ctx);
    init.function(now_fn, js_string!("now"), 0);
    init.property(
        js_string!("timeOrigin"),
        BoaValue::from(time_origin),
        Attribute::ENUMERABLE,
    );
    Ok(init.build())
}

/// M188: `window.isSecureContext` — Secure Contexts
/// potentially-trustworthy: https/wss/file/about schemes, or
/// http/ws on a loopback host (localhost, *.localhost,
/// 127.0.0.0/8, ::1). Everything else (plain http, data:) is
/// false. Derived live from `document_url` so navigation and
/// pushState-era URL changes are reflected.
pub(crate) fn is_secure_context(state: &Rc<RefCell<HostState>>) -> bool {
    // M203 A200-M9: delegate to the ONE definition
    // (`veyra_core::is_secure_context_url`) — crypto gating
    // and clipboard use the same answer. No document URL yet
    // is the initial `about:blank` document (the
    // `location_url` fallback), which is secure.
    let doc = state.borrow().shared.borrow().document_url.clone();
    match doc {
        Some(url) => veyra_core::is_secure_context_url(&url),
        None => true,
    }
}

/// M188: `document.timeline` (DocumentTimeline). `currentTime`
/// is ms since the same origin as `performance.now()` (the
/// shared `time_origin`), so the two clocks agree; React/Next
/// hydration reads it at top level (Lightpanda 1.0.8-rc1).
/// `originTime` is 0 (the default DocumentTimeline origin).
/// Singleton per realm via `__veyra_refs.__timeline`.
fn build_timeline(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    // M258: chain to DocumentTimeline.prototype when the
    // WAAPI globals are installed (they are, before page
    // code runs; this builds lazily on first access).
    let parent = get_from_refs(state, "__document_timeline_proto", ctx)
        .and_then(|v| v.as_object())
        .unwrap_or_else(|| ctx.intrinsics().constructors().object().prototype());
    let proto = JsObject::from_proto_and_data(Some(parent), ());
    let get = native_fn(ctx, "get currentTime", 0, state, |_this, _args, state, _ctx| {
        let borrowed = state.borrow();
        let shared = borrowed.shared.borrow();
        Ok(BoaValue::from(
            (borrowed.now - shared.time_origin).as_secs_f64() * 1000.0,
        ))
    });
    define_accessor(&proto, "currentTime", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get originTime", 0, state, |_this, _args, _state, _ctx| {
        Ok(BoaValue::from(0.0))
    });
    define_accessor(&proto, "originTime", Some(get), None, ctx)?;
    Ok(JsObject::from_proto_and_data(Some(proto), ()))
}

// ---------------------------------------------------------------------------
// MutationObserver (M23)
// ---------------------------------------------------------------------------

/// `this` must be a `MutationObserver` wrapper; returns the Rust
/// observer id.
fn this_observer(this: &BoaValue) -> Result<u64, BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error(
            "method called on a non-MutationObserver object",
        ));
    };
    let Some(data) = obj.downcast_ref::<ObserverData>() else {
        return Err(type_error(
            "method called on a non-MutationObserver object",
        ));
    };
    Ok(data.id)
}

/// One boolean option of `observe(target, options)`.
fn observe_option_bool(
    obj: &JsObject,
    name: &str,
    ctx: &mut Context,
) -> Result<bool, BoaError> {
    match obj.get(JsString::from(name), ctx) {
        Ok(v) => Ok(v.to_boolean()),
        Err(e) => Err(type_error(format!(
            "failed to read MutationObserver option {name}: {e}"
        ))),
    }
}

/// Parse the `observe(target, options)` dictionary. A missing /
/// `null` / `undefined` options value is an empty dictionary (the
/// caller then rejects it for having no observation type); a
/// present non-object value is a `TypeError`. `attributeFilter`
/// entries are lower-cased to match Veyra's stored attribute names.
fn parse_observe_options(
    arg: Option<&BoaValue>,
    ctx: &mut Context,
) -> Result<crate::observer::ObserverOptions, BoaError> {
    let mut opts = crate::observer::ObserverOptions::default();
    let Some(arg) = arg else {
        return Ok(opts);
    };
    if arg.is_null() || arg.is_undefined() {
        return Ok(opts);
    }
    let Some(obj) = arg.as_object() else {
        return Err(type_error(
            "MutationObserver.observe requires an options object",
        ));
    };
    opts.child_list = observe_option_bool(&obj, "childList", ctx)?;
    opts.attributes = observe_option_bool(&obj, "attributes", ctx)?;
    opts.character_data = observe_option_bool(&obj, "characterData", ctx)?;
    opts.subtree = observe_option_bool(&obj, "subtree", ctx)?;
    opts.attribute_old_value = observe_option_bool(&obj, "attributeOldValue", ctx)?;
    opts.character_data_old_value =
        observe_option_bool(&obj, "characterDataOldValue", ctx)?;
    if let Ok(filter_value) = obj.get(JsString::from("attributeFilter"), ctx) {
        if let Some(filter_obj) = filter_value.as_object() {
            let len = filter_obj
                .get(JsString::from("length"), ctx)
                .ok()
                .and_then(|v| v.as_number())
                .unwrap_or(0.0)
                .max(0.0) as usize;
            let mut names = Vec::new();
            for i in 0..len {
                if let Ok(v) = filter_obj.get(JsString::from(i.to_string()), ctx) {
                    if let Ok(s) = v.to_string(ctx) {
                        names.push(s.to_std_string_lossy().to_ascii_lowercase());
                    }
                }
            }
            opts.attribute_filter = Some(names);
        }
    }
    Ok(opts)
}

/// One queued `MutationRecord` as a plain JS object (spec: the
/// interface, not a constructor). All wrapper values are computed
/// BEFORE the `ObjectInitializer` is created — it borrows `ctx`
/// mutably for its lifetime.
fn mutation_record_to_js(
    record: &MutationRecord,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> BoaValue {
    let type_str = match record.kind {
        MutationKind::ChildList => "childList",
        MutationKind::Attributes => "attributes",
        MutationKind::CharacterData => "characterData",
    };
    let target = BoaValue::from(wrap_node(&record.target, ctx, state));
    let added = wrap_node_list(record.added.clone(), ctx, state);
    let removed = wrap_node_list(record.removed.clone(), ctx, state);
    let previous_sibling = match &record.previous_sibling {
        Some(node) => BoaValue::from(wrap_node(node, ctx, state)),
        None => BoaValue::null(),
    };
    let next_sibling = match &record.next_sibling {
        Some(node) => BoaValue::from(wrap_node(node, ctx, state)),
        None => BoaValue::null(),
    };
    let attribute_name = record
        .attribute_name
        .as_deref()
        .map(js_str)
        .unwrap_or_else(BoaValue::null);
    let old_value = record
        .old_value
        .as_deref()
        .map(js_str)
        .unwrap_or_else(BoaValue::null);
    let mut init = ObjectInitializer::new(ctx);
    init.property(js_string!("type"), js_str(type_str), Attribute::ENUMERABLE);
    init.property(js_string!("target"), target, Attribute::ENUMERABLE);
    init.property(js_string!("addedNodes"), added, Attribute::ENUMERABLE);
    init.property(
        js_string!("removedNodes"),
        removed,
        Attribute::ENUMERABLE,
    );
    init.property(
        js_string!("previousSibling"),
        previous_sibling,
        Attribute::ENUMERABLE,
    );
    init.property(
        js_string!("nextSibling"),
        next_sibling,
        Attribute::ENUMERABLE,
    );
    init.property(
        js_string!("attributeName"),
        attribute_name,
        Attribute::ENUMERABLE,
    );
    init.property(
        js_string!("attributeNamespace"),
        BoaValue::null(),
        Attribute::ENUMERABLE,
    );
    init.property(js_string!("oldValue"), old_value, Attribute::ENUMERABLE);
    BoaValue::from(init.build())
}

/// Run one observer's delivery: take its pending records (queue
/// emptied and transients cleared BEFORE the callback runs, so
/// mutations inside the callback queue a NEW delivery), build the
/// JS records, and invoke the callback as
/// `callback(records, observer)` with `this` = the observer. A
/// throwing callback is recorded as a script error; other observers
/// still deliver (each has its own job). Never propagates an error
/// to the caller — the delivery job must not return `Err`.
pub(crate) fn deliver_observer_records(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    observer_id: u64,
) {
    let Some((records, callback_ref)) =
        crate::observer::take_pending_for_delivery(state, observer_id)
    else {
        return;
    };
    if records.is_empty() {
        return;
    }
    let values: Vec<BoaValue> = records
        .iter()
        .map(|r| mutation_record_to_js(r, ctx, state))
        .collect();
    let records_value = BoaValue::from(JsArray::from_iter(values, ctx));
    let Some(observer_obj) = get_from_refs(state, &format!("__mo_{observer_id}"), ctx)
        .and_then(|v| v.as_object())
    else {
        // Written at construction and never deleted; reaching this
        // is a host bug — record it instead of dropping the records
        // silently.
        state.borrow_mut().errors_staging.push(JsError::new(format!(
            "MutationObserver {observer_id} object missing from __veyra_refs"
        )));
        return;
    };
    let observer_value = BoaValue::from(observer_obj);
    match call_stored_callback_thrown(
        ctx,
        state,
        callback_ref,
        &observer_value,
        &[records_value, observer_value.clone()],
    ) {
        Ok(_) => {}
        Err((err, thrown)) => {
            crate::events::record_and_report_callback_error(ctx, state, err, thrown)
        }
    }
}

/// Build the `MutationObserver` constructor (M23). Instances carry
/// `ObserverData { id }` and the methods live on a shared
/// prototype (`__mutation_observer_proto` in `__veyra_refs`), which
/// is also installed as `MutationObserver.prototype` (with its
/// `constructor` pointing back).
fn build_mutation_observer_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsFunction, JsError> {
    let proto = JsObject::with_object_proto(ctx.intrinsics());
    set_method(&proto, ctx, state, "observe", 2, |this, args, state, ctx| {
        let id = this_observer(this)?;
        let target = arg_node(args, 0)?;
        let options = parse_observe_options(args.get(1), ctx)?;
        if !options.child_list && !options.attributes && !options.character_data {
            return Err(type_error(
                "MutationObserver.observe requires at least one of childList, attributes, or characterData",
            ));
        }
        crate::observer::observe_target(state, id, &target, options);
        Ok(BoaValue::undefined())
    });
    set_method(&proto, ctx, state, "disconnect", 0, |this, _args, state, _ctx| {
        let id = this_observer(this)?;
        crate::observer::disconnect_observer(state, id);
        Ok(BoaValue::undefined())
    });
    set_method(&proto, ctx, state, "takeRecords", 0, |this, _args, state, ctx| {
        let id = this_observer(this)?;
        let records = crate::observer::take_records(state, id);
        let values: Vec<BoaValue> = records
            .iter()
            .map(|r| mutation_record_to_js(r, ctx, state))
            .collect();
        Ok(BoaValue::from(JsArray::from_iter(values, ctx)))
    });
    store_in_refs(
        state,
        "__mutation_observer_proto",
        BoaValue::from(proto.clone()),
        ctx,
    );

    let native = make_native(state, |_this, args, state, ctx| {
        let Some(callback) = args.first().and_then(|v| v.as_object()) else {
            return Err(type_error(
                "MutationObserver requires a callback function",
            ));
        };
        if JsFunction::from_object(callback.clone()).is_none() {
            return Err(type_error(
                "MutationObserver requires a callback function",
            ));
        }
        let ref_id = next_ref_id(state);
        store_in_refs(
            state,
            &format!("__cb_{ref_id}"),
            BoaValue::from(callback),
            ctx,
        );
        let id = crate::observer::register_observer(state, ref_id);
        let proto = match get_from_refs(state, "__mutation_observer_proto", ctx)
            .and_then(|v| v.as_object())
        {
            Some(proto) => proto,
            None => {
                return Err(type_error(
                    "MutationObserver prototype not installed",
                ))
            }
        };
        let obj =
            ObjectInitializer::with_native_data_and_proto(ObserverData { id }, proto, ctx)
                .build();
        store_in_refs(state, &format!("__mo_{id}"), BoaValue::from(obj.clone()), ctx);
        Ok(BoaValue::from(obj))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("MutationObserver")
        .length(1)
        .constructor(true)
        .build();
    // Point `MutationObserver.prototype` at the methods object (and
    // its `constructor` back at the constructor). A failed set is
    // ignored: instances still carry the right prototype; only the
    // `MutationObserver.prototype.*` spelling would miss.
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let _ = ctor_obj.set(js_string!("prototype"), proto.clone(), false, ctx);
    }
    let _ = proto.set(js_string!("constructor"), ctor.clone(), false, ctx);
    Ok(ctor)
}

// ---------------------------------------------------------------------------
// `Event` / `CustomEvent` constructors (M24)
// ---------------------------------------------------------------------------

/// Parse an `EventInit` dict: {bubbles, cancelable, composed}.
/// Absent / non-object init means all false.
pub(crate) fn parse_event_init(arg: Option<&BoaValue>, ctx: &mut Context) -> (bool, bool, bool) {
    let Some(obj) = arg.and_then(|v| v.as_object()) else {
        return (false, false, false);
    };
    let mut get = |name: &str| {
        obj.get(JsString::from(name), ctx)
            .map(|v| v.to_boolean())
            .unwrap_or(false)
    };
    (get("bubbles"), get("cancelable"), get("composed"))
}

/// Was this constructor invoked with `new` (or
/// `Reflect.construct`)? Boa 0.22 calls a native constructor
/// with `this` = `new.target` — the constructor function itself
/// (see `native_function_construct` in boa_engine 0.22:
/// `function.call(&new_target, &args, context)`). A plain call
/// has `this` = the global object (sloppy) or `undefined`
/// (strict), neither of which is a function. So "is `this` a
/// function" is the available discriminator. (Limitation:
/// `Event.call(fn, ...)` with a function `this` slips through —
/// no `new.target` reaches the closure; documented, not faked.
/// And note the prototype-chain idea is wrong for Boa: `this`
/// is never the new instance.)
pub(crate) fn this_is_constructed(this: &BoaValue) -> bool {
    this.as_object()
        .and_then(|o| JsFunction::from_object(o.clone()))
        .is_some()
}

/// The `Event` constructor: `new Event(type, init?)`.
/// `type` is required (no argument → TypeError, per spec);
/// `init` carries {bubbles, cancelable, composed}. `event_proto`
/// An abstract DOM constructor (M54): `new X()` AND a plain
/// `X()` call both throw `TypeError("Illegal constructor")` —
/// the M29 `Node` shape, shared by `Element`, `HTMLElement`
/// and every `HTML*Element`. `X.prototype` IS the `proto`
/// object itself (not a copy); `X.prototype.constructor === X`
/// is set on that same object.

/// Define `Symbol.toStringTag` on `obj` (M194, issue 109):
/// WebIDL puts the interface name there, non-writable /
/// non-enumerable / configurable, so
/// `Object.prototype.toString.call(x)` reads
/// `[object <Interface>]` instead of `[object Object]`.
pub(crate) fn set_to_string_tag(obj: &JsObject, tag: &str, _ctx: &mut Context) {
    let desc = PropertyDescriptor::builder()
        .value(BoaValue::from(cached_js_string(tag)))
        .writable(false)
        .enumerable(false)
        .configurable(true)
        .build();
    obj.insert_property(boa_engine::JsSymbol::to_string_tag(), desc);
}

/// `Symbol.toStringTag` sweep (M194, issue 109): run at the
/// END of `install_globals` / `install_worker_globals`, when
/// every constructor is on the global. For each named
/// constructor present, tag its `prototype` with the
/// interface name; singletons (window, navigator, ...) are
/// tagged on the instance. Absent names are skipped, so one
/// list serves both realms. Known honest remainder: text /
/// comment / doctype wrappers chain to `Node.prototype`
/// (no CharacterData proto — recorded deviation), so they
/// read `[object Node]`.
pub(crate) fn install_to_string_tags(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    worker: bool,
) {
    const CTORS: &[&str] = &[
        "Node", "Document", "HTMLDocument", "CharacterData",
        "Text", "Comment", "CDATASection", "ProcessingInstruction",
        "Attr", "DocumentType", "DOMParser",
        "DOMTokenList", "NamedNodeMap",
        "DocumentFragment", "ShadowRoot",
        "Element", "HTMLElement", "SVGElement", "HTMLUnknownElement",
        "NodeList", "HTMLCollection", "HTMLFormControlsCollection",
        "RadioNodeList", "Range", "Selection", "DOMRect",
        "DOMRectReadOnly", "Event", "CustomEvent", "ProgressEvent",
        "ErrorEvent", "PageTransitionEvent", "PromiseRejectionEvent",
        "DOMException", "MouseEvent", "KeyboardEvent", "InputEvent",
        "UIEvent", "PointerEvent", "WheelEvent", "FocusEvent", "DragEvent",
        "ClipboardEvent", "CompositionEvent", "HashChangeEvent",
        "PopStateEvent", "StorageEvent", "CloseEvent", "AnimationEvent",
        "TransitionEvent", "BeforeUnloadEvent", "SubmitEvent",
        "FormDataEvent", "ToggleEvent",
        "Touch", "TouchEvent", "MessageEvent", "URL", "URLSearchParams",
        "XMLSerializer", "MutationObserver", "IntersectionObserver",
        "ResizeObserver",
        "Blob", "FileReader", "FormData", "Headers", "Request",
        "Response", "AbortController", "AbortSignal",
        "XMLHttpRequest", "WebSocket", "Worker", "MessageChannel",
        "MessagePort", "BroadcastChannel", "TextEncoder", "TextDecoder", "XPathResult",
        "IDBKeyRange", "EventTarget", "DOMMatrix", "DOMPoint",
        "StyleSheet", "CSSStyleSheet", "CSSRule", "CSSStyleRule",
        "CSSGroupingRule", "CSSConditionRule", "CSSMediaRule",
        "CSSSupportsRule", "CSSContainerRule", "CSSLayerBlockRule",
        "CSSLayerStatementRule", "CSSImportRule", "CSSFontFaceRule",
        "CSSNamespaceRule", "StyleSheetList", "CSSRuleList",
        "MediaList", "CSSStyleDeclaration",
        "ImageData", "CanvasRenderingContext2D",
        "CanvasGradient", "CanvasPattern",
    ];
    let global = ctx.global_object();
    let mut names: Vec<&str> = CTORS.to_vec();
    if !worker {
        for (ctor, _) in HTML_ELEMENT_TABLE {
            names.push(ctor);
        }
    }
    for name in names {
        let Some(ctor) = global
            .get(cached_js_string(name), ctx)
            .ok()
            .and_then(|v| v.as_object())
        else {
            continue;
        };
        if let Some(proto) = ctor
            .get(js_string!("prototype"), ctx)
            .ok()
            .and_then(|v| v.as_object())
        {
            // M241: the document in a window realm is an
            // HTMLDocument — Object.prototype.toString must
            // read [object HTMLDocument], not [object Document]
            // (audit M240). The Document constructor name stays.
            // M242: the main document chains to
            // HTMLDocument.prototype (its own tag); the
            // Document proto tag is "Document" again for
            // `new Document()` / XHR documents.
            set_to_string_tag(&proto, name, ctx);
        }
    }
    // Singletons: tag the instance itself.
    let singletons: &[(&str, &str)] = if worker {
        &[
            ("navigator", "WorkerNavigator"),
            ("CSS", "CSS"),
            ("console", "console"),
            ("crypto", "Crypto"),
            ("performance", "Performance"),
        ]
    } else {
        &[
            ("navigator", "Navigator"),
            ("location", "Location"),
            ("history", "History"),
            ("CSS", "CSS"),
            ("console", "console"),
            ("crypto", "Crypto"),
            ("performance", "Performance"),
            ("indexedDB", "IDBFactory"),
        ]
    };
    for (prop, tag) in singletons {
        if let Some(obj) = global
            .get(JsString::from(*prop), ctx)
            .ok()
            .and_then(|v| v.as_object())
        {
            set_to_string_tag(&obj, tag, ctx);
        }
    }
    set_to_string_tag(
        &global,
        if worker { "DedicatedWorkerGlobalScope" } else { "Window" },
        ctx,
    );
    // Protos that live in refs: tag them directly (some
    // constructors' auto `prototype` is a DIFFERENT object
    // than the instance proto — `URL` had none at all, so
    // `instanceof URL` threw; where the constructor exists
    // and its `prototype` is missing, wire it to the refs
    // proto, the object instances actually chain to).
    for (key, tag) in [
        ("__local_storage_proto", "Storage"),
        ("__session_storage_proto", "Storage"),
        ("__element_class_list_proto", "DOMTokenList"),
        ("__element_dataset_proto", "DOMStringMap"),
        ("__element_style_proto", "CSSStyleDeclaration"),
        ("__url_proto", "URL"),
        ("__url_search_params_proto", "URLSearchParams"),
        ("__response_proto", "Response"),
        ("__request_proto", "Request"),
        ("__headers_proto", "Headers"),
        ("__blob_proto", "Blob"),
        ("__file_proto", "File"),
        ("__file_list_proto", "FileList"),
        ("__data_transfer_proto", "DataTransfer"),
        ("__data_transfer_item_proto", "DataTransferItem"),
        ("__data_transfer_item_list_proto", "DataTransferItemList"),
        ("__form_data_proto", "FormData"),
        ("__filereader_proto", "FileReader"),
        ("__abort_controller_proto", "AbortController"),
        ("__abort_signal_proto", "AbortSignal"),
        ("__xml_serializer_proto", "XMLSerializer"),
        ("__mutation_observer_proto", "MutationObserver"),
        ("__intersection_observer_proto", "IntersectionObserver"),
        ("__resize_observer_proto", "ResizeObserver"),
        ("__range_proto", "Range"),
        ("__selection_proto", "Selection"),
        ("__dom_rect_proto", "DOMRect"),
        ("__dom_rect_readonly_proto", "DOMRectReadOnly"),
        ("__treewalker_proto", "TreeWalker"),
        ("__xpath_result_proto", "XPathResult"),
        ("__xhr_proto", "XMLHttpRequest"),
        ("__xhr_upload_proto", "XMLHttpRequestUpload"),
        ("__ws_proto", "WebSocket"),
        ("__worker_proto", "Worker"),
        ("__message_channel_proto", "MessageChannel"),
        ("__message_port_proto", "MessagePort"),
        ("__broadcast_channel_proto", "BroadcastChannel"),
        ("__message_event_proto", "MessageEvent"),
        ("__text_encoder_proto", "TextEncoder"),
        ("__text_decoder_proto", "TextDecoder"),
        ("__idb_keyrange_proto", "IDBKeyRange"),
        ("__idb_request_proto", "IDBRequest"),
        ("__idb_db_proto", "IDBDatabase"),
        ("__idb_tx_proto", "IDBTransaction"),
        ("__idb_store_proto", "IDBObjectStore"),
        ("__idb_index_proto", "IDBIndex"),
        ("__idb_cursor_proto", "IDBCursor"),
    ] {
        let Some(proto) = get_from_refs(state, key, ctx).and_then(|v| v.as_object()) else {
            continue;
        };
        set_to_string_tag(&proto, tag, ctx);
        if let Some(ctor) = global
            .get(JsString::from(tag), ctx)
            .ok()
            .and_then(|v| v.as_object())
        {
            let has_proto = ctor
                .get(js_string!("prototype"), ctx)
                .ok()
                .and_then(|v| v.as_object())
                .is_some();
            if !has_proto {
                let _ = ctor.set(js_string!("prototype"), proto.clone(), false, ctx);
                let _ = proto.set(js_string!("constructor"), ctor, false, ctx);
            }
        }
    }
}

pub(crate) fn build_abstract_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    name: &str,
    proto: &JsObject,
) -> Result<JsFunction, JsError> {
    // M242: migrated to the declarative interface registry —
    // same illegal-constructor shape, plus the WebIDL
    // prototype descriptor, @@toStringTag, and interface-
    // object parent chain from the table.
    crate::interface_registry::build_illegal_constructor(ctx, state, name, proto)
}

/// The `Node` constructor (M29). `Node` is an abstract
/// interface: `new Node()` AND a plain `Node()` call both throw
/// `TypeError("Illegal constructor")` — so, unlike the `Event`
/// constructor (M24), the `this_is_constructed` discriminator
/// is deliberately NOT used here; both paths throw.
///
/// The 12 numeric constants live on the constructor itself.
/// `Node.prototype` is the `node_proto` object itself (not a
/// copy): every node wrapper chains to it (`element_proto` /
/// `document_proto` → `node_proto`), so `instanceof Node` works
/// for every node kind with no change to `wrap_node` /
/// `prototype_for`. `Node.prototype.constructor === Node` is set
/// on that same object.
fn build_node_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    node_proto: &JsObject,
) -> Result<JsFunction, JsError> {
    let ctor = build_abstract_constructor(ctx, state, "Node", node_proto)?;
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        for (name, value) in [
            ("ELEMENT_NODE", 1),
            ("ATTRIBUTE_NODE", 2),
            ("TEXT_NODE", 3),
            ("CDATA_SECTION_NODE", 4),
            ("ENTITY_REFERENCE_NODE", 5),
            ("ENTITY_NODE", 6),
            ("PROCESSING_INSTRUCTION_NODE", 7),
            ("COMMENT_NODE", 8),
            ("DOCUMENT_NODE", 9),
            ("DOCUMENT_TYPE_NODE", 10),
            ("DOCUMENT_FRAGMENT_NODE", 11),
            ("NOTATION_NODE", 12),
            // M233: compareDocumentPosition bit constants,
            // on the constructor and the prototype (spec).
            ("DOCUMENT_POSITION_DISCONNECTED", 1),
            ("DOCUMENT_POSITION_PRECEDING", 2),
            ("DOCUMENT_POSITION_FOLLOWING", 4),
            ("DOCUMENT_POSITION_CONTAINS", 8),
            ("DOCUMENT_POSITION_CONTAINED_BY", 16),
            ("DOCUMENT_POSITION_IMPLEMENTATION_SPECIFIC", 32),
        ] {
            let _ = ctor_obj.set(js_string!(name), BoaValue::from(value), false, ctx);
            let _ = node_proto.set(js_string!(name), BoaValue::from(value), false, ctx);
        }
    }
    Ok(ctor)
}

/// `new Text(data?)` / `new Comment(data?)` (M242):
/// constructible CharacterData; node document is the
/// realm's document (ownerDocument resolves there). Plain
/// call throws (WebIDL constructor operation).
fn build_character_data_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    name: &'static str,
    proto: &JsObject,
    comment: bool,
) -> Result<JsFunction, JsError> {
    let native = make_native(state, move |this, args, state, ctx| {
        if !this_is_constructed(this) {
            return Err(type_error(format!(
                "Failed to construct '{name}': Please use the 'new' operator."
            )));
        }
        let data = match args.first() {
            None => String::new(),
            Some(v) if v.is_undefined() => String::new(),
            Some(_) => arg_string(args, 0, ctx)?,
        };
        let node = if comment {
            Node::comment(&data)
        } else {
            Node::text(&data)
        };
        Ok(BoaValue::from(wrap_node(&node, ctx, state)))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name(name)
        .length(0)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        crate::interface_registry::wire_interface(ctx, name, proto, &ctor_obj)?;
    }
    Ok(ctor)
}

/// `new Document()` (M242): constructible, primary
/// interface Document (not HTMLDocument, not XMLDocument).
/// The fresh document has no children (spec constructor
/// steps create an empty document).
fn build_document_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    proto: &JsObject,
) -> Result<JsFunction, JsError> {
    let native = make_native(state, |this, _args, state, ctx| {
        if !this_is_constructed(this) {
            return Err(type_error(
                "Failed to construct 'Document': Please use the 'new' operator.",
            ));
        }
        let node = Node::plain_document();
        Ok(BoaValue::from(wrap_node(&node, ctx, state)))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("Document")
        .length(0)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        crate::interface_registry::wire_interface(ctx, "Document", proto, &ctor_obj)?;
    }
    Ok(ctor)
}

/// is the `__event_proto` object (passed in so the outer scope
/// can wire `Event.prototype` without refetching from refs).
pub(crate) fn build_event_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    event_proto: &JsObject,
) -> Result<JsFunction, JsError> {
    let native = make_native(state, |this, args, state, ctx| {
        if !this_is_constructed(this) {
            return Err(type_error("Event constructor requires 'new'"));
        }
        if args.is_empty() {
            return Err(type_error(
                "Event constructor requires a type argument",
            ));
        }
        let event_type = arg_string(args, 0, ctx)?;
        let (bubbles, cancelable, composed) = parse_event_init(args.get(1), ctx);
        let event_state = Rc::new(RefCell::new(EventState::new(
            event_type, bubbles, cancelable, composed,
        )));
        Ok(BoaValue::from(wrap_plain_event(event_state, ctx, state)))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("Event")
        .length(1)
        .constructor(true)
        .build();
    // `Event.prototype` is the methods object built by
    // `build_event_proto` (and vice versa for `constructor`).
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let _ = ctor_obj.set(js_string!("prototype"), event_proto.clone(), false, ctx);
        let _ = event_proto.set(js_string!("constructor"), ctor.clone(), false, ctx);
        // M187: phase constants on the constructor too.
        for (name, value) in [
            ("NONE", 0.0),
            ("CAPTURING_PHASE", 1.0),
            ("AT_TARGET", 2.0),
            ("BUBBLING_PHASE", 3.0),
        ] {
            let _ = ctor_obj.set(js_string!(name), BoaValue::from(value), false, ctx);
        }
    }
    Ok(ctor)
}

/// `CustomEvent.prototype`: chains to `Event.prototype` and adds
/// the `detail` accessor (M24). Stored in `__veyra_refs` as
/// `__custom_event_proto`.
pub(crate) fn build_custom_event_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    event_proto: &JsObject,
) -> Result<JsObject, JsError> {
    let proto = JsObject::from_proto_and_data(Some(event_proto.clone()), ());
    let get = native_fn(ctx, "get detail", 0, state, |this, _args, _state, ctx| {
        let _ = this_event_state(this)?;
        let Some(obj) = this.as_object() else {
            return Err(type_error("detail getter called on a non-Event object"));
        };
        // `detail` is stored as the non-enumerable own property
        // `__detail` (see the constructor); absent → null.
        match obj.get(JsString::from("__detail"), ctx) {
            Ok(v) if !v.is_undefined() => Ok(v),
            _ => Ok(BoaValue::null()),
        }
    });
    define_accessor(&proto, "detail", Some(get), None, ctx)?;
    Ok(proto)
}

/// The `CustomEvent` constructor: `new CustomEvent(type, init?)`
/// — like `Event` plus `init.detail` (default `null`).
/// `custom_event_proto` is the `__custom_event_proto` object.
pub(crate) fn build_custom_event_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    custom_event_proto: &JsObject,
) -> Result<JsFunction, JsError> {
    let native = make_native(state, |this, args, state, ctx| {
        let proto = match get_from_refs(state, "__custom_event_proto", ctx)
            .and_then(|v| v.as_object())
        {
            Some(proto) => proto,
            None => {
                return Err(type_error(
                    "CustomEvent prototype not installed",
                ))
            }
        };
        if !this_is_constructed(this) {
            return Err(type_error(
                "CustomEvent constructor requires 'new'",
            ));
        }
        if args.is_empty() {
            return Err(type_error(
                "CustomEvent constructor requires a type argument",
            ));
        }
        let event_type = arg_string(args, 0, ctx)?;
        let (bubbles, cancelable, composed) = parse_event_init(args.get(1), ctx);
        // `detail`: absent member → null. (Deviation: an explicit
        // `undefined` also reads as null — Boa 0.22 exposes no
        // `has_property` on `JsObject`, so absent and
        // present-but-undefined cannot be told apart.)
        let detail = match args.get(1).and_then(|v| v.as_object()) {
            Some(opts) => match opts.get(JsString::from("detail"), ctx) {
                Ok(v) if !v.is_undefined() => v,
                Ok(_) => BoaValue::null(),
                Err(e) => return Err(e),
            },
            None => BoaValue::null(),
        };
        let event_state = Rc::new(RefCell::new(EventState::new(
            event_type, bubbles, cancelable, composed,
        )));
        let obj = wrap_event_with_proto(event_state, &proto, ctx);
        // Own data property, non-enumerable: the `detail` accessor
        // on the prototype reads it back. Storing it on the JS
        // object (not in Rust) keeps the `__veyra_refs` GC rule.
        // Failures are impossible on this fresh object (the file's
        // usual pattern for `set_method`), so the result is ignored.
        let _ = define_data(&obj, "__detail", detail, true, false, true, ctx);
        Ok(BoaValue::from(obj))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("CustomEvent")
        .length(1)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let _ = ctor_obj.set(
            js_string!("prototype"),
            custom_event_proto.clone(),
            false,
            ctx,
        );
        let _ = custom_event_proto.set(js_string!("constructor"), ctor.clone(), false, ctx);
    }
    Ok(ctor)
}

/// `ProgressEvent.prototype` (M169): chains to
/// `Event.prototype` and adds the three read-only accessors
/// (`loaded` / `total` / `lengthComputable`), all reading the
/// own properties the constructor / `wrap_progress_event`
/// store on the instance — the same `__detail` pattern
/// `CustomEvent` uses. Stored in `__veyra_refs` as
/// `__progress_event_proto`.
fn build_progress_event_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    event_proto: &JsObject,
) -> Result<JsObject, JsError> {
    let proto = JsObject::from_proto_and_data(Some(event_proto.clone()), ());
    // One getter per value. A plain `Event` never reaches these
    // (they live only on `ProgressEvent.prototype`); a
    // `ProgressEvent` always carries the three own properties,
    // so a missing one reads as the zero default.
    for (name, key) in [
        ("loaded", "__loaded"),
        ("total", "__total"),
        ("lengthComputable", "__lengthComputable"),
    ] {
        let is_bool = name == "lengthComputable";
        let get = native_fn(
            ctx,
            &format!("get {name}"),
            0,
            state,
            move |this, _args, _state, ctx| {
                let _ = this_event_state(this)?;
                let Some(obj) = this.as_object() else {
                    return Err(type_error("getter called on a non-object"));
                };
                let v = obj
                    .get(JsString::from(key), ctx)
                    .unwrap_or(BoaValue::undefined());
                if is_bool {
                    Ok(js_bool(v.to_boolean()))
                } else {
                    Ok(BoaValue::from(v.as_number().unwrap_or(0.0)))
                }
            },
        );
        define_accessor(&proto, name, Some(get), None, ctx)?;
    }
    Ok(proto)
}

/// `ProgressEvent` (M169, XHR §3.5.6 / Progress Events spec):
/// `new ProgressEvent(type, init?)` — `init` defaults are
/// `loaded` 0, `total` 0, `lengthComputable` false (WebIDL
/// `unsigned long long` for the two counts: `to_number`,
/// `NaN` → 0, negative → 0). `initProgressEvent` is NOT built
/// (out of scope, M169 §6). `this_is_constructed` is the
/// same discriminator the `Event` / `CustomEvent`
/// constructors use; `type` is required (empty type throws).
fn build_progress_event_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    progress_event_proto: &JsObject,
) -> Result<JsFunction, JsError> {
    // M169 fix round: the closure must NOT capture `proto` — a
    // captured `JsObject` is a GC-managed value, which `make_native`
    // forbids (see `wrap_progress_event_with_values`): the captured
    // `Gc` handle rooted a proto<->ctor cycle that survived
    // `force_collect` and kept the dead realm's root alive (m47).
    // The prototype is looked up from `__veyra_refs` at call time.
    // (`progress_event_proto` is still used below for the
    // prototype/constructor cross-link, which is install-time
    // Rust code, not a closure capture.)
    let native = make_native(state, move |this, args, state, ctx| {
        if !this_is_constructed(this) {
            return Err(type_error(
                "ProgressEvent constructor must be called with 'new'",
            ));
        }
        let event_type = arg_string(args, 0, ctx)?;
        if event_type.is_empty() {
            return Err(type_error("ProgressEvent constructor: type is required"));
        }
        let (bubbles, cancelable, composed) = parse_event_init(args.get(1), ctx);
        let mut init_u64 = |name: &str| -> u64 {
            let Some(obj) = args.get(1).and_then(|v| v.as_object()) else {
                return 0;
            };
            match obj.get(JsString::from(name), ctx) {
                Ok(v) => {
                    let n = v.to_number(ctx).unwrap_or(f64::NAN);
                    if n.is_nan() || n <= 0.0 {
                        0
                    } else {
                        n as u64
                    }
                }
                Err(_) => 0,
            }
        };
        let loaded = init_u64("loaded");
        let total = init_u64("total");
        let length_computable = match args.get(1).and_then(|v| v.as_object()) {
            Some(obj) => obj
                .get(JsString::from("lengthComputable"), ctx)
                .map(|v| v.to_boolean())
                .unwrap_or(false),
            None => false,
        };
        let event_state = Rc::new(RefCell::new(EventState::new(
            event_type, bubbles, cancelable, composed,
        )));
        // Constructor semantics: `lengthComputable` comes from the
        // init dict as given, NOT recomputed from `total` (that
        // rule lives in `progress_event_values` for engine-fired
        // events only).
        Ok(BoaValue::from(wrap_progress_event_with_values(
            event_state,
            loaded,
            total,
            length_computable,
            ctx,
            state,
        )))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("ProgressEvent")
        .length(1)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let _ = ctor_obj.set(
            js_string!("prototype"),
            progress_event_proto.clone(),
            false,
            ctx,
        );
        let _ = progress_event_proto.set(js_string!("constructor"), ctor.clone(), false, ctx);
    }
    Ok(ctor)
}

/// The spec's "fire a progress event" value rule (M169, XHR
/// §3.5.6): `loaded` is the transmitted count; `lengthComputable`
/// is true iff `total` is non-zero — a zero total leaves it
/// false and `total` stays 0.
pub(crate) fn progress_event_values(loaded: u64, total: u64) -> (u64, u64, bool) {
    (loaded, total, total != 0)
}

/// Wrap a `ProgressEvent` with EXPLICIT values (M169 fix
/// round): the prototype is looked up from `__veyra_refs` at
/// call time — never captured in a `make_native` closure. A
/// captured `JsObject` is a GC-managed value, which
/// `make_native`'s safety contract forbids: the closure is
/// stored opaquely and the collector cannot trace through it,
/// so a captured `Gc` handle roots a proto<->ctor cycle that
/// survives `force_collect` and keeps the dead realm's root
/// alive across navigation (m47). Panics when the prototype
/// was not installed (same contract as `wrap_event`).
pub(crate) fn wrap_progress_event_with_values(
    event_state: Rc<RefCell<EventState>>,
    loaded: u64,
    total: u64,
    length_computable: bool,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> JsObject {
    let proto = get_from_refs(state, "__progress_event_proto", ctx)
        .expect("progress event proto not installed")
        .as_object()
        .expect("progress event proto not an object");
    let obj = wrap_event_with_proto(event_state, &proto, ctx);
    let _ = define_data(&obj, "__loaded", BoaValue::from(loaded as f64), true, false, true, ctx);
    let _ = define_data(&obj, "__total", BoaValue::from(total as f64), true, false, true, ctx);
    let _ = define_data(
        &obj,
        "__lengthComputable",
        js_bool(length_computable),
        true,
        false,
        true,
        ctx,
    );
    obj
}

/// Wrap an engine-created `ProgressEvent` (M169): same shape
/// as `wrap_event`, but on `__progress_event_proto` and with
/// the three values stored as own properties. `loaded` is the
/// transmitted count; `lengthComputable` follows the spec's
/// "fire a progress event" rule (see `progress_event_values`).
/// Panics when the prototype was not installed
/// (same contract as `wrap_event`).
pub(crate) fn wrap_progress_event(
    event_state: Rc<RefCell<EventState>>,
    loaded: u64,
    total: u64,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> JsObject {
    let (loaded, total, length_computable) = progress_event_values(loaded, total);
    wrap_progress_event_with_values(event_state, loaded, total, length_computable, ctx, state)
}

/// `ErrorEvent.prototype` (M175): chains to
/// `Event.prototype` and adds the five read-only accessors
/// (`message` / `filename` / `lineno` / `colno` / `error`),
/// all reading the own properties the constructor /
/// `wrap_error_event_with_values` store on the instance — the
/// same `__detail` pattern `CustomEvent` uses. Stored in
/// `__veyra_refs` as `__error_event_proto`.
pub(crate) fn build_error_event_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    event_proto: &JsObject,
) -> Result<JsObject, JsError> {
    let proto = JsObject::from_proto_and_data(Some(event_proto.clone()), ());
    // One getter per value. A plain `Event` never reaches these
    // (they live only on `ErrorEvent.prototype`); an
    // `ErrorEvent` always carries the five own properties, so a
    // missing one reads as the spec default.
    for (name, key) in [
        ("message", "__message"),
        ("filename", "__filename"),
        ("lineno", "__lineno"),
        ("colno", "__colno"),
        ("error", "__error"),
    ] {
        let is_num = name == "lineno" || name == "colno";
        let is_any = name == "error";
        let get = native_fn(
            ctx,
            &format!("get {name}"),
            0,
            state,
            move |this, _args, _state, ctx| {
                let _ = this_event_state(this)?;
                let Some(obj) = this.as_object() else {
                    return Err(type_error("getter called on a non-object"));
                };
                let v = obj
                    .get(JsString::from(key), ctx)
                    .unwrap_or(BoaValue::undefined());
                if is_any {
                    Ok(v)
                } else if is_num {
                    Ok(BoaValue::from(v.as_number().unwrap_or(0.0)))
                } else {
                    Ok(js_str(&v.to_string(ctx)?.to_std_string_lossy()))
                }
            },
        );
        define_accessor(&proto, name, Some(get), None, ctx)?;
    }
    Ok(proto)
}

/// Read one `ErrorEventInit` numeric member (`unsigned long`:
/// `to_number`, `NaN` → 0, negative → 0 — the same rule the
/// `ProgressEvent` constructor uses for its counts).
fn error_event_init_u32(args: &[BoaValue], name: &str, ctx: &mut Context) -> u32 {
    let Some(obj) = args.get(1).and_then(|v| v.as_object()) else {
        return 0;
    };
    match obj.get(JsString::from(name), ctx) {
        Ok(v) => {
            let n = v.to_number(ctx).unwrap_or(f64::NAN);
            if n.is_nan() || n <= 0.0 {
                0
            } else {
                n as u32
            }
        }
        Err(_) => 0,
    }
}

/// Read one `ErrorEventInit` string member (missing /
/// `undefined` → the default; anything else coerces).
fn error_event_init_string(args: &[BoaValue], name: &str, ctx: &mut Context) -> String {
    match args.get(1).and_then(|v| v.as_object()) {
        Some(obj) => match obj.get(JsString::from(name), ctx) {
            Ok(v) if !v.is_undefined() => v
                .to_string(ctx)
                .map(|s| s.to_std_string_lossy())
                .unwrap_or_default(),
            _ => String::new(),
        },
        None => String::new(),
    }
}

/// `ErrorEvent` (M175, HTML §8.1.4.6): `new ErrorEvent(type,
/// init?)` — `init` defaults are `message` `""`, `filename`
/// `""`, `lineno` 0, `colno` 0, `error` `undefined`.
/// `this_is_constructed` is the same discriminator the
/// `Event` / `CustomEvent` / `ProgressEvent` constructors
/// use; `type` is required (empty type throws). The
/// prototype is looked up from `__veyra_refs` at call time,
/// never captured in a `make_native` closure (M169 rule).
pub(crate) fn build_error_event_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    error_event_proto: &JsObject,
) -> Result<JsFunction, JsError> {
    let native = make_native(state, move |this, args, state, ctx| {
        if !this_is_constructed(this) {
            return Err(type_error(
                "ErrorEvent constructor must be called with 'new'",
            ));
        }
        let event_type = arg_string(args, 0, ctx)?;
        if event_type.is_empty() {
            return Err(type_error("ErrorEvent constructor: type is required"));
        }
        let (bubbles, cancelable, composed) = parse_event_init(args.get(1), ctx);
        let message = error_event_init_string(args, "message", ctx);
        let filename = error_event_init_string(args, "filename", ctx);
        let lineno = error_event_init_u32(args, "lineno", ctx);
        let colno = error_event_init_u32(args, "colno", ctx);
        let error = match args.get(1).and_then(|v| v.as_object()) {
            Some(obj) => obj
                .get(JsString::from("error"), ctx)
                .unwrap_or(BoaValue::undefined()),
            None => BoaValue::undefined(),
        };
        let event_state = Rc::new(RefCell::new(EventState::new(
            event_type, bubbles, cancelable, composed,
        )));
        Ok(BoaValue::from(wrap_error_event_with_values(
            event_state,
            message,
            filename,
            lineno,
            colno,
            error,
            ctx,
            state,
        )))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("ErrorEvent")
        .length(1)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let _ = ctor_obj.set(
            js_string!("prototype"),
            error_event_proto.clone(),
            false,
            ctx,
        );
        let _ = error_event_proto.set(js_string!("constructor"), ctor.clone(), false, ctx);
    }
    Ok(ctor)
}

/// Wrap an engine-created `ErrorEvent` with EXPLICIT values
/// (M175): the prototype is looked up from `__veyra_refs` at
/// call time — never captured in a `make_native` closure (the
/// M169 `wrap_progress_event_with_values` pattern). Panics
/// when the prototype was not installed (same contract as
/// `wrap_event`).
pub(crate) fn wrap_error_event_with_values(
    event_state: Rc<RefCell<EventState>>,
    message: String,
    filename: String,
    lineno: u32,
    colno: u32,
    error: BoaValue,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> JsObject {
    let proto = get_from_refs(state, "__error_event_proto", ctx)
        .expect("error event proto not installed")
        .as_object()
        .expect("error event proto not an object");
    let obj = wrap_event_with_proto(event_state, &proto, ctx);
    let _ = define_data(&obj, "__message", js_str(&message), true, false, true, ctx);
    let _ = define_data(&obj, "__filename", js_str(&filename), true, false, true, ctx);
    let _ = define_data(&obj, "__lineno", BoaValue::from(lineno as f64), true, false, true, ctx);
    let _ = define_data(&obj, "__colno", BoaValue::from(colno as f64), true, false, true, ctx);
    let _ = define_data(&obj, "__error", error, true, false, true, ctx);
    obj
}

/// `PageTransitionEvent.prototype` (M181, HTML §7.4.6):
/// chains to `Event.prototype`, one read-only `persisted`
/// accessor reading the own `__persisted` property (the
/// `ErrorEvent` pattern). Stored in `__veyra_refs` as
/// `__page_transition_event_proto`.
pub(crate) fn build_page_transition_event_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    event_proto: &JsObject,
) -> Result<JsObject, JsError> {
    let proto = JsObject::from_proto_and_data(Some(event_proto.clone()), ());
    let get = native_fn(
        ctx,
        "get persisted",
        0,
        state,
        move |this, _args, _state, ctx| {
            let _ = this_event_state(this)?;
            let Some(obj) = this.as_object() else {
                return Err(type_error("getter called on a non-object"));
            };
            Ok(BoaValue::from(
                obj.get(JsString::from("__persisted"), ctx)
                    .map(|v| v.to_boolean())
                    .unwrap_or(false),
            ))
        },
    );
    define_accessor(&proto, "persisted", Some(get), None, ctx)?;
    Ok(proto)
}

/// `PageTransitionEvent` (M181): `new PageTransitionEvent(type,
/// init?)` — `init.persisted` defaults `false`. The prototype
/// is looked up from `__veyra_refs` at call time, never
/// captured in a `make_native` closure (M169 rule).
pub(crate) fn build_page_transition_event_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    page_transition_event_proto: &JsObject,
) -> Result<JsFunction, JsError> {
    let native = make_native(state, move |this, args, state, ctx| {
        if !this_is_constructed(this) {
            return Err(type_error(
                "PageTransitionEvent constructor must be called with 'new'",
            ));
        }
        let event_type = arg_string(args, 0, ctx)?;
        if event_type.is_empty() {
            return Err(type_error(
                "PageTransitionEvent constructor: type is required",
            ));
        }
        let (bubbles, cancelable, composed) = parse_event_init(args.get(1), ctx);
        let persisted = args
            .get(1)
            .and_then(|v| v.as_object())
            .and_then(|obj| obj.get(JsString::from("persisted"), ctx).ok())
            .map(|v| v.to_boolean())
            .unwrap_or(false);
        let event_state = Rc::new(RefCell::new(EventState::new(
            event_type, bubbles, cancelable, composed,
        )));
        Ok(BoaValue::from(wrap_page_transition_event(
            event_state, persisted, ctx, state,
        )))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("PageTransitionEvent")
        .length(1)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let _ = ctor_obj.set(
            js_string!("prototype"),
            page_transition_event_proto.clone(),
            false,
            ctx,
        );
        let _ = page_transition_event_proto.set(
            js_string!("constructor"),
            ctor.clone(),
            false,
            ctx,
        );
    }
    Ok(ctor)
}

/// Wrap an engine-created `PageTransitionEvent` (M181): proto
/// from `__veyra_refs` at call time (M169 pattern).
pub(crate) fn wrap_page_transition_event(
    event_state: Rc<RefCell<EventState>>,
    persisted: bool,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> JsObject {
    let proto = get_from_refs(state, "__page_transition_event_proto", ctx)
        .expect("page transition event proto not installed")
        .as_object()
        .expect("page transition event proto not an object");
    let obj = wrap_event_with_proto(event_state, &proto, ctx);
    let _ = define_data(
        &obj,
        "__persisted",
        BoaValue::from(persisted),
        true,
        false,
        true,
        ctx,
    );
    obj
}

/// `DOMException.prototype` (M175, WebIDL §4.4): a plain
/// object (NOT chained to `Error.prototype` — a
/// `DOMException` is not an `Error`) with the three
/// read-only accessors (`name` / `message` / `code`). The
/// getters read the own `__name` / `__message` properties
/// `construct_dom_exception` stores; `code` is computed
/// from `name` via `dom_exception_code` on every read. A
/// missing `__dom_exception` brand throws — the getters
/// refuse to run on a non-`DOMException` object. Stored in
/// `__veyra_refs` as `__dom_exception_proto`.
pub(crate) fn build_dom_exception_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = JsObject::with_object_proto(ctx.intrinsics());
    for name in ["name", "message", "code"] {
        let get = native_fn(
            ctx,
            &format!("get {name}"),
            0,
            state,
            move |this, _args, _state, ctx| {
                let Some(obj) = this.as_object() else {
                    return Err(type_error("getter called on a non-object"));
                };
                let branded = obj
                    .get(JsString::from("__dom_exception"), ctx)
                    .map(|v| v.to_boolean())
                    .unwrap_or(false);
                if !branded {
                    return Err(type_error(
                        "getter called on a non-DOMException object",
                    ));
                }
                match name {
                    "code" => {
                        let n = obj
                            .get(JsString::from("__name"), ctx)
                            .ok()
                            .and_then(|v| v.to_string(ctx).ok())
                            .map(|s| s.to_std_string_lossy())
                            .unwrap_or_default();
                        Ok(BoaValue::from(dom_exception_code(&n) as f64))
                    }
                    key => {
                        let v = obj
                            .get(JsString::from(if key == "name" {
                                "__name"
                            } else {
                                "__message"
                            }), ctx)
                            .unwrap_or(BoaValue::undefined());
                        Ok(js_str(&v.to_string(ctx)?.to_std_string_lossy()))
                    }
                }
            },
        );
        define_accessor(&proto, name, Some(get), None, ctx)?;
    }
    Ok(proto)
}

/// `DOMException` (M175, WebIDL §4.4): `new DOMException(
/// message = "", name = "Error")`. Both arguments default on
/// missing / `undefined` (only `undefined` triggers the
/// default — `null` coerces to `"null"`, per WebIDL
/// `DOMString`). The 25 legacy `*_ERR` constants live on the
/// constructor (WebIDL constants: non-writable, enumerable,
/// non-configurable).
pub(crate) fn build_dom_exception_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    dom_exception_proto: &JsObject,
) -> Result<JsFunction, JsError> {
    let native = make_native(state, move |this, args, _state, ctx| {
        if !this_is_constructed(this) {
            return Err(type_error(
                "DOMException constructor must be called with 'new'",
            ));
        }
        let message = match args.get(0) {
            Some(v) if !v.is_undefined() => v.to_string(ctx)?.to_std_string_lossy(),
            _ => String::new(),
        };
        let name = match args.get(1) {
            Some(v) if !v.is_undefined() => v.to_string(ctx)?.to_std_string_lossy(),
            _ => "Error".to_string(),
        };
        construct_dom_exception(ctx, &name, &message)
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("DOMException")
        .length(0)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let _ = ctor_obj.set(
            js_string!("prototype"),
            dom_exception_proto.clone(),
            false,
            ctx,
        );
        let _ = dom_exception_proto.set(js_string!("constructor"), ctor.clone(), false, ctx);
        for (const_name, value) in DOM_EXCEPTION_CONSTANTS {
            let _ = define_data(
                &ctor_obj,
                const_name,
                BoaValue::from(value as f64),
                false,
                true,
                false,
                ctx,
            );
        }
    }
    Ok(ctor)
}

/// `MouseEvent.prototype` (M37): chains to `Event.prototype`
/// and adds the coordinate / button accessors, all reading the
/// mouse fields of `EventState` (plain events carry the
/// defaults and never reach these accessors — a plain event's
/// `clientX` stays `undefined`, as in Chrome). Stored in
/// `__veyra_refs` as `__mouse_event_proto`.
fn build_mouse_event_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    event_proto: &JsObject,
) -> Result<JsObject, JsError> {
    let proto = JsObject::from_proto_and_data(Some(event_proto.clone()), ());
    // One accessor per mouse field: the getter reads the shared
    // `EventState` (the same object the walk dispatches), so a
    // listener sees the values of the event being dispatched.
    let get = mouse_num_getter(ctx, state, "get clientX", |s| s.mouse_client_x)?;
    define_accessor(&proto, "clientX", Some(get), None, ctx)?;
    let get = mouse_num_getter(ctx, state, "get clientY", |s| s.mouse_client_y)?;
    define_accessor(&proto, "clientY", Some(get), None, ctx)?;
    let get = mouse_num_getter(ctx, state, "get screenX", |s| s.mouse_screen_x)?;
    define_accessor(&proto, "screenX", Some(get), None, ctx)?;
    let get = mouse_num_getter(ctx, state, "get screenY", |s| s.mouse_screen_y)?;
    define_accessor(&proto, "screenY", Some(get), None, ctx)?;
    let get = mouse_num_getter(ctx, state, "get button", |s| s.mouse_button as f64)?;
    define_accessor(&proto, "button", Some(get), None, ctx)?;
    let get = mouse_num_getter(ctx, state, "get buttons", |s| s.mouse_buttons as f64)?;
    define_accessor(&proto, "buttons", Some(get), None, ctx)?;
    // `detail` is the click count for mouse events (a NUMBER —
    // unlike `CustomEvent.detail`, which is any value). The
    // mouse prototype's accessor shadows nothing: mouse events
    // chain to `Event.prototype`, not `CustomEvent.prototype`.
    let get = mouse_num_getter(ctx, state, "get detail", |s| s.mouse_detail)?;
    define_accessor(&proto, "detail", Some(get), None, ctx)?;
    // M235: modifiers / movement / offset / page / x / y.
    for (name, pick) in [
        ("ctrlKey", 0usize),
        ("shiftKey", 1),
        ("altKey", 2),
        ("metaKey", 3),
    ] {
        let get = native_fn(ctx, &format!("get {name}"), 0, state, move |this, _args, _state, _ctx| {
            let event_state = this_event_state(this)?;
            let b = event_state.borrow();
            Ok(js_bool(match pick {
                0 => b.mouse_ctrl,
                1 => b.mouse_shift,
                2 => b.mouse_alt,
                _ => b.mouse_meta,
            }))
        });
        define_accessor(&proto, name, Some(get), None, ctx)?;
    }
    let get = mouse_num_getter(ctx, state, "get movementX", |s| s.mouse_movement_x)?;
    define_accessor(&proto, "movementX", Some(get), None, ctx)?;
    let get = mouse_num_getter(ctx, state, "get movementY", |s| s.mouse_movement_y)?;
    define_accessor(&proto, "movementY", Some(get), None, ctx)?;
    // `x` / `y` are aliases of clientX / clientY (spec).
    let get = mouse_num_getter(ctx, state, "get x", |s| s.mouse_client_x)?;
    define_accessor(&proto, "x", Some(get), None, ctx)?;
    let get = mouse_num_getter(ctx, state, "get y", |s| s.mouse_client_y)?;
    define_accessor(&proto, "y", Some(get), None, ctx)?;
    for (name, is_x, is_offset) in [
        ("offsetX", true, true),
        ("offsetY", false, true),
        ("pageX", true, false),
        ("pageY", false, false),
    ] {
        let get = native_fn(ctx, &format!("get {name}"), 0, state, move |this, _args, state, _ctx| {
            let event_state = this_event_state(this)?;
            let (stored, client, target) = {
                let b = event_state.borrow();
                let stored = match (is_offset, is_x) {
                    (true, true) => b.mouse_offset_x,
                    (true, false) => b.mouse_offset_y,
                    (false, true) => b.mouse_page_x,
                    (false, false) => b.mouse_page_y,
                };
                let client = if is_x { b.mouse_client_x } else { b.mouse_client_y };
                (stored, client, b.target.clone())
            };
            if let Some(v) = stored {
                return Ok(BoaValue::from(v));
            }
            if is_offset {
                // Relative to the target's border box (the
                // padding edge differs by the border width —
                // recorded remainder, same tier as clientWidth).
                if let Some(target) = target {
                    let hook = state.borrow().shared.borrow().layout_hook.clone();
                    if let Some(hook) = hook {
                        if let Some(rect) = hook(&target) {
                            let origin = if is_x { rect.0 } else { rect.1 } as f64;
                            return Ok(BoaValue::from(client - origin));
                        }
                    }
                }
                return Ok(BoaValue::from(client));
            }
            // page = client + document scroll.
            let scroll = crate::scroll_bindings::document_scroll(state);
            Ok(BoaValue::from(client + if is_x { scroll.0 } else { scroll.1 }))
        });
        define_accessor(&proto, name, Some(get), None, ctx)?;
    }
    set_method(&proto, ctx, state, "getModifierState", 1, |this, args, _state, ctx| {
        let event_state = this_event_state(this)?;
        let modifier = arg_string(args, 0, ctx)?;
        let b = event_state.borrow();
        Ok(js_bool(match modifier.as_str() {
            "Alt" => b.mouse_alt,
            "Control" => b.mouse_ctrl,
            "Shift" => b.mouse_shift,
            "Meta" => b.mouse_meta,
            _ => false,
        }))
    });
    let get = native_fn(ctx, "get relatedTarget", 0, state, |this, _args, state, ctx| {
        let event_state = this_event_state(this)?;
        let result = match event_state.borrow().mouse_related_target.clone() {
            Some(target) => Ok(BoaValue::from(wrap_node(&target, ctx, state))),
            None => Ok(BoaValue::null()),
        };
        result
    });
    define_accessor(&proto, "relatedTarget", Some(get), None, ctx)?;
    Ok(proto)
}

/// One numeric `MouseEvent` accessor: `field` reads the value
/// out of the shared `EventState` (a free function, not a
/// closure over `ctx` — the callers build seven of these in a
/// row and a `&mut Context`-capturing closure would not
/// re-borrow).
fn mouse_num_getter(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    name: &str,
    field: fn(&EventState) -> f64,
) -> Result<JsFunction, JsError> {
    Ok(native_fn(ctx, name, 0, state, move |this, _args, _state, _ctx| {
        let event_state = this_event_state(this)?;
        let value = field(&event_state.borrow());
        Ok(BoaValue::from(value))
    }))
}

/// The `MouseEvent` constructor: `new MouseEvent(type, init?)`
/// — like `Event` plus the `MouseEventInit` members
/// (`clientX` / `clientY`, `screenX` / `screenY` defaulting to
/// the client coordinates, `button` / `buttons`, `detail` as
/// the click count, `relatedTarget`). `isTrusted` is NOT set:
/// constructor-made events are untrusted per spec, and the
/// hit-target interceptor ignores them without a marker —
/// exactly the behaviour the plan relies on (never fake
/// `isTrusted`). `mouse_proto` is the `__mouse_event_proto`
/// object.
fn build_mouse_event_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    mouse_proto: &JsObject,
) -> Result<JsFunction, JsError> {
    let native = make_native(state, |this, args, state, ctx| {
        let proto = match get_from_refs(state, "__mouse_event_proto", ctx)
            .and_then(|v| v.as_object())
        {
            Some(proto) => proto,
            None => {
                return Err(type_error("MouseEvent prototype not installed"));
            }
        };
        if !this_is_constructed(this) {
            return Err(type_error("MouseEvent constructor requires 'new'"));
        }
        if args.is_empty() {
            return Err(type_error(
                "MouseEvent constructor requires a type argument",
            ));
        }
        let event_type = arg_string(args, 0, ctx)?;
        let (bubbles, cancelable, composed) = parse_event_init(args.get(1), ctx);
        let mut event_state = EventState::new(event_type, bubbles, cancelable, composed);
        if let Some(opts) = args.get(1).and_then(|v| v.as_object()) {
            let client_x = init_number(&opts, "clientX", ctx, 0.0);
            let client_y = init_number(&opts, "clientY", ctx, 0.0);
            event_state.mouse_client_x = client_x;
            event_state.mouse_client_y = client_y;
            // `screenX` / `screenY` default to the client
            // coordinates (one screen: the viewport).
            event_state.mouse_screen_x = init_number(&opts, "screenX", ctx, client_x);
            event_state.mouse_screen_y = init_number(&opts, "screenY", ctx, client_y);
            event_state.mouse_button = init_number(&opts, "button", ctx, 0.0) as i32;
            event_state.mouse_buttons = init_number(&opts, "buttons", ctx, 0.0).max(0.0) as u32;
            event_state.mouse_detail = init_number(&opts, "detail", ctx, 0.0);
            if let Ok(related) = opts.get(JsString::from("relatedTarget"), ctx) {
                event_state.mouse_related_target = value_to_node(&related);
            }
            // M235: modifiers / movement / offset / page.
            event_state.mouse_ctrl = init_bool(&opts, "ctrlKey", ctx);
            event_state.mouse_shift = init_bool(&opts, "shiftKey", ctx);
            event_state.mouse_alt = init_bool(&opts, "altKey", ctx);
            event_state.mouse_meta = init_bool(&opts, "metaKey", ctx);
            event_state.mouse_movement_x = init_number(&opts, "movementX", ctx, 0.0);
            event_state.mouse_movement_y = init_number(&opts, "movementY", ctx, 0.0);
            for (name, slot) in [
                ("offsetX", &mut event_state.mouse_offset_x),
                ("offsetY", &mut event_state.mouse_offset_y),
                ("pageX", &mut event_state.mouse_page_x),
                ("pageY", &mut event_state.mouse_page_y),
            ] {
                if let Ok(v) = opts.get(JsString::from(name), ctx) {
                    if !v.is_undefined() && !v.is_null() {
                        *slot = v.to_number(ctx).ok();
                    }
                }
            }
        }
        let event_state = Rc::new(RefCell::new(event_state));
        let obj = wrap_event_with_proto(event_state, &proto, ctx);
        set_event_view(&obj, args, ctx);
        Ok(BoaValue::from(obj))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("MouseEvent")
        .length(1)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let _ = ctor_obj.set(js_string!("prototype"), mouse_proto.clone(), false, ctx);
        let _ = mouse_proto.set(js_string!("constructor"), ctor.clone(), false, ctx);
    }
    Ok(ctor)
}

/// One string `KeyboardEvent` accessor: `field` reads the value
/// out of the shared `EventState` (the `mouse_num_getter` shape,
/// for strings).
fn kbd_str_getter(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    name: &str,
    field: fn(&EventState) -> &str,
) -> Result<JsFunction, JsError> {
    Ok(native_fn(ctx, name, 0, state, move |this, _args, _state, _ctx| {
        let event_state = this_event_state(this)?;
        let value = field(&event_state.borrow()).to_string();
        Ok(js_str(&value))
    }))
}

/// One boolean `KeyboardEvent` accessor.
fn kbd_bool_getter(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    name: &str,
    field: fn(&EventState) -> bool,
) -> Result<JsFunction, JsError> {
    Ok(native_fn(ctx, name, 0, state, move |this, _args, _state, _ctx| {
        let event_state = this_event_state(this)?;
        let value = field(&event_state.borrow());
        Ok(js_bool(value))
    }))
}

/// `KeyboardEvent.prototype` (M38): chains to
/// `Event.prototype` and adds the key / code / modifier
/// accessors, all reading the keyboard fields of `EventState`.
/// Plain events never reach these accessors, so a plain
/// event's `key` stays `undefined`, as in Chrome. Stored in
/// `__veyra_refs` as `__keyboard_event_proto`. `instanceof
/// Event` is true (the chain, not a separate `UIEvent` —
//  `UIEvent` does not exist in Veyra; recorded in the eval).
fn build_keyboard_event_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    event_proto: &JsObject,
) -> Result<JsObject, JsError> {
    let proto = JsObject::from_proto_and_data(Some(event_proto.clone()), ());
    let get = kbd_str_getter(ctx, state, "get key", |s| &s.keyboard_key)?;
    define_accessor(&proto, "key", Some(get), None, ctx)?;
    let get = kbd_str_getter(ctx, state, "get code", |s| &s.keyboard_code)?;
    define_accessor(&proto, "code", Some(get), None, ctx)?;
    let get = mouse_num_getter(ctx, state, "get keyCode", |s| s.keyboard_key_code as f64)?;
    define_accessor(&proto, "keyCode", Some(get), None, ctx)?;
    let get = mouse_num_getter(ctx, state, "get charCode", |s| s.keyboard_char_code as f64)?;
    define_accessor(&proto, "charCode", Some(get), None, ctx)?;
    // `which` is an alias of `keyCode` for keyboard events.
    let get = mouse_num_getter(ctx, state, "get which", |s| s.keyboard_key_code as f64)?;
    define_accessor(&proto, "which", Some(get), None, ctx)?;
    let get = mouse_num_getter(ctx, state, "get location", |s| s.keyboard_location as f64)?;
    define_accessor(&proto, "location", Some(get), None, ctx)?;
    let get = kbd_bool_getter(ctx, state, "get repeat", |s| s.keyboard_repeat)?;
    define_accessor(&proto, "repeat", Some(get), None, ctx)?;
    let get = kbd_bool_getter(ctx, state, "get ctrlKey", |s| s.keyboard_ctrl)?;
    define_accessor(&proto, "ctrlKey", Some(get), None, ctx)?;
    let get = kbd_bool_getter(ctx, state, "get shiftKey", |s| s.keyboard_shift)?;
    define_accessor(&proto, "shiftKey", Some(get), None, ctx)?;
    let get = kbd_bool_getter(ctx, state, "get altKey", |s| s.keyboard_alt)?;
    define_accessor(&proto, "altKey", Some(get), None, ctx)?;
    let get = kbd_bool_getter(ctx, state, "get metaKey", |s| s.keyboard_meta)?;
    define_accessor(&proto, "metaKey", Some(get), None, ctx)?;
    set_method(&proto, ctx, state, "getModifierState", 1, |this, args, _state, ctx| {
        let event_state = this_event_state(this)?;
        let modifier = arg_string(args, 0, ctx)?;
        let borrowed = event_state.borrow();
        let value = match modifier.as_str() {
            "Alt" => borrowed.keyboard_alt,
            "Control" => borrowed.keyboard_ctrl,
            "Shift" => borrowed.keyboard_shift,
            "Meta" => borrowed.keyboard_meta,
            // AltGraph / CapsLock / NumLock / ScrollLock / Fn /
            // Symbol / FnLock are never active in Veyra (no
            // keyboard layout table, no lock state).
            _ => false,
        };
        Ok(js_bool(value))
    });
    Ok(proto)
}

/// The `KeyboardEvent` constructor: `new KeyboardEvent(type,
/// init?)` — like `Event` plus the `KeyboardEventInit` members
/// (`key` / `code` / `keyCode` / `charCode` / `location` /
/// `repeat` / `ctrlKey` / `shiftKey` / `altKey` / `metaKey`).
/// `keyboard_proto` is the `__keyboard_event_proto` object.
fn build_keyboard_event_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    keyboard_proto: &JsObject,
) -> Result<JsFunction, JsError> {
    let native = make_native(state, |this, args, state, ctx| {
        let proto = match get_from_refs(state, "__keyboard_event_proto", ctx)
            .and_then(|v| v.as_object())
        {
            Some(proto) => proto,
            None => {
                return Err(type_error("KeyboardEvent prototype not installed"));
            }
        };
        if !this_is_constructed(this) {
            return Err(type_error("KeyboardEvent constructor requires 'new'"));
        }
        if args.is_empty() {
            return Err(type_error(
                "KeyboardEvent constructor requires a type argument",
            ));
        }
        let event_type = arg_string(args, 0, ctx)?;
        let (bubbles, cancelable, composed) = parse_event_init(args.get(1), ctx);
        let mut event_state = EventState::new(event_type, bubbles, cancelable, composed);
        if let Some(opts) = args.get(1).and_then(|v| v.as_object()) {
            event_state.keyboard_key = init_string(&opts, "key", ctx, "");
            event_state.keyboard_code = init_string(&opts, "code", ctx, "");
            event_state.keyboard_key_code = init_number(&opts, "keyCode", ctx, 0.0) as i32;
            event_state.keyboard_char_code = init_number(&opts, "charCode", ctx, 0.0) as i32;
            event_state.keyboard_location = init_number(&opts, "location", ctx, 0.0) as i32;
            event_state.keyboard_repeat = init_bool(&opts, "repeat", ctx);
            event_state.keyboard_ctrl = init_bool(&opts, "ctrlKey", ctx);
            event_state.keyboard_shift = init_bool(&opts, "shiftKey", ctx);
            event_state.keyboard_alt = init_bool(&opts, "altKey", ctx);
            event_state.keyboard_meta = init_bool(&opts, "metaKey", ctx);
        }
        let event_state = Rc::new(RefCell::new(event_state));
        let obj = wrap_event_with_proto(event_state, &proto, ctx);
        set_event_view(&obj, args, ctx);
        Ok(BoaValue::from(obj))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("KeyboardEvent")
        .length(1)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let _ = ctor_obj.set(js_string!("prototype"), keyboard_proto.clone(), false, ctx);
        let _ = keyboard_proto.set(js_string!("constructor"), ctor.clone(), false, ctx);
    }
    Ok(ctor)
}

/// `InputEvent.prototype` (M38): chains to `Event.prototype`
/// and adds `data` / `inputType` / `isComposing`, reading the
/// input fields of `EventState`. Stored in `__veyra_refs` as
/// `__input_event_proto`.
fn build_input_event_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    event_proto: &JsObject,
) -> Result<JsObject, JsError> {
    let proto = JsObject::from_proto_and_data(Some(event_proto.clone()), ());
    let get = native_fn(ctx, "get data", 0, state, |this, _args, _state, _ctx| {
        let event_state = this_event_state(this)?;
        let data = event_state.borrow().input_data.clone();
        match data {
            Some(data) => Ok(js_str(&data)),
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(&proto, "data", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get inputType", 0, state, |this, _args, _state, _ctx| {
        let event_state = this_event_state(this)?;
        let value = event_state.borrow().input_type.clone();
        Ok(js_str(&value))
    });
    define_accessor(&proto, "inputType", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get isComposing", 0, state, |this, _args, _state, _ctx| {
        let event_state = this_event_state(this)?;
        let value = event_state.borrow().input_composing;
        Ok(js_bool(value))
    });
    define_accessor(&proto, "isComposing", Some(get), None, ctx)?;
    Ok(proto)
}

/// The `InputEvent` constructor: `new InputEvent(type, init?)`
/// — like `Event` plus `data` (default `null`), `inputType`
/// (default `""`), `isComposing` (default `false`).
/// `input_proto` is the `__input_event_proto` object.
fn build_input_event_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    input_proto: &JsObject,
) -> Result<JsFunction, JsError> {
    let native = make_native(state, |this, args, state, ctx| {
        let proto = match get_from_refs(state, "__input_event_proto", ctx)
            .and_then(|v| v.as_object())
        {
            Some(proto) => proto,
            None => {
                return Err(type_error("InputEvent prototype not installed"));
            }
        };
        if !this_is_constructed(this) {
            return Err(type_error("InputEvent constructor requires 'new'"));
        }
        if args.is_empty() {
            return Err(type_error(
                "InputEvent constructor requires a type argument",
            ));
        }
        let event_type = arg_string(args, 0, ctx)?;
        let (bubbles, cancelable, composed) = parse_event_init(args.get(1), ctx);
        let mut event_state = EventState::new(event_type, bubbles, cancelable, composed);
        if let Some(opts) = args.get(1).and_then(|v| v.as_object()) {
            if let Ok(v) = opts.get(JsString::from("data"), ctx) {
                if !v.is_undefined() && !v.is_null() {
                    event_state.input_data =
                        Some(v.to_string(ctx).map(|s| s.to_std_string_lossy()).unwrap_or_default());
                }
            }
            event_state.input_type = init_string(&opts, "inputType", ctx, "");
            event_state.input_composing = init_bool(&opts, "isComposing", ctx);
        }
        let event_state = Rc::new(RefCell::new(event_state));
        let obj = wrap_event_with_proto(event_state, &proto, ctx);
        set_event_view(&obj, args, ctx);
        Ok(BoaValue::from(obj))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("InputEvent")
        .length(1)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let _ = ctor_obj.set(js_string!("prototype"), input_proto.clone(), false, ctx);
        let _ = input_proto.set(js_string!("constructor"), ctor.clone(), false, ctx);
    }
    Ok(ctor)
}

// ---------------------------------------------------------------------------
// Touch (M40)
// ---------------------------------------------------------------------------

/// JS projection of one touch point. Holds only a `TouchPoint`
/// (plain Rust data — the `target` is a `NodeRef`, like the node
/// fields `EventState` carries), so the empty `Trace` impl is
/// sound.
#[derive(Debug)]
pub(crate) struct TouchData {
    pub point: TouchPoint,
}

unsafe impl Trace for TouchData {
    custom_trace!(this, _mark, {});
}

impl Finalize for TouchData {}

impl JsData for TouchData {}

fn this_touch_point(this: &BoaValue) -> Result<TouchPoint, BoaError> {
    let Some(obj) = this.as_object() else {
        return Err(type_error("method called on a non-Touch object"));
    };
    let Some(data) = obj.downcast_ref::<TouchData>() else {
        return Err(type_error("method called on a non-Touch object"));
    };
    Ok(data.point.clone())
}

/// Wrap a `TouchPoint` as a JS `Touch` object (prototype
/// `__touch_proto`). The object is NOT stored in `__veyra_refs`:
/// the `TouchEvent` accessors build fresh ones on every read,
/// and the `Touch` constructor returns one directly — identity
/// across reads is not promised (Chrome gives distinct objects
/// per `touches` access too).
pub(crate) fn wrap_touch(point: &TouchPoint, ctx: &mut Context, state: &Rc<RefCell<HostState>>) -> JsObject {
    let proto = match get_from_refs(state, "__touch_proto", ctx).and_then(|v| v.as_object()) {
        Some(proto) => proto,
        None => panic!("touch prototype not installed"),
    };
    ObjectInitializer::with_native_data_and_proto(TouchData { point: point.clone() }, proto, ctx)
        .build()
}

/// A JS array of `Touch` objects for one touch list (used by the
/// `TouchEvent.prototype` accessors).
fn wrap_touch_list(
    points: &[TouchPoint],
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> BoaValue {
    let values: Vec<BoaValue> = points
        .iter()
        .map(|p| BoaValue::from(wrap_touch(p, ctx, state)))
        .collect();
    BoaValue::from(JsArray::from_iter(values, ctx))
}

/// A JS value as a `TouchPoint`: a `Touch` instance unwraps to
/// its data; a plain object is converted like a `TouchInit`
/// dict — deliberately LOOSER than Chrome (which throws for a
/// non-`Touch` entry): the driver's injected `dispatchEvent`
/// maps dicts through `new Touch({...})` first, but page code
/// calling `new TouchEvent(type, { touches: [{...}] })` with
/// raw dicts still gets working touches instead of a throw.
/// Anything else (number, string, ...) is a TypeError.
fn value_to_touch(value: &BoaValue, ctx: &mut Context) -> Result<TouchPoint, BoaError> {
    let Some(obj) = value.as_object() else {
        return Err(type_error("touch list entry is not a Touch"));
    };
    if let Some(data) = obj.downcast_ref::<TouchData>() {
        return Ok(data.point.clone());
    }
    let mut point = TouchPoint::default();
    point.identifier = init_number(&obj, "identifier", ctx, 0.0) as i64;
    if let Ok(v) = obj.get(JsString::from("target"), ctx) {
        point.target = value_to_node(&v);
    }
    point.client_x = init_number(&obj, "clientX", ctx, 0.0);
    point.client_y = init_number(&obj, "clientY", ctx, 0.0);
    point.page_x = init_number(&obj, "pageX", ctx, 0.0);
    point.page_y = init_number(&obj, "pageY", ctx, 0.0);
    point.screen_x = init_number(&obj, "screenX", ctx, 0.0);
    point.screen_y = init_number(&obj, "screenY", ctx, 0.0);
    point.radius_x = init_number(&obj, "radiusX", ctx, 1.0);
    point.radius_y = init_number(&obj, "radiusY", ctx, 1.0);
    point.rotation_angle = init_number(&obj, "rotationAngle", ctx, 0.0);
    point.force = init_number(&obj, "force", ctx, 1.0);
    Ok(point)
}

/// One touch list out of a `TouchEventInit` dict: absent /
/// `undefined` / `null` → empty; anything else must be an
/// array-like of `Touch` instances or dicts.
fn init_touch_list(
    obj: &JsObject,
    name: &str,
    ctx: &mut Context,
) -> Result<Vec<TouchPoint>, BoaError> {
    let value = match obj.get(JsString::from(name), ctx) {
        Ok(v) if !v.is_undefined() && !v.is_null() => v,
        _ => return Ok(Vec::new()),
    };
    let Some(list) = value.as_object() else {
        return Err(type_error(format!(
            "TouchEvent init '{name}' is not an array"
        )));
    };
    let len = match list.get(JsString::from("length"), ctx) {
        Ok(v) => v.to_number(ctx).unwrap_or(0.0).max(0.0) as usize,
        Err(_) => 0,
    };
    let mut out = Vec::with_capacity(len.min(64));
    for i in 0..len {
        let item = list
            .get(JsString::from(i.to_string()), ctx)
            .map_err(|_| type_error(format!("TouchEvent init '{name}' is not an array")))?;
        out.push(value_to_touch(&item, ctx)?);
    }
    Ok(out)
}

/// `TouchEventInit` dispatch flags: unlike `parse_event_init`
/// (which defaults to false), the spec default for touch events
/// is bubbles + cancelable + composed ALL true.
fn parse_touch_event_init(arg: Option<&BoaValue>, ctx: &mut Context) -> (bool, bool, bool) {
    let Some(obj) = arg.and_then(|v| v.as_object()) else {
        return (true, true, true);
    };
    let mut get = |name: &str| match obj.get(JsString::from(name), ctx) {
        Ok(v) if !v.is_undefined() => v.to_boolean(),
        _ => true,
    };
    (get("bubbles"), get("cancelable"), get("composed"))
}

/// `Touch.prototype` (M40): a standalone prototype (NOT an
/// `Event` — `Touch` is not an event type) with read-only
/// getters for every `Touch` field. Stored in `__veyra_refs` as
/// `__touch_proto`.
fn build_touch_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let proto = JsObject::from_proto_and_data(None, ());
    // `identifier` is read off the `TouchData`, not the
    // `EventState` — a dedicated getter (the `mouse_num_getter`
    // shape cannot reach it).
    let get = native_fn(ctx, "get identifier", 0, state, |this, _args, _state, _ctx| {
        let point = this_touch_point(this)?;
        Ok(BoaValue::from(point.identifier as f64))
    });
    define_accessor(&proto, "identifier", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get target", 0, state, |this, _args, state, ctx| {
        let point = this_touch_point(this)?;
        match point.target {
            Some(target) => Ok(BoaValue::from(wrap_node(&target, ctx, state))),
            None => Ok(BoaValue::null()),
        }
    });
    define_accessor(&proto, "target", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get clientX", 0, state, |this, _args, _state, _ctx| {
        Ok(BoaValue::from(this_touch_point(this)?.client_x))
    });
    define_accessor(&proto, "clientX", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get clientY", 0, state, |this, _args, _state, _ctx| {
        Ok(BoaValue::from(this_touch_point(this)?.client_y))
    });
    define_accessor(&proto, "clientY", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get pageX", 0, state, |this, _args, _state, _ctx| {
        Ok(BoaValue::from(this_touch_point(this)?.page_x))
    });
    define_accessor(&proto, "pageX", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get pageY", 0, state, |this, _args, _state, _ctx| {
        Ok(BoaValue::from(this_touch_point(this)?.page_y))
    });
    define_accessor(&proto, "pageY", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get screenX", 0, state, |this, _args, _state, _ctx| {
        Ok(BoaValue::from(this_touch_point(this)?.screen_x))
    });
    define_accessor(&proto, "screenX", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get screenY", 0, state, |this, _args, _state, _ctx| {
        Ok(BoaValue::from(this_touch_point(this)?.screen_y))
    });
    define_accessor(&proto, "screenY", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get radiusX", 0, state, |this, _args, _state, _ctx| {
        Ok(BoaValue::from(this_touch_point(this)?.radius_x))
    });
    define_accessor(&proto, "radiusX", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get radiusY", 0, state, |this, _args, _state, _ctx| {
        Ok(BoaValue::from(this_touch_point(this)?.radius_y))
    });
    define_accessor(&proto, "radiusY", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get rotationAngle", 0, state, |this, _args, _state, _ctx| {
        Ok(BoaValue::from(this_touch_point(this)?.rotation_angle))
    });
    define_accessor(&proto, "rotationAngle", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get force", 0, state, |this, _args, _state, _ctx| {
        Ok(BoaValue::from(this_touch_point(this)?.force))
    });
    define_accessor(&proto, "force", Some(get), None, ctx)?;
    Ok(proto)
}

/// The `Touch` constructor: `new Touch(init)` — `identifier`
/// and `target` are REQUIRED (missing → TypeError, per spec);
/// every other member has the plan defaults (coords 0,
/// radius 1, rotation 0, force 1). The driver's injected
/// `dispatchEvent` "touch" case calls exactly this shape
/// (`new Touch({ ...t, target })`), so the constructor must
/// accept a plain dict — not just `Touch` instances.
fn build_touch_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    touch_proto: &JsObject,
) -> Result<JsFunction, JsError> {
    let native = make_native(state, |this, args, state, ctx| {
        let proto = match get_from_refs(state, "__touch_proto", ctx).and_then(|v| v.as_object())
        {
            Some(proto) => proto,
            None => {
                return Err(type_error("Touch prototype not installed"));
            }
        };
        if !this_is_constructed(this) {
            return Err(type_error("Touch constructor requires 'new'"));
        }
        let Some(opts) = args.first().and_then(|v| v.as_object()) else {
            return Err(type_error("Touch constructor requires an init argument"));
        };
        let identifier = match opts.get(JsString::from("identifier"), ctx) {
            Ok(v) if !v.is_undefined() => v.to_number(ctx).unwrap_or(0.0) as i64,
            _ => {
                return Err(type_error(
                    "Touch constructor requires 'identifier'",
                ));
            }
        };
        let target = match opts.get(JsString::from("target"), ctx) {
            Ok(v) if !v.is_undefined() && !v.is_null() => match value_to_node(&v) {
                Some(node) => Some(node),
                None => {
                    return Err(type_error("Touch target is not a DOM node"));
                }
            },
            _ => {
                return Err(type_error("Touch constructor requires 'target'"));
            }
        };
        let mut point = TouchPoint::default();
        point.identifier = identifier;
        point.target = target;
        point.client_x = init_number(&opts, "clientX", ctx, 0.0);
        point.client_y = init_number(&opts, "clientY", ctx, 0.0);
        point.page_x = init_number(&opts, "pageX", ctx, 0.0);
        point.page_y = init_number(&opts, "pageY", ctx, 0.0);
        point.screen_x = init_number(&opts, "screenX", ctx, 0.0);
        point.screen_y = init_number(&opts, "screenY", ctx, 0.0);
        point.radius_x = init_number(&opts, "radiusX", ctx, 1.0);
        point.radius_y = init_number(&opts, "radiusY", ctx, 1.0);
        point.rotation_angle = init_number(&opts, "rotationAngle", ctx, 0.0);
        point.force = init_number(&opts, "force", ctx, 1.0);
        Ok(BoaValue::from(
            ObjectInitializer::with_native_data_and_proto(
                TouchData { point },
                proto,
                ctx,
            )
            .build(),
        ))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("Touch")
        .length(1)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let _ = ctor_obj.set(js_string!("prototype"), touch_proto.clone(), false, ctx);
        let _ = touch_proto.set(js_string!("constructor"), ctor.clone(), false, ctx);
    }
    Ok(ctor)
}

/// `TouchEvent.prototype` (M40): chains to `Event.prototype`
/// and adds the three touch-list accessors (fresh JS Arrays of
/// `Touch` objects, built from the `EventState` lists on every
/// read) plus the modifier flags. Stored in `__veyra_refs` as
/// `__touch_event_proto`. `instanceof Event` is true (the
/// chain, not a separate `UIEvent` — `UIEvent` does not exist
/// in Veyra; recorded in the eval).
fn build_touch_event_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    event_proto: &JsObject,
) -> Result<JsObject, JsError> {
    let proto = JsObject::from_proto_and_data(Some(event_proto.clone()), ());
    let get = native_fn(ctx, "get touches", 0, state, |this, _args, state, ctx| {
        let event_state = this_event_state(this)?;
        let points = event_state.borrow().touch_touches.clone();
        Ok(wrap_touch_list(&points, ctx, state))
    });
    define_accessor(&proto, "touches", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get targetTouches", 0, state, |this, _args, state, ctx| {
        let event_state = this_event_state(this)?;
        let points = event_state.borrow().touch_target_touches.clone();
        Ok(wrap_touch_list(&points, ctx, state))
    });
    define_accessor(&proto, "targetTouches", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get changedTouches", 0, state, |this, _args, state, ctx| {
        let event_state = this_event_state(this)?;
        let points = event_state.borrow().touch_changed_touches.clone();
        Ok(wrap_touch_list(&points, ctx, state))
    });
    define_accessor(&proto, "changedTouches", Some(get), None, ctx)?;
    let get = kbd_bool_getter(ctx, state, "get altKey", |s| s.touch_alt_key)?;
    define_accessor(&proto, "altKey", Some(get), None, ctx)?;
    let get = kbd_bool_getter(ctx, state, "get ctrlKey", |s| s.touch_ctrl_key)?;
    define_accessor(&proto, "ctrlKey", Some(get), None, ctx)?;
    let get = kbd_bool_getter(ctx, state, "get metaKey", |s| s.touch_meta_key)?;
    define_accessor(&proto, "metaKey", Some(get), None, ctx)?;
    let get = kbd_bool_getter(ctx, state, "get shiftKey", |s| s.touch_shift_key)?;
    define_accessor(&proto, "shiftKey", Some(get), None, ctx)?;
    Ok(proto)
}

/// The `TouchEvent` constructor: `new TouchEvent(type, init?)`
/// — dispatch flags default to bubbles + cancelable + composed
/// ALL true (spec default, unlike plain `Event`); the three
/// touch lists default to empty arrays and accept `Touch`
/// instances or plain dicts (see `value_to_touch`). The
/// driver's injected `dispatchEvent` "touch" case builds
/// exactly this (`new TouchEvent(type, eventInit)` with the
/// lists already mapped through `new Touch(...)`).
fn build_touch_event_constructor(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    touch_event_proto: &JsObject,
) -> Result<JsFunction, JsError> {
    let native = make_native(state, |this, args, state, ctx| {
        let proto = match get_from_refs(state, "__touch_event_proto", ctx)
            .and_then(|v| v.as_object())
        {
            Some(proto) => proto,
            None => {
                return Err(type_error("TouchEvent prototype not installed"));
            }
        };
        if !this_is_constructed(this) {
            return Err(type_error("TouchEvent constructor requires 'new'"));
        }
        if args.is_empty() {
            return Err(type_error(
                "TouchEvent constructor requires a type argument",
            ));
        }
        let event_type = arg_string(args, 0, ctx)?;
        let (bubbles, cancelable, composed) = parse_touch_event_init(args.get(1), ctx);
        let mut event_state = EventState::new(event_type, bubbles, cancelable, composed);
        if let Some(opts) = args.get(1).and_then(|v| v.as_object()) {
            event_state.touch_touches = init_touch_list(&opts, "touches", ctx)?;
            event_state.touch_target_touches = init_touch_list(&opts, "targetTouches", ctx)?;
            event_state.touch_changed_touches =
                init_touch_list(&opts, "changedTouches", ctx)?;
            event_state.touch_alt_key = init_bool(&opts, "altKey", ctx);
            event_state.touch_ctrl_key = init_bool(&opts, "ctrlKey", ctx);
            event_state.touch_meta_key = init_bool(&opts, "metaKey", ctx);
            event_state.touch_shift_key = init_bool(&opts, "shiftKey", ctx);
        }
        let event_state = Rc::new(RefCell::new(event_state));
        let obj = wrap_event_with_proto(event_state, &proto, ctx);
        set_event_view(&obj, args, ctx);
        Ok(BoaValue::from(obj))
    });
    let ctor = FunctionObjectBuilder::new(ctx.realm(), native)
        .name("TouchEvent")
        .length(1)
        .constructor(true)
        .build();
    if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
        let _ = ctor_obj.set(js_string!("prototype"), touch_event_proto.clone(), false, ctx);
        let _ = touch_event_proto.set(js_string!("constructor"), ctor.clone(), false, ctx);
    }
    Ok(ctor)
}

/// `navigator` (M40, extended M134): a plain object with three
/// getters — `maxTouchPoints` over `HostState::max_touch_points`
/// (0 when touch emulation is off, N when on), `userAgent` (M134)
/// and `platform` (M134). `userAgent` is the ONE shared identity
/// (`VEYRA_USER_AGENT`, veyra-core): the same string the engine
/// sends on the wire and reports over CDP `Browser.getVersion` —
/// never a copied literal, never a spoofed Chrome string.
/// `platform` is a truthful host-derived value (see
/// `navigator_platform` below). Nothing else is exposed.
pub(crate) fn navigator_platform() -> String {
    // `navigator.platform` (M134): Chrome's legacy shape
    // (`"Linux x86_64"`, `"Linux aarch64"`, `"Win32"`,
    // `"MacIntel"`), derived from `std::env::consts::{OS, ARCH}`
    // at compile time — never a hardcoded literal, never spoofed.
    // Android is a Linux kernel, so it reports `"Linux"` like
    // Chrome on Android does.
    let os = match std::env::consts::OS {
        "linux" | "android" => "Linux",
        "macos" => "Macos",
        "windows" => "Windows",
        other => other,
    };
    format!("{} {}", os, std::env::consts::ARCH)
}

/// M139: `navigator.userAgentData` (User-Agent Client Hints
/// — truth-first per M134, no Chrome spoofing). A FRESH object
/// per access (the `navigator` pattern, not an identity-stable
/// proxy like `classList`): `brands` is `[{brand: "Veyra",
/// version: "0"}]` (the UA string `Veyra/0.1 …` → major
/// version `"0"`), `mobile` is `false`, `platform` is the
/// spec value derived from the host OS (`"Linux"` here).
/// `getHighEntropyValues(hints)` returns a Promise resolving
/// to a `UADataValues` dict: the low-entropy `brands` /
/// `mobile` / `platform` always, plus each REQUESTED known
/// hint (`platform`, `platformVersion`, `architecture`,
/// `model`, `uaFullVersion`, `bitness`). Unknown hints are
/// ignored; newer hints (`formFactors`, `wow64`, …) are a
/// follow-up, not built here.
///
/// The values are derived from the host (`std::env::consts`,
/// the M134 pattern) — never hardcoded literals — so the
/// same code stays truthful on another target: `platform`
/// is the UA-CH spec value (`"Linux"` / `"macOS"` /
/// `"Windows"`), `architecture` the spec value (`"x86"` /
/// `"arm"`), `bitness` from the pointer width.
fn ua_data_platform() -> &'static str {
    match std::env::consts::OS {
        "linux" | "android" => "Linux",
        "macos" => "macOS",
        "windows" => "Windows",
        _ => "Linux",
    }
}

fn ua_data_architecture() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" | "x86" => "x86",
        "aarch64" | "arm" => "arm",
        _ => "",
    }
}

fn ua_data_bitness() -> &'static str {
    if std::mem::size_of::<usize>() == 8 {
        "64"
    } else {
        "32"
    }
}

fn build_user_agent_data(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let ua = ObjectInitializer::new(ctx).build();
    let brand = ObjectInitializer::new(ctx).build();
    brand
        .set(js_string!("brand"), js_str("Veyra"), false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    brand
        .set(js_string!("version"), js_str("0"), false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    let brands = BoaValue::from(JsArray::from_iter([BoaValue::from(brand)], ctx));
    ua.set(js_string!("brands"), brands, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    ua.set(js_string!("mobile"), BoaValue::from(false), false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    ua.set(js_string!("platform"), js_str(ua_data_platform()), false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    set_method(
        &ua,
        ctx,
        state,
        "getHighEntropyValues",
        1,
        |_this, args, state, ctx| {
            // WebIDL: `hints` is a required `sequence<DOMString>`.
            let Some(hints) = args.first() else {
                return Err(type_error(
                    "Failed to execute 'getHighEntropyValues' on 'NavigatorUAData': 1 argument required, but only 0 present.",
                ));
            };
            let Some(hints_obj) = hints.as_object() else {
                return Err(type_error(
                    "Failed to execute 'getHighEntropyValues' on 'NavigatorUAData': parameter 1 is not of type 'sequence'.",
                ));
            };
            // Array-like read (length + indexed gets): a real
            // array, an array-like, or a string (whose characters
            // are each an unknown hint, ignored — like WebIDL
            // sequence conversion). Capped: there are ~6 known
            // hints; anything past 64 entries cannot name a new
            // one and is skipped, not looped over.
            let len = hints_obj
                .get(js_string!("length"), ctx)
                .ok()
                .and_then(|v| v.as_number())
                .unwrap_or(0.0)
                .clamp(0.0, 64.0) as usize;
            let mut want: Vec<String> = Vec::new();
            for i in 0..len {
                if let Ok(v) = hints_obj.get(JsString::from(i.to_string()), ctx) {
                    if let Ok(s) = v.to_string(ctx) {
                        want.push(s.to_std_string_lossy());
                    }
                }
            }
            let out = ObjectInitializer::new(ctx).build();
            // Low-entropy values are always present in the dict.
            let brand = ObjectInitializer::new(ctx).build();
            brand.set(js_string!("brand"), js_str("Veyra"), false, ctx)?;
            brand.set(js_string!("version"), js_str("0"), false, ctx)?;
            out.set(
                js_string!("brands"),
                BoaValue::from(JsArray::from_iter([BoaValue::from(brand)], ctx)),
                false,
                ctx,
            )?;
            out.set(js_string!("mobile"), BoaValue::from(false), false, ctx)?;
            out.set(js_string!("platform"), js_str(ua_data_platform()), false, ctx)?;
            for hint in want {
                match hint.as_str() {
                    "platform" => {
                        out.set(js_string!("platform"), js_str(ua_data_platform()), false, ctx)?;
                    }
                    // Unknown to the engine — honestly empty.
                    "platformVersion" => {
                        out.set(js_string!("platformVersion"), js_str(""), false, ctx)?;
                    }
                    "architecture" => {
                        out.set(
                            js_string!("architecture"),
                            js_str(ua_data_architecture()),
                            false,
                            ctx,
                        )?;
                    }
                    // Desktop: no model.
                    "model" => {
                        out.set(js_string!("model"), js_str(""), false, ctx)?;
                    }
                    "uaFullVersion" => {
                        out.set(js_string!("uaFullVersion"), js_str("0.1"), false, ctx)?;
                    }
                    "bitness" => {
                        out.set(js_string!("bitness"), js_str(ua_data_bitness()), false, ctx)?;
                    }
                    // Unknown hint (incl. `formFactors`, `wow64`):
                    // ignored per spec.
                    _ => {}
                }
            }
            let (promise, id) = deferred_promise(ctx, state)?;
            resolve_deferred(ctx, state, id, BoaValue::from(out));
            Ok(promise)
        },
    );
    Ok(ua)
}

fn build_navigator(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let nav = ObjectInitializer::new(ctx).build();
    let get = native_fn(ctx, "get maxTouchPoints", 0, state, |_this, _args, state, _ctx| {
        Ok(BoaValue::from(
            state.borrow().shared.borrow().max_touch_points.get() as f64,
        ))
    });
    define_accessor(&nav, "maxTouchPoints", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get onLine", 0, state, |_this, _args, state, _ctx| {
        Ok(BoaValue::from(!state.borrow().shared.borrow().offline.get()))
    });
    define_accessor(&nav, "onLine", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get userAgent", 0, state, |_this, _args, state, _ctx| {
        // M249: BiDi user-agent override wins over the wire
        // identity constant when set.
        let over = state.borrow().shared.borrow().user_agent_override.borrow().clone();
        Ok(js_str(over.as_deref().unwrap_or(VEYRA_USER_AGENT)))
    });
    define_accessor(&nav, "userAgent", Some(get), None, ctx)?;
    let get = native_fn(ctx, "get platform", 0, state, |_this, _args, _state, _ctx| {
        Ok(js_str(&navigator_platform()))
    });
    define_accessor(&nav, "platform", Some(get), None, ctx)?;
    // M139: `navigator.userAgentData` — a fresh object per
    // access (see `build_user_agent_data`).
    let get = native_fn(ctx, "get userAgentData", 0, state, |_this, _args, state, ctx| {
        match build_user_agent_data(ctx, state) {
            Ok(obj) => Ok(BoaValue::from(obj)),
            Err(e) => Err(type_error(e.message)),
        }
    });
    define_accessor(&nav, "userAgentData", Some(get), None, ctx)?;
    // M147: `navigator.clipboard` — a fresh object per access
    // (see `build_clipboard`), like `userAgentData`. M203:
    // secure-context + Permissions-Policy + writer-origin
    // checks live in `build_clipboard`.
    let get = native_fn(ctx, "get clipboard", 0, state, |_this, _args, state, ctx| {
        match build_clipboard(ctx, state) {
            Ok(obj) => Ok(BoaValue::from(obj)),
            Err(e) => Err(type_error(e.message)),
        }
    });
    define_accessor(&nav, "clipboard", Some(get), None, ctx)?;
    Ok(nav)
}

/// The document's serialized origin for clipboard
/// attribution (M203): `None` for opaque origins — including
/// a sandboxed document without `allow-same-origin`, whose
/// URL origin must not be trusted (the `storage_store`
/// rule).
pub(crate) fn clipboard_origin(state: &Rc<RefCell<HostState>>) -> Option<String> {
    let borrowed = state.borrow();
    let shared = borrowed.shared.borrow();
    if shared
        .sandbox
        .is_some_and(|flags| !flags.allow_same_origin)
    {
        return None;
    }
    shared.document_url.as_deref().and_then(origin_of)
}

/// `navigator.clipboard` (M147): a fresh `Clipboard`-shaped
/// object per access, with `readText()` / `writeText(text)`
/// returning Promises over the per-browser-context store in
/// `SharedDocState.clipboard` (installed by the engine; `None`
/// in a bare runtime, where `readText()` resolves `""`).
///
/// M203 (A200-H6): both methods require a secure context
/// (the ONE definition, A200-M9) and pass Permissions-Policy
/// (M201); violations reject `NotAllowedError`. The writer's
/// origin is recorded in the store: reading ANOTHER origin's
/// text rejects `NotAllowedError` unless that reader origin
/// holds a `clipboard-read` grant (automation
/// `Browser.grantPermissions` → `Engine::grant_permissions`;
/// same-origin read/write needs no grant, matching the
/// Playwright flow). Oversized writes reject
/// `QuotaExceededError`.
fn build_clipboard(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<JsObject, JsError> {
    let clip = ObjectInitializer::new(ctx).build();
    set_method(&clip, ctx, state, "readText", 0, |_this, _args, state, ctx| {
        if !is_secure_context(state) {
            return reject_dom_exception(
                ctx,
                "NotAllowedError",
                "clipboard-read requires a secure context",
            );
        }
        // M201 H3: Permissions-Policy clipboard-read.
        {
            let borrowed = state.borrow();
            let shared = borrowed.shared.borrow();
            let doc = shared.document_url.clone().unwrap_or_default();
            if !shared.policy.allows_permission("clipboard-read", &doc) {
                return reject_dom_exception(
                    ctx,
                    "NotAllowedError",
                    "clipboard-read blocked by Permissions-Policy",
                );
            }
        }
        let reader = clipboard_origin(state);
        let store = state.borrow().shared.borrow().clipboard.clone();
        let Some(store) = store else {
            return promise_resolve(ctx, js_str(""));
        };
        let store = store.borrow();
        if !store.can_read(reader.as_deref()) {
            return reject_dom_exception(
                ctx,
                "NotAllowedError",
                "clipboard-read: text was written by another origin and no clipboard-read permission is granted",
            );
        }
        promise_resolve(ctx, js_str(&store.text))
    });
    set_method(&clip, ctx, state, "writeText", 1, |_this, args, state, ctx| {
        if !is_secure_context(state) {
            return reject_dom_exception(
                ctx,
                "NotAllowedError",
                "clipboard-write requires a secure context",
            );
        }
        {
            let borrowed = state.borrow();
            let shared = borrowed.shared.borrow();
            let doc = shared.document_url.clone().unwrap_or_default();
            if !shared.policy.allows_permission("clipboard-write", &doc) {
                return reject_dom_exception(
                    ctx,
                    "NotAllowedError",
                    "clipboard-write blocked by Permissions-Policy",
                );
            }
        }
        // WebIDL `DOMString` coercion: `writeText(123)` stores
        // `"123"` (`arg_string` coerces via `to_string`).
        let text = arg_string(args, 0, ctx)?;
        if text.len() > crate::runtime::MAX_CLIPBOARD_BYTES {
            return reject_dom_exception(
                ctx,
                "QuotaExceededError",
                "clipboard-write: text exceeds the clipboard size cap",
            );
        }
        let writer = clipboard_origin(state);
        if let Some(store) = state.borrow().shared.borrow().clipboard.clone() {
            let mut store = store.borrow_mut();
            store.text = text;
            store.writer_origin = writer;
        }
        promise_resolve(ctx, BoaValue::undefined())
    });
    Ok(clip)
}

// ---------------------------------------------------------------------------
// Web Storage (`localStorage` / `sessionStorage`, M49)
// ---------------------------------------------------------------------------

/// The JS name of one storage area (for error messages).
fn storage_name(kind: StorageKind) -> &'static str {
    match kind {
        StorageKind::Local => "localStorage",
        StorageKind::Session => "sessionStorage",
    }
}

/// Resolve the `Store` for one storage area (M49): the
/// document's origin from `HostState::document_url` (opaque →
/// `None`), then the installed hook. Errors are the binding's
/// `TypeError`s — no hook → "no storage hook installed", opaque
/// origin → "SecurityError: ..." — never a silently wrong empty
/// store. The hook is cloned out of the borrow before it is
/// called, so no `RefCell` borrow is held across the call.
fn storage_store(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    kind: StorageKind,
) -> Result<Rc<RefCell<Store>>, BoaError> {
    let (hook, origin) = {
        let borrowed = state.borrow();
        let shared = borrowed.shared.borrow();
        let origin = if shared
            .sandbox
            .is_some_and(|flags| !flags.allow_same_origin)
        {
            None
        } else {
            shared
                .document_url
                .as_deref()
                .and_then(origin_of)
                .map(|s| s.to_string())
        };
        (shared.storage_hook.clone(), origin)
    };
    let Some(origin) = origin else {
        return Err(throw_dom_exception(ctx, "SecurityError", &format!("{} is not available for opaque origins", storage_name(kind))));
    };
    let Some(hook) = hook else {
        return Err(type_error(format!(
            "{} requires a storage engine (no storage hook installed)",
            storage_name(kind)
        )));
    };
    Ok(hook(kind, &origin))
}

/// Native data on a storage proxy's TARGET (M49): the shared
/// `HostState` (so the traps can re-resolve the store via the
/// hook on every call — the traps and the proto methods then
/// always agree, including after `Engine::clear_data` swaps
/// the map entry) + which area this proxy is. The empty `Trace`
/// is sound on the same justification as `make_native`'s
/// closure (see the module doc): `HostState` holds no
/// GC-managed pointer that is not reachable from the realm's
/// own roots (`__veyra_refs`, the DOM), and the data lives
/// exactly as long as its realm — Boa's `force_collect` runs
/// only when a realm is being torn down (M47 Phase 4), never
/// mid-realm.
pub(crate) struct StorageTrapData {
    pub state: Rc<RefCell<HostState>>,
    pub kind: StorageKind,
}

unsafe impl Trace for StorageTrapData {
    custom_trace!(this, _mark, {});
}

impl Finalize for StorageTrapData {}

impl JsData for StorageTrapData {}

/// The storage instance for one area (M49): a `Proxy` whose
/// target carries `StorageTrapData` and whose prototype is the
/// per-kind storage proto, kept in `__veyra_refs`
/// (identity-stable: `localStorage === localStorage`). The
/// origin is checked BEFORE the object is handed out, so an
/// opaque origin throws on access instead of receiving a
/// useless object. The proxy is built lazily on first access
/// in the realm (the hook is installed by the engine after
/// the runtime is created, so it cannot be built in
/// `install_globals`); the traps read the LIVE store on every
/// operation, so keys stored before this realm was created
/// (reload — the store outlives the realm) are visible to
/// `Object.keys` with no sync step, and a key stored by
/// another tab appears as soon as this realm next looks (the
/// missing `storage` event is still out of scope — there is
/// no push notification, only fresh reads).
fn storage_instance(
    state: &Rc<RefCell<HostState>>,
    kind: StorageKind,
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let origin = state
        .borrow()
        .shared.borrow()
        .document_url
        .clone()
        .and_then(|u| origin_of(&u));
    if origin.is_none() {
        return Err(throw_dom_exception(ctx, "SecurityError", &format!("{} is not available for opaque origins", storage_name(kind))));
    }
    let key = match kind {
        StorageKind::Local => "__local_storage",
        StorageKind::Session => "__session_storage",
    };
    if let Some(obj) = get_from_refs(state, key, ctx).and_then(|v| v.as_object()) {
        return Ok(BoaValue::from(obj));
    }
    let proxy = build_storage_proxy(state, kind, ctx)?;
    store_in_refs(state, key, BoaValue::from(proxy.clone()), ctx);
    Ok(BoaValue::from(proxy))
}

/// Build the storage proxy for one area (M49): resolve the
/// store once (opaque origin throws here, fail closed — the
/// entry is created on first use, as in `storage_store`),
/// take the per-kind proto from `__veyra_refs`, wrap a target
/// carrying the trap data, and build the proxy with the six
/// traps below. The store itself is NOT baked into the trap
/// data — the traps re-resolve it per call. The target has NO
/// own properties (methods + `length` live on the proto), so
/// the traps' proxy invariants are trivial: no
/// non-configurable own properties, target stays extensible.
fn build_storage_proxy(
    state: &Rc<RefCell<HostState>>,
    kind: StorageKind,
    ctx: &mut Context,
) -> Result<JsObject, BoaError> {
    // Resolve now for the fail-closed throw (and first-use
    // entry creation); the returned `Rc` is deliberately
    // dropped — the traps re-resolve per call.
    storage_store(ctx, state, kind)?;
    let proto_key = match kind {
        StorageKind::Local => "__local_storage_proto",
        StorageKind::Session => "__session_storage_proto",
    };
    let Some(proto) = get_from_refs(state, proto_key, ctx).and_then(|v| v.as_object()) else {
        return Err(type_error(format!(
            "{} prototype not installed",
            storage_name(kind)
        )));
    };
    let target = ObjectInitializer::with_native_data_and_proto(
        StorageTrapData {
            state: state.clone(),
            kind,
        },
        proto,
        ctx,
    )
    .build();
    let proxy = JsProxy::builder(target)
        .get(storage_trap_get)
        .set(storage_trap_set)
        .delete_property(storage_trap_delete)
        .own_keys(storage_trap_own_keys)
        .get_own_property_descriptor(storage_trap_get_own_property_descriptor)
        .has(storage_trap_has)
        .build(ctx)?;
    Ok(JsObject::from(proxy))
}

/// Read the trap data off a trap's `target` argument
/// (`args[0]`): the target object + the shared `HostState` +
/// the area. Every trap starts here. Failing means the proxy
/// was built without its data — impossible through
/// `build_storage_proxy`, so this is a `TypeError`, not a
/// silent fallback.
fn storage_trap_data(
    args: &[BoaValue],
) -> Result<(JsObject, Rc<RefCell<HostState>>, StorageKind), BoaError> {
    let Some(target) = args.first().and_then(|v| v.as_object()) else {
        return Err(type_error("storage proxy trap called without a target"));
    };
    let Some(data) = target.downcast_ref::<StorageTrapData>() else {
        return Err(type_error("storage proxy target has no trap data"));
    };
    Ok((target.clone(), data.state.clone(), data.kind))
}

/// `get` trap (M49): named properties resolve against the
/// store; existing properties (the proto's methods +
/// `length`) win over a same-named store key, per WebIDL —
/// a stored key named `getItem` does NOT shadow the method.
/// Non-string keys forward to the target unchanged.
fn storage_trap_get(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (target, state, kind) = storage_trap_data(args)?;
    let Some(key) = args.get(1) else {
        return Err(type_error("storage proxy get trap called without a key"));
    };
    let pkey = key.to_property_key(ctx)?;
    if let PropertyKey::String(name) = &pkey {
        if !target.has_property(name.clone(), ctx)? {
            let key_str = name.to_std_string_lossy();
            let store = storage_store(ctx, &state, kind)?;
            let value = store.borrow().get(&key_str).map(|v| v.to_string());
            return match value {
                Some(v) => Ok(js_str(&v)),
                None => Ok(BoaValue::undefined()),
            };
        }
    }
    target.get(pkey, ctx)
}

/// `set` trap (M49): assigning a name that is NOT already a
/// property writes through to the store — this is what makes
/// `localStorage.foo = "x"` work for a key never set via
/// `setItem` (the per-key-accessor design could not do this,
/// because the accessor only exists after `setItem`). The
/// value is stringified with the file's coercion and the
/// quota applies exactly as in `setItem`. Names that ARE
/// already properties (`length`, the methods) forward to the
/// target: `length` has no setter, so the assignment is a
/// silent no-op in sloppy code (Chrome parity); assigning a
/// method name shadows it on the target.
fn storage_trap_set(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (target, state, kind) = storage_trap_data(args)?;
    let Some(key) = args.get(1) else {
        return Err(type_error("storage proxy set trap called without a key"));
    };
    let pkey = key.to_property_key(ctx)?;
    if let PropertyKey::String(name) = &pkey {
        if !target.has_property(name.clone(), ctx)? {
            let value = arg_string(args, 2, ctx)?;
            let key_str = name.to_std_string_lossy();
            let store = storage_store(ctx, &state, kind)?;
            store.borrow_mut().set(&key_str, &value).map_err(|_| {
                throw_dom_exception(ctx, "QuotaExceededError", &format!("{} quota exceeded", storage_name(kind)))
            })?;
            return Ok(BoaValue::from(true));
        }
    }
    let value = args.get(2).cloned().unwrap_or_default();
    let ok = target.set(pkey, value, false, ctx)?;
    Ok(BoaValue::from(ok))
}

/// `deleteProperty` trap (M49): deleting a stored key
/// removes it from the store (unlike the old
/// per-key-accessor design, where `delete` only dropped the
/// JS property and the entry silently survived). Anything
/// else forwards to the target.
fn storage_trap_delete(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (target, state, kind) = storage_trap_data(args)?;
    let Some(key) = args.get(1) else {
        return Err(type_error(
            "storage proxy delete trap called without a key",
        ));
    };
    let pkey = key.to_property_key(ctx)?;
    if let PropertyKey::String(name) = &pkey {
        let key_str = name.to_std_string_lossy();
        let store = storage_store(ctx, &state, kind)?;
        if store.borrow_mut().remove(&key_str) {
            return Ok(BoaValue::from(true));
        }
    }
    let ok = target.delete_property_or_throw(pkey, ctx)?;
    Ok(BoaValue::from(ok))
}

/// `ownKeys` trap (M49): the store's keys in insertion order
/// + the target's own keys (deduped — a shadowed method name
/// appears once). This is what makes `Object.keys(...)`
/// return the stored keys (required by Playwright's
/// StorageScript collect).
fn storage_trap_own_keys(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (target, state, kind) = storage_trap_data(args)?;
    let store = storage_store(ctx, &state, kind)?;
    let mut keys: Vec<BoaValue> = store
        .borrow()
        .keys()
        .iter()
        .map(|k| BoaValue::from(JsString::from(k.as_str())))
        .collect();
    for pkey in target.own_property_keys(ctx)? {
        let value = BoaValue::from(pkey);
        if !keys.contains(&value) {
            keys.push(value);
        }
    }
    Ok(BoaValue::from(JsArray::from_iter(keys, ctx)))
}

/// `getOwnPropertyDescriptor` trap (M49): a stored key
/// reports a plain enumerable/configurable/writable data
/// descriptor holding its current value — the store is the
/// source of truth, so the descriptor is built fresh on
/// every call. Anything else is not an own property of the
/// proxy (the target has none by construction) → `undefined`
/// (a shadowed method name is invisible to `Object.keys`,
/// which only skips it — no proxy invariant is violated:
/// the target is extensible and has no non-configurable
/// own properties).
fn storage_trap_get_own_property_descriptor(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (_target, state, kind) = storage_trap_data(args)?;
    let Some(key) = args.get(1) else {
        return Err(type_error(
            "storage proxy descriptor trap called without a key",
        ));
    };
    let pkey = key.to_property_key(ctx)?;
    if let PropertyKey::String(name) = &pkey {
        let key_str = name.to_std_string_lossy();
        let store = storage_store(ctx, &state, kind)?;
        let value = store.borrow().get(&key_str).map(|v| v.to_string());
        if let Some(value) = value {
            let desc = ObjectInitializer::new(ctx).build();
            define_data(&desc, "value", js_str(&value), true, true, true, ctx)
                .map_err(|e| type_error(e.to_string()))?;
            define_data(
                &desc,
                "writable",
                BoaValue::from(true),
                true,
                true,
                true,
                ctx,
            )
            .map_err(|e| type_error(e.to_string()))?;
            define_data(
                &desc,
                "enumerable",
                BoaValue::from(true),
                true,
                true,
                true,
                ctx,
            )
            .map_err(|e| type_error(e.to_string()))?;
            define_data(
                &desc,
                "configurable",
                BoaValue::from(true),
                true,
                true,
                true,
                ctx,
            )
            .map_err(|e| type_error(e.to_string()))?;
            return Ok(BoaValue::from(desc));
        }
    }
    Ok(BoaValue::undefined())
}

/// `has` trap (M49): a stored key is present; anything else
/// defers to the target (the proto's methods + `length`).
fn storage_trap_has(
    _this: &BoaValue,
    args: &[BoaValue],
    ctx: &mut Context,
) -> Result<BoaValue, BoaError> {
    let (target, state, kind) = storage_trap_data(args)?;
    let Some(key) = args.get(1) else {
        return Err(type_error("storage proxy has trap called without a key"));
    };
    let pkey = key.to_property_key(ctx)?;
    if let PropertyKey::String(name) = &pkey {
        let key_str = name.to_std_string_lossy();
        let store = storage_store(ctx, &state, kind)?;
        if store.borrow().get(&key_str).is_some() {
            return Ok(BoaValue::from(true));
        }
    }
    let found = target.has_property(pkey, ctx)?;
    Ok(BoaValue::from(found))
}

/// `Storage.prototype` (M49): `getItem` / `setItem` /
/// `removeItem` / `clear` / `key` + the `length` accessor.
/// One proto per area (parameterized by `kind`): the methods
/// close over the kind and resolve the store from the hook +
/// the document's origin on every call, so the same proto
/// serves every origin of the realm. Missing keys read `null`
/// (`getItem` and out-of-range `key(n)`); arguments are
/// stringified with the file's `arg_string` coercion. The
/// methods write the store only — named-property behavior
/// (`Object.keys`, indexed assignment, `delete`, `in`) is the
/// storage proxy's traps, not the proto's business.
fn build_storage_proto(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
    kind: StorageKind,
) -> Result<JsObject, JsError> {
    let proto = ObjectInitializer::new(ctx).build();

    let get = native_fn(ctx, "get length", 0, state, move |_this, _args, state, ctx| {
        let store = storage_store(ctx, state, kind)?;
        let len = store.borrow().len();
        Ok(BoaValue::from(len as f64))
    });
    define_accessor(&proto, "length", Some(get), None, ctx)?;

    set_method(
        &proto,
        ctx,
        state,
        "getItem",
        1,
        move |_this, args, state, ctx| {
            let key = arg_string(args, 0, ctx)?;
            let store = storage_store(ctx, state, kind)?;
            let value = store.borrow().get(&key).map(|v| v.to_string());
            match value {
                Some(v) => Ok(js_str(&v)),
                None => Ok(BoaValue::null()),
            }
        },
    );
    set_method(
        &proto,
        ctx,
        state,
        "setItem",
        2,
        move |_this, args, state, ctx| {
            let key = arg_string(args, 0, ctx)?;
            let value = arg_string(args, 1, ctx)?;
            let store = storage_store(ctx, state, kind)?;
            store.borrow_mut().set(&key, &value).map_err(|_| {
                throw_dom_exception(ctx, "QuotaExceededError", &format!("{} quota exceeded", storage_name(kind)))
            })?;
            Ok(BoaValue::undefined())
        },
    );
    set_method(
        &proto,
        ctx,
        state,
        "removeItem",
        1,
        move |_this, args, state, ctx| {
            let key = arg_string(args, 0, ctx)?;
            let store = storage_store(ctx, state, kind)?;
            store.borrow_mut().remove(&key);
            Ok(BoaValue::undefined())
        },
    );
    set_method(
        &proto,
        ctx,
        state,
        "clear",
        0,
        move |_this, _args, state, ctx| {
            let store = storage_store(ctx, state, kind)?;
            store.borrow_mut().clear();
            Ok(BoaValue::undefined())
        },
    );
    set_method(
        &proto,
        ctx,
        state,
        "key",
        1,
        move |_this, args, state, ctx| {
            let index = match args.first().and_then(|v| v.as_number()) {
                Some(n) => n,
                None => 0.0,
            };
            if !index.is_finite() || index < 0.0 {
                return Ok(BoaValue::null());
            }
            let store = storage_store(ctx, state, kind)?;
            let found = store.borrow().key(index as usize).map(|k| k.to_string());
            match found {
                Some(k) => Ok(js_str(&k)),
                None => Ok(BoaValue::null()),
            }
        },
    );
    Ok(proto)
}

// ---------------------------------------------------------------------------
// Installation
// ---------------------------------------------------------------------------

/// Install the Veyra bindings on the global object of `ctx` and
/// create the `__veyra_refs` root object. The exposed global surface
/// is exactly: `document`, `console`, `setTimeout`, `setInterval`,
/// `clearTimeout`, `clearInterval`, `queueMicrotask`, `location`,
/// `fetch` (same-origin `GET` only, M8), `URL` (minimal
/// constructor, M8), `MutationObserver` (M23), `Event` /
/// `CustomEvent` and `window.addEventListener` /
/// `removeEventListener` / `dispatchEvent` (M24), `Node`
/// (constructor with numeric constants, M29 — always throws
/// "Illegal constructor"), `requestAnimationFrame` /
/// `cancelAnimationFrame` and `performance` (`{ now(),
/// timeOrigin }`, M35), `MouseEvent` and
/// `window.getComputedStyle` (M37), `KeyboardEvent` /
/// `InputEvent` / `document.activeElement` / `focus()` /
/// `blur()` / input `value` model / `Node.getRootNode()` /
/// `document.hasFocus()` (M38), `Touch` / `TouchEvent` /
/// `navigator` (`{ maxTouchPoints }` only, M40), `window` (the
/// global object itself), `localStorage` / `sessionStorage`
/// (M49 — accessors throwing `SecurityError` for opaque
/// origins).
/// Nothing else is added.
///
/// `on*` event-handler names (M101): the WHATWG HTML Standard
/// `GlobalEventHandlers` + `WindowEventHandlers` mixes
/// (§8.1.8.2.1, fetched 2026-11-20), event names WITHOUT the
/// `on` prefix — 94 names (76 + 18). The accessor installed is
/// `on{name}`. Deliberate exclusions: `mousewheel` (removed
/// from the standard; `wheel` is the modern name) and
/// `visibilitychange` (a `Document`-only handler from the Page
/// Visibility spec, in neither mixin). Deviation, per the M101
/// plan: the `WindowEventHandlers` names (window-only in the
/// spec: `popstate`, `hashchange`, `message`, ...) are installed
/// on Document/Element too, because the gate asserts `"onX" in
/// document` / `in element` for every table name. `onerror`
/// (`OnErrorEventHandler`) and `onbeforeunload`
/// (`OnBeforeUnloadEventHandler`) get the plain `EventHandler`
/// treatment — store + fire as a listener, no `ErrorEvent`
/// semantics, no return-value suppression.
pub(crate) static EVENT_HANDLER_NAMES: &[&str] = &[
    // GlobalEventHandlers (76).
    "abort", "auxclick", "beforeinput", "beforematch", "beforetoggle", "blur", "cancel",
    "canplay", "canplaythrough", "change", "click", "close", "command", "contextlost",
    "contextmenu", "contextrestored", "copy", "cuechange", "cut", "dblclick", "drag",
    "dragend", "dragenter", "dragleave", "dragover", "dragstart", "drop", "durationchange",
    "emptied", "ended", "error", "focus", "formdata", "input", "invalid", "keydown",
    "keypress", "keyup", "load", "loadeddata", "loadedmetadata", "loadstart", "mousedown",
    "mouseenter", "mouseleave", "mousemove", "mouseout", "mouseover", "mouseup", "paste",
    "pause", "play", "playing", "progress", "ratechange", "reset", "resize", "scroll",
    "scrollend", "securitypolicyviolation", "seeked", "seeking", "select", "slotchange",
    "stalled", "submit", "suspend", "timeupdate", "toggle", "volumechange", "waiting",
    "webkitanimationend", "webkitanimationiteration", "webkitanimationstart",
    "webkittransitionend", "wheel",
    // M235: pointer / touch / animation / transition /
    // fullscreen / visibility handlers (GlobalEventHandlers
    // in the current standard; `visibilitychange` is
    // Document-only in spec — installed everywhere per the
    // M101 deviation recorded above).
    "pointerdown", "pointerup", "pointermove", "pointerover", "pointerout",
    "pointerenter", "pointerleave", "pointercancel", "gotpointercapture",
    "lostpointercapture", "touchstart", "touchmove", "touchend",
    "touchcancel", "animationstart", "animationend", "animationiteration",
    "transitionstart", "transitionend", "transitionrun", "transitioncancel",
    "fullscreenchange", "fullscreenerror", "visibilitychange",
    // M248: remaining handlers the M246 audit listed absent.
    "search", "orientationchange", "open", "loadend",
    "pointerrawupdate", "compositionstart", "compositionupdate",
    "compositionend",
    // WindowEventHandlers (18).
    "afterprint", "beforeprint", "beforeunload", "hashchange", "languagechange", "message",
    "messageerror", "offline", "online", "pagehide", "pagereveal", "pageshow", "pageswap",
    "popstate", "rejectionhandled", "storage", "unhandledrejection", "unload",
];

/// Install one `on*` accessor per table name on the global
/// object (M101), generalizing the proven `window.onpopstate`
/// pattern (M57) verbatim: the getter returns the stored
/// function or `null`; the setter removes the old handler FIRST
/// (retains the `window_listeners` vec, deletes the ref), then
/// — only if the new value is a function — stores it, pushes a
/// `ListenerEntry` (bubble, not once, not passive) into
/// `window_listeners`, and records the ref id. `null` /
/// non-function clears, no throw. `addEventListener` listeners
/// and the handler both fire (registration order: the handler
/// sits where it was last assigned).
fn install_window_event_handlers(
    global: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    for name in EVENT_HANDLER_NAMES {
        let event = name.to_string();
        let get_event = event.clone();
        let get = native_fn(ctx, &format!("get on{event}"), 0, state, move |_this, _args, state, ctx| {
            // M119: compile-on-read, same as the M101 node
            // getter — sync the body's `on<type>` attribute for
            // this type into the window slot first, so the
            // getter returns the compiled attribute handler
            // when only the attribute is set (spec: the body's
            // attribute IS the window's handler). The sync is a
            // no-op when the attribute is unchanged, and the IDL
            // handler still wins when it is live. Take the ref
            // ids out FIRST (explicit scopes): a `borrow()` in
            // an `if let` scrutinee lives for the whole `if
            // let` body, so `get_from_refs` inside it would
            // panic (the M101 setter trap).
            crate::events::sync_body_window_handler(ctx, state, &get_event);
            let idl_ref = {
                let borrowed = state.borrow();
                borrowed.window_on_handlers.get(&get_event).copied()
            };
            if let Some(ref_id) = idl_ref {
                return Ok(get_from_refs(state, &format!("__cb_{ref_id}"), ctx)
                    .unwrap_or(BoaValue::null()));
            }
            let inline_ref = {
                let borrowed = state.borrow();
                borrowed
                    .window_inline_handlers
                    .get(&get_event)
                    .and_then(|s| s.ref_id)
            };
            match inline_ref {
                Some(ref_id) => Ok(get_from_refs(state, &format!("__cb_{ref_id}"), ctx)
                    .unwrap_or(BoaValue::null())),
                None => Ok(BoaValue::null()),
            }
        });
        let set_event = event.clone();
        let set = native_fn(ctx, &format!("set on{event}"), 1, state, move |_this, args, state, ctx| {
            // M119: record the body's current `on<type>`
            // attribute as the sync baseline FIRST (no compile
            // — a shadowed body must not record a syntax
            // error), so a later sync sees it as unchanged and
            // this IDL handler (the most recent writer) keeps
            // winning until the attribute CHANGES. Then remove
            // whichever window-slot on* entry is live (IDL or
            // inline); `last_attribute` is kept.
            if let Some(body) = crate::events::body_element(state) {
                crate::events::note_window_inline_attribute(state, &body, &set_event);
            }
            remove_live_window_on_handler(state, &set_event, ctx);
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
                        .entry(set_event.clone())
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
                        .insert(set_event.clone(), ref_id);
                }
            }
            Ok(BoaValue::undefined())
        });
        define_accessor(global, &format!("on{event}"), Some(get), Some(set), ctx)?;
    }
    Ok(())
}

/// Remove the live `on*`-family entry for `key`, whichever kind
/// it is (M106): the IDL handler recorded in `node_on_handlers`,
/// the inline handler recorded in `node_inline_handlers`, or
/// neither. Deletes the `__cb_` ref and removes the entry from
/// `listeners`. For the inline kind the `last_attribute` is KEPT:
/// the M101 setter must not make an unchanged attribute
/// reactivate (an unchanged attribute stays shadowed until it
/// CHANGES), and the next dispatch sync compares the live
/// attribute against it. At most one of the two kinds is live at
/// a time by construction; both are removed defensively.
pub(crate) fn remove_live_on_handler(
    state: &Rc<RefCell<HostState>>,
    key: &(usize, String),
    ctx: &mut Context,
) {
    // Take the id out FIRST (plain `let`): a `borrow_mut()` in
    // an `if let` scrutinee lives for the whole `if let` body,
    // so a second `borrow_mut()` inside the body panics
    // ("RefCell already borrowed") — the M101 setter trap.
    let idl_ref = state.borrow_mut().node_on_handlers.remove(key);
    if let Some(ref_id) = idl_ref {
        if let Some(entries) = state.borrow_mut().listeners.get_mut(key) {
            entries.retain(|e| e.ref_id != ref_id);
        }
        delete_from_refs(state, &format!("__cb_{ref_id}"), ctx);
    }
    let inline_ref = state
        .borrow_mut()
        .node_inline_handlers
        .get_mut(key)
        .and_then(|inline| inline.ref_id.take());
    if let Some(ref_id) = inline_ref {
        if let Some(entries) = state.borrow_mut().listeners.get_mut(key) {
            entries.retain(|e| e.ref_id != ref_id);
        }
        delete_from_refs(state, &format!("__cb_{ref_id}"), ctx);
    }
}

/// Window-slot mirror of `remove_live_on_handler` (M119): remove
/// the live `on*`-family entry for `event_type` in the window
/// slot — the IDL handler in `window_on_handlers`, the inline
/// handler in `window_inline_handlers`, or neither. Deletes the
/// `__cb_` ref and removes the entry from `window_listeners`.
/// The inline kind's `last_attribute` is KEPT, same rule as the
/// node variant: an unchanged attribute stays shadowed until it
/// CHANGES. Used by the window IDL setter, the body-element IDL
/// setter (both write the same slot), and the window inline
/// sync.
pub(crate) fn remove_live_window_on_handler(
    state: &Rc<RefCell<HostState>>,
    event_type: &str,
    ctx: &mut Context,
) {
    // Take the id out FIRST (plain `let`): a `borrow_mut()` in
    // an `if let` scrutinee lives for the whole `if let` body,
    // so a second `borrow_mut()` inside the body panics
    // ("RefCell already borrowed") — the M101 setter trap.
    let idl_ref = state.borrow_mut().window_on_handlers.remove(event_type);
    if let Some(ref_id) = idl_ref {
        if let Some(entries) = state.borrow_mut().window_listeners.get_mut(event_type) {
            entries.retain(|e| e.ref_id != ref_id);
        }
        delete_from_refs(state, &format!("__cb_{ref_id}"), ctx);
    }
    let inline_ref = state
        .borrow_mut()
        .window_inline_handlers
        .get_mut(event_type)
        .and_then(|inline| inline.ref_id.take());
    if let Some(ref_id) = inline_ref {
        if let Some(entries) = state.borrow_mut().window_listeners.get_mut(event_type) {
            entries.retain(|e| e.ref_id != ref_id);
        }
        delete_from_refs(state, &format!("__cb_{ref_id}"), ctx);
    }
}

/// True when `ref_id` is a live `on*`-family entry (IDL or inline,
/// M101/M106) — `removeEventListener` / `detachEvent` must not
/// remove those (spec: a separate registration path). M119: the
/// window slot's entries count too (a body's `onload` compiled
/// into `window_listeners` is still an `on*` entry).
pub(crate) fn is_live_on_handler(state: &Rc<RefCell<HostState>>, ref_id: u64) -> bool {
    let borrowed = state.borrow();
    borrowed.node_on_handlers.values().any(|id| *id == ref_id)
        || borrowed
            .node_inline_handlers
            .values()
            .any(|s| s.ref_id == Some(ref_id))
        || borrowed.window_on_handlers.values().any(|id| *id == ref_id)
        || borrowed
            .window_inline_handlers
            .values()
            .any(|s| s.ref_id == Some(ref_id))
}

/// Install ONE `on*` accessor on `proto` (M101 semantics —
/// the `onpopstate` setter's, with the (node pointer, type) key
/// into `node_on_handlers` / `listeners`): the getter syncs the
/// content attribute first (M106 compile-on-read) and returns
/// the live IDL handler, else the live inline handler, else
/// `null`; the setter records the attribute baseline, removes
/// the live entry, and registers a function value (or clears on
/// `null` / non-function). M119: when the node is a `<body>` /
/// `<frameset>` and the name is one of the 24 window-reflecting
/// names, BOTH accessors target the WINDOW slot instead — the
/// body's `on<type>` IS `window.on<type>`. Shared by the
/// `EVENT_HANDLER_NAMES` table install and the Document-only
/// `onreadystatechange` (M110 — it must NOT join the table,
/// which would put it on every element). Note: `sync_inline_handler` /
/// `note_inline_attribute` no-op for names outside the table
/// (there is no `onreadystatechange` content attribute per
/// spec), so the accessor works for table-external names
/// unchanged.
fn install_event_handler_accessor(
    proto: &JsObject,
    event: &str,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    {
        let event = event.to_string();
        let get_event = event.clone();
        let get = native_fn(ctx, &format!("get on{event}"), 0, state, move |this, _args, state, ctx| {
            let node = this_node(this)?;
            // M119: a body's `on<type>` for a window-reflecting
            // name IS the window's handler — read the window
            // slot (the sync inside redirects there; the read
            // below mirrors the window getter's IDL-then-inline
            // order). Every other node reads its own slot.
            if crate::events::is_window_reflecting_target(&node, &get_event) {
                crate::events::sync_inline_handler(ctx, state, &node, &get_event);
                let idl_ref = {
                    let borrowed = state.borrow();
                    borrowed.window_on_handlers.get(&get_event).copied()
                };
                if let Some(ref_id) = idl_ref {
                    return Ok(get_from_refs(state, &format!("__cb_{ref_id}"), ctx)
                        .unwrap_or(BoaValue::null()));
                }
                let inline_ref = {
                    let borrowed = state.borrow();
                    borrowed
                        .window_inline_handlers
                        .get(&get_event)
                        .and_then(|s| s.ref_id)
                };
                return match inline_ref {
                    Some(ref_id) => Ok(get_from_refs(state, &format!("__cb_{ref_id}"), ctx)
                        .unwrap_or(BoaValue::null())),
                    None => Ok(BoaValue::null()),
                };
            }
            let ptr = Rc::as_ptr(&node) as *const () as usize;
            let key = (ptr, get_event.clone());
            // M106: compile-on-read — sync the content attribute
            // first, so the getter returns the compiled function
            // when only the attribute is set (spec). The sync is
            // a no-op when the attribute is unchanged, and the
            // IDL handler still wins when it is live. Take the
            // ref ids out FIRST (explicit scopes): a `borrow()`
            // in an `if let` scrutinee lives for the whole
            // `if let` body, so `get_from_refs` inside it would
            // panic (the M101 setter trap).
            crate::events::sync_inline_handler(ctx, state, &node, &get_event);
            let idl_ref = {
                let borrowed = state.borrow();
                borrowed.node_on_handlers.get(&key).copied()
            };
            if let Some(ref_id) = idl_ref {
                return Ok(get_from_refs(state, &format!("__cb_{ref_id}"), ctx)
                    .unwrap_or(BoaValue::null()));
            }
            let inline_ref = {
                let borrowed = state.borrow();
                borrowed
                    .node_inline_handlers
                    .get(&key)
                    .and_then(|s| s.ref_id)
            };
            match inline_ref {
                Some(ref_id) => Ok(get_from_refs(state, &format!("__cb_{ref_id}"), ctx)
                    .unwrap_or(BoaValue::null())),
                None => Ok(BoaValue::null()),
            }
        });
        let set_event = event.clone();
        let set = native_fn(ctx, &format!("set on{event}"), 1, state, move |this, args, state, ctx| {
            let node = this_node(this)?;
            // M119: a body's `on<type>` for a window-reflecting
            // name IS a window write — baseline the body's
            // attribute into the window slot, remove the live
            // window entry, and register the function there.
            // Every other node writes its own slot.
            if crate::events::is_window_reflecting_target(&node, &set_event) {
                crate::events::note_window_inline_attribute(state, &node, &set_event);
                remove_live_window_on_handler(state, &set_event, ctx);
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
                            .entry(set_event.clone())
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
                            .insert(set_event.clone(), ref_id);
                    }
                }
                return Ok(BoaValue::undefined());
            }
            let ptr = Rc::as_ptr(&node) as *const () as usize;
            let key = (ptr, set_event.clone());
            // M106: record the current attribute as the sync
            // baseline FIRST (no compile — a shadowed body must
            // not record a syntax error), so a later sync sees
            // it as unchanged and this IDL handler (the most
            // recent writer) keeps winning until the attribute
            // CHANGES. Then remove whichever on* entry is live
            // (IDL or inline); `last_attribute` is kept, so an
            // unchanged attribute does not reactivate (see
            // `remove_live_on_handler`).
            crate::events::note_inline_attribute(state, &node, &set_event);
            remove_live_on_handler(state, &key, ctx);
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
                        .listeners
                        .entry(key.clone())
                        .or_default()
                        .push(ListenerEntry {
                            ref_id,
                            capture: false,
                            once: false,
                            passive: false,
                            abort_signal: None,
                        });
                    state.borrow_mut().node_on_handlers.insert(key, ref_id);
                }
            }
            Ok(BoaValue::undefined())
        });
        define_accessor(proto, &format!("on{event}"), Some(get), Some(set), ctx)?;
    }
    Ok(())
}

/// Install one `on*` accessor per table name on the NODE proto
/// (M101): Document inherits through the proto chain; do not
/// install separately on the document proto.
fn install_node_event_handlers(
    proto: &JsObject,
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    for name in EVENT_HANDLER_NAMES {
        install_event_handler_accessor(proto, name, ctx, state)?;
    }
    Ok(())
}

pub(crate) fn install_globals(
    ctx: &mut Context,
    state: &Rc<RefCell<HostState>>,
) -> Result<(), JsError> {
    let mut prof_t = std::time::Instant::now();
    let global = ctx.global_object();

    // The refs root: non-enumerable, non-writable, non-configurable,
    // so ordinary page code cannot reassign or delete it (it can
    // still enumerate it via `Object.getOwnPropertyNames` and poke
    // at its properties — that only breaks the page's own wrappers).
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

    // Prototypes (stored in `__veyra_refs`, hence GC-reachable).
    // M242: EventTarget proto first — Node chains to it.
    let event_target_proto =
        crate::navigator_window_bindings::event_target_proto(ctx, state)?;
    let node_proto = build_node_proto(ctx, state, &event_target_proto)?;
    let element_proto = build_element_proto(ctx, state, &node_proto)?;
    let document_proto = build_document_proto(ctx, state, &node_proto)?;
    // M242 node-family protos (registry chains):
    // CharacterData/Text/Comment, Attr, DocumentType,
    // HTMLDocument. Members stay where they already live
    // (node_proto data/nodeValue/splitText with brand
    // checks); these protos carry the chain + tag, plus
    // DocumentType's own name/publicId/systemId.
    let character_data_proto =
        JsObject::from_proto_and_data(Some(node_proto.clone()), ());
    let text_proto =
        JsObject::from_proto_and_data(Some(character_data_proto.clone()), ());
    let comment_proto =
        JsObject::from_proto_and_data(Some(character_data_proto.clone()), ());
    // M243: CDATASection extends Text, ProcessingInstruction
    // extends CharacterData (registry chains); PI carries
    // its own `target` accessor.
    let cdata_section_proto =
        JsObject::from_proto_and_data(Some(text_proto.clone()), ());
    let processing_instruction_proto =
        JsObject::from_proto_and_data(Some(character_data_proto.clone()), ());
    {
        let get = native_fn(ctx, "get target", 0, state, |this, _args, _state, _ctx| {
            let node = this_node(this)?;
            let target = match &node.borrow().kind {
                NodeKind::ProcessingInstruction { target, .. } => Some(target.clone()),
                _ => None,
            };
            match target {
                Some(target) => Ok(js_str(&target)),
                _ => Err(type_error(
                    "target getter called on a non-ProcessingInstruction object",
                )),
            }
        });
        define_accessor(&processing_instruction_proto, "target", Some(get), None, ctx)?;
    }
    let attr_proto = JsObject::from_proto_and_data(Some(node_proto.clone()), ());
    crate::attr_bindings::install_attr_members(&attr_proto, ctx, state)?;
    let document_type_proto =
        JsObject::from_proto_and_data(Some(node_proto.clone()), ());
    install_document_type_members(&document_type_proto, ctx, state)?;
    let html_document_proto =
        JsObject::from_proto_and_data(Some(document_proto.clone()), ());
    for (key, proto) in [
        ("__character_data_proto", &character_data_proto),
        ("__text_proto", &text_proto),
        ("__comment_proto", &comment_proto),
        ("__cdata_section_proto", &cdata_section_proto),
        ("__processing_instruction_proto", &processing_instruction_proto),
        ("__attr_proto", &attr_proto),
        ("__document_type_proto", &document_type_proto),
        ("__html_document_proto", &html_document_proto),
    ] {
        store_in_refs(state, key, BoaValue::from(proto.clone()), ctx);
    }
    let event_proto = build_event_proto(ctx, state)?;
    let custom_event_proto = build_custom_event_proto(ctx, state, &event_proto)?;
    let progress_event_proto = build_progress_event_proto(ctx, state, &event_proto)?;
    let error_event_proto = build_error_event_proto(ctx, state, &event_proto)?;
    let page_transition_event_proto =
        build_page_transition_event_proto(ctx, state, &event_proto)?;
    let dom_exception_proto = build_dom_exception_proto(ctx, state)?;
    let mouse_event_proto = build_mouse_event_proto(ctx, state, &event_proto)?;
    let keyboard_event_proto = build_keyboard_event_proto(ctx, state, &event_proto)?;
    let input_event_proto = build_input_event_proto(ctx, state, &event_proto)?;
    let touch_proto = build_touch_proto(ctx, state)?;
    let touch_event_proto = build_touch_event_proto(ctx, state, &event_proto)?;
    let url_proto = build_url_proto(ctx, state)?;
    let xml_serializer_proto = build_xml_serializer_proto(ctx, state)?;
    let headers_proto = crate::headers::build_headers_proto(ctx, state)?;
    let response_proto = build_response_proto(ctx, state)?;
    // M170: the `Request` proto — built next to the
    // `Response` proto, stored in `__veyra_refs` as
    // `__request_proto`.
    let request_proto = crate::request_bindings::build_request_proto(ctx, state)?;
    // M158: the live-collection protos — plain objects
    // (their prototype is `Object.prototype`, the Chrome
    // chain). Stored in `__veyra_refs` so
    // `collection_bindings` can build proxies over them;
    // the constructors below hold the same objects as their
    // `prototype`.
    let nodelist_proto = ObjectInitializer::new(ctx).build();
    store_in_refs(
        state,
        "__nodelist_proto",
        BoaValue::from(nodelist_proto.clone()),
        ctx,
    );
    let htmlcollection_proto = ObjectInitializer::new(ctx).build();
    store_in_refs(
        state,
        "__htmlcollection_proto",
        BoaValue::from(htmlcollection_proto.clone()),
        ctx,
    );
    // M162: `HTMLFormControlsCollection` / `RadioNodeList`
    // — plain objects chained to their IDL parents (the
    // M158 shape, plus the chain: a form-controls
    // collection IS an HTMLCollection, a radio node list IS
    // a NodeList, so `instanceof` holds up the chain).
    let formcontrolscollection_proto =
        JsObject::from_proto_and_data(Some(htmlcollection_proto.clone()), ());
    store_in_refs(
        state,
        "__formcontrolscollection_proto",
        BoaValue::from(formcontrolscollection_proto.clone()),
        ctx,
    );
    let radionodelist_proto =
        JsObject::from_proto_and_data(Some(nodelist_proto.clone()), ());
    store_in_refs(
        state,
        "__radionodelist_proto",
        BoaValue::from(radionodelist_proto.clone()),
        ctx,
    );
    // `Node` (M29): built from `node_proto` BEFORE it is moved
    // into `__veyra_refs` below (the constructor holds the same
    // object as its `prototype`).
    let node_ctor = build_node_constructor(ctx, state, &node_proto)?;
    // `Document` (M58): the abstract constructor over the
    // document proto built above — `document instanceof
    // Document` holds because `wrap_node` builds the document
    // wrapper on the same object (`prototype_for` maps
    // `NodeKind::Document` → `"__document_proto"`).
    // M242: Document is constructible (was illegal); the
    // family globals land with it.
    let document_ctor = build_document_constructor(ctx, state, &document_proto)?;
    let character_data_ctor =
        build_abstract_constructor(ctx, state, "CharacterData", &character_data_proto)?;
    let text_ctor =
        build_character_data_constructor(ctx, state, "Text", &text_proto, false)?;
    let comment_ctor =
        build_character_data_constructor(ctx, state, "Comment", &comment_proto, true)?;
    let cdata_section_ctor =
        build_abstract_constructor(ctx, state, "CDATASection", &cdata_section_proto)?;
    let processing_instruction_ctor = build_abstract_constructor(
        ctx,
        state,
        "ProcessingInstruction",
        &processing_instruction_proto,
    )?;
    let attr_ctor = build_abstract_constructor(ctx, state, "Attr", &attr_proto)?;
    let document_type_ctor =
        build_abstract_constructor(ctx, state, "DocumentType", &document_type_proto)?;
    let html_document_ctor =
        build_abstract_constructor(ctx, state, "HTMLDocument", &html_document_proto)?;
    // M158: `NodeList` / `HTMLCollection` — abstract
    // constructors (`new` AND a plain call throw `Illegal
    // constructor`, the `Node` shape); `X.prototype` IS the
    // proto object itself, so `instanceof` works for every
    // live (and static) collection with no change to the
    // proxy builder.
    let nodelist_ctor =
        build_abstract_constructor(ctx, state, "NodeList", &nodelist_proto)?;
    let htmlcollection_ctor = build_abstract_constructor(
        ctx,
        state,
        "HTMLCollection",
        &htmlcollection_proto,
    )?;
    // M162: `HTMLFormControlsCollection` / `RadioNodeList`
    // — abstract constructors over the chained protos above
    // (`new` and a plain call throw `Illegal constructor`,
    // the `Node` shape; `X.prototype` IS the proto object
    // itself, so `instanceof` works for every live
    // collection with no change to the proxy builder).
    let formcontrolscollection_ctor = build_abstract_constructor(
        ctx,
        state,
        "HTMLFormControlsCollection",
        &formcontrolscollection_proto,
    )?;
    let radionodelist_ctor = build_abstract_constructor(
        ctx,
        state,
        "RadioNodeList",
        &radionodelist_proto,
    )?;
    // `Element` / `HTMLElement` / `HTML*Element` (M54): the
    // per-tag prototypes chain element → HTMLElement → tag.
    // Built BEFORE they are moved into `__veyra_refs` below
    // (each constructor holds the same object as its
    // `prototype`).
    let html_element_proto = build_html_element_proto(&element_proto)?;
    let element_ctor = build_abstract_constructor(ctx, state, "Element", &element_proto)?;
    // M251: [HTMLConstructor] — super() during custom-element
    // construction returns the element being constructed.
    let html_element_ctor = crate::custom_elements::build_html_element_constructor(
        ctx,
        state,
        &html_element_proto,
    )?;
    // M67: `SVGElement` — the driver needs the global to
    // exist: Puppeteer's `isIntersectingViewport` (hence every
    // `page.click`) evaluates `element instanceof SVGElement`.
    // M86 correction of the M67 comment: the parser DOES handle
    // SVG foreign content (`tree_builder.rs`), so parsed `<svg>`
    // elements exist — and since M86 they ARE instances, via
    // `prototype_for`'s namespace dispatch. Abstract constructor
    // (`Illegal constructor`), prototype chaining to
    // `Element.prototype` (the Chrome chain: SVGElement →
    // Element). No per-tag SVG constructors are added (M86 Tier 1:
    // all SVG-namespace elements share this prototype).
    let svg_element_proto = build_html_element_proto(&element_proto)?;
    // M86 §0.7: stored in refs so `prototype_for` can return it.
    store_in_refs(
        state,
        &proto_key_for_ctor("SVGElement"),
        BoaValue::from(svg_element_proto.clone()),
        ctx,
    );
    let svg_element_ctor =
        build_abstract_constructor(ctx, state, "SVGElement", &svg_element_proto)?;
    // M230: `dataset` on HTMLElement + SVGElement protos,
    // and the abstract `DOMStringMap` constructor wired to
    // the shared dataset proto (`el.dataset instanceof
    // DOMStringMap`).
    install_dataset_accessor(&html_element_proto, ctx, state)?;
    install_dataset_accessor(&svg_element_proto, ctx, state)?;
    // M232: HTMLElement globals + Element ARIA reflection.
    crate::idl_reflect::install_html_element_globals(&html_element_proto, ctx, state)?;
    crate::idl_reflect::install_element_aria(&element_proto, ctx, state)?;
    prof_install("protos-core(node/element/document/event/url)", &mut prof_t);
    crate::idl_reflect::install_offset_members(&element_proto, ctx, state)?;
    let dataset_proto = crate::dataset_bindings::dataset_proto(state, ctx);
    let dom_string_map_ctor =
        build_abstract_constructor(ctx, state, "DOMStringMap", &dataset_proto)?;
    let mut html_ctors: Vec<(String, JsFunction)> = Vec::new();
    // M147: the media proto FIRST — the video/audio protos
    // chain through it (`v instanceof HTMLMediaElement`), so
    // it must exist before the loop builds them. The media
    // ctor is built here too (its table entry has no tags, so
    // the loop skips it below). Constants go on the
    // constructor as well as the prototype (the XHR
    // precedent: `HTMLMediaElement.NETWORK_EMPTY`).
    let media_proto =
        build_html_tag_proto(ctx, state, "HTMLMediaElement", &html_element_proto)?;
    store_in_refs(
        state,
        &proto_key_for_ctor("HTMLMediaElement"),
        BoaValue::from(media_proto.clone()),
        ctx,
    );
    let media_ctor = build_abstract_constructor(ctx, state, "HTMLMediaElement", &media_proto)?;
    if let Some(ctor_obj) = BoaValue::from(media_ctor.clone()).as_object() {
        crate::media_bindings::install_media_constants(&ctor_obj, ctx);
    }
    html_ctors.push(("HTMLMediaElement".to_string(), media_ctor));
    for (ctor_name, _) in HTML_ELEMENT_TABLE {
        if *ctor_name == "HTMLMediaElement" {
            continue;
        }
        // M147: video/audio chain through the media proto,
        // every other tag straight to `HTMLElement.prototype`.
        let parent = if matches!(*ctor_name, "HTMLVideoElement" | "HTMLAudioElement") {
            &media_proto
        } else {
            &html_element_proto
        };
        let tag_proto = build_html_tag_proto(ctx, state, ctor_name, parent)?;
        store_in_refs(
            state,
            &proto_key_for_ctor(ctor_name),
            BoaValue::from(tag_proto.clone()),
            ctx,
        );
        let ctor = build_abstract_constructor(ctx, state, ctor_name, &tag_proto)?;
        if matches!(*ctor_name, "HTMLVideoElement" | "HTMLAudioElement") {
            if let Some(ctor_obj) = BoaValue::from(ctor.clone()).as_object() {
                crate::media_bindings::install_media_constants(&ctor_obj, ctx);
            }
        }
        html_ctors.push((ctor_name.to_string(), ctor));
    }
    let unknown_proto =
        build_html_tag_proto(ctx, state, "HTMLUnknownElement", &html_element_proto)?;
    store_in_refs(
        state,
        &proto_key_for_ctor("HTMLUnknownElement"),
        BoaValue::from(unknown_proto.clone()),
        ctx,
    );
    let unknown_ctor =
        build_abstract_constructor(ctx, state, "HTMLUnknownElement", &unknown_proto)?;
    // `Range` (M54): the proto is built here; the constructor
    // holds the same object as its `prototype`.
    let range_proto = crate::range::build_range_proto(ctx, state)?;
    store_in_refs(
        state,
        "__range_proto",
        BoaValue::from(range_proto.clone()),
        ctx,
    );
    let range_ctor = crate::range::build_range_constructor(ctx, state, &range_proto)?;
    // `DOMRect` / `DOMRectReadOnly` (M58): the readonly proto
    // carries the getters + `toJSON`; the `DOMRect` proto chains
    // to it and adds setters. `DOMRect.fromRect` (Tier 2) is a
    // static on the `DOMRect` constructor.
    let dom_rect_readonly_proto =
        crate::domrect::build_dom_rect_readonly_proto(ctx, state)?;
    store_in_refs(
        state,
        "__dom_rect_readonly_proto",
        BoaValue::from(dom_rect_readonly_proto.clone()),
        ctx,
    );
    let dom_rect_proto =
        crate::domrect::build_dom_rect_proto(ctx, state, &dom_rect_readonly_proto)?;
    store_in_refs(
        state,
        "__dom_rect_proto",
        BoaValue::from(dom_rect_proto.clone()),
        ctx,
    );
    let dom_rect_ctor = crate::domrect::build_dom_rect_constructor(
        ctx,
        state,
        &dom_rect_proto,
        "DOMRect",
        false,
        "__dom_rect_proto",
    )?;
    crate::domrect::install_from_rect(ctx, state, &dom_rect_ctor)?;
    let dom_rect_readonly_ctor = crate::domrect::build_dom_rect_constructor(
        ctx,
        state,
        &dom_rect_readonly_proto,
        "DOMRectReadOnly",
        true,
        "__dom_rect_readonly_proto",
    )?;
    // `TreeWalker` / `NodeFilter` (M58): the walker proto is
    // stored for `new_tree_walker`; `NodeFilter` is a plain
    // namespace object (constants only, not constructible).
    let treewalker_proto = crate::treewalker::build_treewalker_proto(ctx, state)?;
    store_in_refs(
        state,
        "__treewalker_proto",
        BoaValue::from(treewalker_proto),
        ctx,
    );
    let node_filter = crate::treewalker::build_node_filter(ctx)?;
    // `Selection` (M58): NOT constructible; the singleton is
    // created here and stored in `__veyra_refs` as `__selection`
    // — `window.getSelection()` / `document.getSelection()`
    // return that same object.
    let selection_proto = crate::selection::build_selection_proto(ctx, state)?;
    store_in_refs(
        state,
        "__selection_proto",
        BoaValue::from(selection_proto.clone()),
        ctx,
    );
    let selection_ctor =
        build_abstract_constructor(ctx, state, "Selection", &selection_proto)?;
    let selection_obj = ObjectInitializer::with_native_data_and_proto(
        crate::selection::SelectionData,
        selection_proto,
        ctx,
    )
    .build();
    store_in_refs(state, "__selection", BoaValue::from(selection_obj), ctx);
    // `DocumentFragment` + `ShadowRoot` (M180; the ShadowRoot
    // global itself dates to M54 — Puppeteer's PQuery runs
    // `node instanceof ShadowRoot`). Chain: ShadowRoot →
    // DocumentFragment → Node. `DocumentFragment` is
    // constructible; `ShadowRoot` stays abstract.
    let document_fragment_proto =
        crate::shadow_bindings::build_document_fragment_proto(ctx, state, &node_proto)?;
    store_in_refs(
        state,
        "__document_fragment_proto",
        BoaValue::from(document_fragment_proto.clone()),
        ctx,
    );
    let document_fragment_ctor = crate::shadow_bindings::build_document_fragment_constructor(
        ctx,
        state,
        &document_fragment_proto,
    )?;
    let shadow_root_proto = crate::shadow_bindings::build_shadow_root_proto(
        ctx,
        state,
        &document_fragment_proto,
    )?;
    store_in_refs(
        state,
        "__shadow_root_proto",
        BoaValue::from(shadow_root_proto.clone()),
        ctx,
    );
    let shadow_root_ctor =
        build_abstract_constructor(ctx, state, "ShadowRoot", &shadow_root_proto)?;
    // `HTMLSlotElement` members (M180) on the per-tag proto
    // built by the table loop above.
    prof_install("element-family+range/domrect/treewalker/selection", &mut prof_t);
    crate::shadow_bindings::install_slot_members(ctx, state)?;
    store_in_refs(
        state,
        "__html_element_proto",
        BoaValue::from(html_element_proto),
        ctx,
    );
    store_in_refs(
        state,
        "__node_proto",
        BoaValue::from(node_proto),
        ctx,
    );
    store_in_refs(
        state,
        "__element_proto",
        BoaValue::from(element_proto),
        ctx,
    );
    store_in_refs(
        state,
        "__document_proto",
        BoaValue::from(document_proto),
        ctx,
    );
    store_in_refs(
        state,
        "__event_proto",
        BoaValue::from(event_proto.clone()),
        ctx,
    );
    store_in_refs(
        state,
        "__custom_event_proto",
        BoaValue::from(custom_event_proto.clone()),
        ctx,
    );
    store_in_refs(
        state,
        "__progress_event_proto",
        BoaValue::from(progress_event_proto.clone()),
        ctx,
    );
    store_in_refs(
        state,
        "__error_event_proto",
        BoaValue::from(error_event_proto.clone()),
        ctx,
    );
    store_in_refs(
        state,
        "__page_transition_event_proto",
        BoaValue::from(page_transition_event_proto.clone()),
        ctx,
    );
    store_in_refs(
        state,
        "__dom_exception_proto",
        BoaValue::from(dom_exception_proto.clone()),
        ctx,
    );
    store_in_refs(
        state,
        "__mouse_event_proto",
        BoaValue::from(mouse_event_proto.clone()),
        ctx,
    );
    store_in_refs(
        state,
        "__keyboard_event_proto",
        BoaValue::from(keyboard_event_proto.clone()),
        ctx,
    );
    store_in_refs(
        state,
        "__input_event_proto",
        BoaValue::from(input_event_proto.clone()),
        ctx,
    );
    store_in_refs(
        state,
        "__touch_proto",
        BoaValue::from(touch_proto.clone()),
        ctx,
    );
    store_in_refs(
        state,
        "__touch_event_proto",
        BoaValue::from(touch_event_proto.clone()),
        ctx,
    );
    store_in_refs(state, "__url_proto", BoaValue::from(url_proto), ctx);
    store_in_refs(
        state,
        "__xml_serializer_proto",
        BoaValue::from(xml_serializer_proto),
        ctx,
    );
    store_in_refs(
        state,
        "__headers_proto",
        BoaValue::from(headers_proto),
        ctx,
    );
    store_in_refs(
        state,
        "__response_proto",
        BoaValue::from(response_proto),
        ctx,
    );
    store_in_refs(
        state,
        "__request_proto",
        BoaValue::from(request_proto),
        ctx,
    );

    // `window` is the global object itself; `document` wraps the
    // document root node.
    let doc_root = state.borrow().shared.borrow().document_root.clone();
    let doc_obj = wrap_node(&doc_root, ctx, state);
    global
        .set(js_string!("document"), doc_obj, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    global
        .set(js_string!("window"), global.clone(), false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;

    let console = build_console(ctx, state)?;
    global
        .set(js_string!("console"), console, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;

    let location = build_location(ctx, state)?;
    global
        .set(js_string!("location"), location.clone(), false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    // M100: the same singleton object `document.location`
    // returns (spec identity: `document.location ===
    // window.location`) — stored in `__veyra_refs` like the
    // `__selection` singleton (M58 pattern).
    store_in_refs(state, "__location", BoaValue::from(location), ctx);

    // M57: the full JS history API (`window.history.length` /
    // `state` / `scrollRestoration` / `back` / `forward` / `go` /
    // `pushState` / `replaceState` — see `build_history`).
    let history = build_history(ctx, state)?;
    global
        .set(js_string!("history"), history, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;

    // M58: `window.getSelection()` — the same singleton object
    // `document.getSelection()` returns (see
    // `build_document_proto`).
    let get_selection = native_fn(ctx, "getSelection", 0, state, |_this, _args, state, ctx| {
        Ok(BoaValue::from(
            crate::selection::selection_instance(ctx, state)?,
        ))
    });
    global
        .set(js_string!("getSelection"), get_selection, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;

    // M214/M217: `window.open(url?, target?, features?)` —
    // queues the popup navigation for the engine drain and
    // returns the cross-tab whitelist WindowProxy (M217;
    // `null` for noopener / blocked / unresolvable). The
    // logic lives in `frame_bindings::window_open`.
    let open_fn = native_fn(ctx, "open", 0, state, |_this, args, state, ctx| {
        let mut arg = |i: usize| -> Result<Option<String>, BoaError> {
            match args.get(i) {
                None => Ok(None),
                Some(v) if v.is_undefined() || v.is_null() => Ok(None),
                Some(v) => Ok(Some(v.to_string(ctx)?.to_std_string_lossy())),
            }
        };
        let url = arg(0)?;
        let target = arg(1)?;
        let features = arg(2)?;
        crate::frame_bindings::window_open(
            state,
            url.as_deref(),
            target.as_deref(),
            features.as_deref(),
            ctx,
        )
    });
    global
        .set(js_string!("open"), open_fn, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;

    // M12 Fase B: `window.innerWidth` / `window.innerHeight` —
    // getters over the engine viewport (`HostState::viewport`,
    // updated by `Engine` on resize; no runtime rebuild). Getter
    // only: assigning them is ignored in sloppy mode / throws in
    // strict mode, like `location.href`. There are no `resize` /
    // `orientationchange` events (no such event system yet).
    let get_inner_width = native_fn(ctx, "get innerWidth", 0, state, |_this, _args, state, _ctx| {
        Ok(BoaValue::from(state.borrow().shared.borrow().viewport.get().0 as f64))
    });
    define_accessor(&global, "innerWidth", Some(get_inner_width), None, ctx)?;
    let get_inner_height =
        native_fn(ctx, "get innerHeight", 0, state, |_this, _args, state, _ctx| {
            Ok(BoaValue::from(state.borrow().shared.borrow().viewport.get().1 as f64))
        });
    define_accessor(&global, "innerHeight", Some(get_inner_height), None, ctx)?;
    // M215: window.devicePixelRatio — real cell (1.0 default,
    // CDP deviceScaleFactor emulation sets it).
    let get_dpr = native_fn(ctx, "get devicePixelRatio", 0, state, |_this, _args, state, _ctx| {
        Ok(BoaValue::from(state.borrow().shared.borrow().device_pixel_ratio.get() as f64))
    });
    define_accessor(&global, "devicePixelRatio", Some(get_dpr), None, ctx)?;
    // M232: window.matchMedia + MediaQueryList globals.
    crate::media_query_bindings::install_match_media(&global, ctx, state)?;

    // M179: window frame members — `parent` / `top` /
    // `frames` / `length` / `frameElement` / `name`.
    prof_install("shadow+media-query", &mut prof_t);
    crate::frame_bindings::install_window_frame_members(&global, ctx, state)?;

    let url_ctor = build_url_constructor(ctx, state)?;
    global
        .set(js_string!("URL"), url_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;

    // M129: `XMLSerializer` (see `build_xml_serializer_proto`).
    let xml_serializer_ctor = build_xml_serializer_constructor(ctx, state)?;
    global
        .set(
            js_string!("XMLSerializer"),
            xml_serializer_ctor,
            false,
            ctx,
        )
        .map_err(|e| boa_error_to_js(&e, None))?;

    // M243: `DOMParser` (1b) — window realm only.
    prof_install("protos+ctors+element-family", &mut prof_t);
    crate::dom_parser_bindings::install_dom_parser(ctx, state)?;
    crate::document_batch::install_batch_interfaces(ctx, state)?;

    let mo_ctor = build_mutation_observer_constructor(ctx, state)?;
    global
        .set(js_string!("MutationObserver"), mo_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;

    // M83 fetch-companions install order (INVARIANT — keep this
    // order, and keep this comment with it): `blob_bindings`
    // and `abort_bindings` FIRST, then `url_search_params`,
    // `form_data`, `file_reader`, then `crypto` (M84), then
    // `css` (M87), then `scroll` (M88), then `xhr`, `ws`, and
    // `fetch` last (`fetch` is registered near the end of this
    // function). The installs only define constructors; every type check is a per-object
    // `downcast_ref` (`BlobData` / `FormDataData` /
    // `AbortSignalState`), so the order is hygiene, not a
    // correctness dependency — but a future install that reads
    // another API's constructor at install time would silently
    // depend on it, so the order is locked here rather than
    // left to drift.
    //
    // NO-STATICS RULE (M41/M42 isolation): there is NO
    // `OnceLock` anywhere in `veyra-js` and no prototype /
    // constructor reference is stored anywhere — type checks
    // never consult a stored constructor, so no realm state
    // can leak between per-tab runtimes. Do NOT introduce a
    // static / `OnceLock` holding JS values. The one
    // process-wide static, `BOUNDARY_COUNTER: AtomicU64` in
    // `form_data.rs`, is just a `u64` counter (no JS content)
    // and cannot leak realm state.

    // `Blob` (M83) — first: `FormData` / `fetch` / XHR bodies
    // downcast to `BlobData`.
    crate::blob_bindings::install_blob(ctx, state)?;

    // `File` + `FileList` (M195) — right after Blob (the
    // File prototype chains to the Blob prototype).
    crate::blob_bindings::install_file(ctx, state)?;
    // `DataTransfer` + `atob`/`btoa` (M195): Playwright's
    // setInputFiles runs in-page over these (issue 159).
    crate::data_transfer_bindings::install_data_transfer(ctx, state)?;
    crate::data_transfer_bindings::install_atob_btoa(ctx, state)?;

    // `AbortController` / `AbortSignal` (M83) — first:
    // `fetch()` reads `AbortSignal` state at call time.
    crate::abort_bindings::install_abort_controller(ctx, state)?;

    // `URLSearchParams` (M83) — the live `URL.searchParams`
    // binding lives on the URL proto.
    crate::url_search_params::install_url_search_params(ctx, state)?;

    // `Headers` (M166) — `new Headers()` + set / append /
    // delete / get / has / getSetCookie / iteration; the proto
    // was built above, the constructor + global land here.
    crate::headers::install_headers(ctx, state)?;

    // `Response` (M166/M167) + `Request` (M170) — the fetch
    // companions, right after `Headers`. M170 FINDING:
    // `install_response` was defined in M166 but NEVER
    // CALLED — `new Response()` did not exist in any page
    // realm (no gate ever constructed one; the constructor
    // machinery was only reachable through `fetch()`-built
    // responses). Both globals land here.
    install_response(ctx, state)?;
    crate::request_bindings::install_request(ctx, state)?;

    // `FormData` (M83).
    crate::form_data::install_form_data(ctx, state)?;

    // `FileReader` (M83).
    crate::file_reader_bindings::install_file_reader(ctx, state)?;

    // `crypto` (M84): `getRandomValues` / `randomUUID` /
    // `subtle.digest`. After `file_reader`, before `css`.
    crate::crypto_bindings::install_crypto(ctx, state)?;

    // `CSS` (M87): `CSS.supports()` only. After `crypto`,
    // before `scroll`.
    crate::css_bindings::install_css(ctx, state)?;
    // Live CSSOM (M239): CSSStyleSheet + constructable +
    // adoptedStyleSheets; installs Document/ShadowRoot/
    // LinkStyle accessors over the DOM protos built above.
    crate::cssom_bindings::install_cssom(ctx, state)?;

    // `TextEncoder` / `TextDecoder` (M177) — `[Exposed=*]`;
    // the worker scope installs the same pair.
    crate::text_encoding_bindings::install_text_encoding(ctx, state)?;
    // Streams Tier 1 (M253) — lazy accessors only; the JS
    // factory parses on first stream-global access.
    crate::streams_bindings::install_streams_lazy(ctx, state)?;

    // Scrolling (M88): `window.scrollTo` / `Element.scroll*`
    // / `scrollIntoView` / `document.scrollingElement`.
    // After `css`, before `xhr`.
    crate::scroll_bindings::install_scroll(ctx, state)?;

    // `XMLHttpRequest` (M81): async only, over the fetch hook.
    prof_install("domparser+blob..scroll", &mut prof_t);
    crate::xhr_bindings::install_xml_http_request(ctx, state)?;

    // `WebSocket` (M82): Tier 1 async client, one background
    // thread per connection (`veyra-net`).
    prof_install("xhr", &mut prof_t);
    crate::ws_bindings::install_web_socket(ctx, state)?;
    // `EventSource` (M254): lazy accessor, thread in veyra-net.
    crate::eventsource_bindings::install_event_source_lazy(ctx, state)?;
    // M261: Cache Storage Tier 1 (window only).
    crate::cache_bindings::install_caches(ctx, state)?;
    // M268: cookieStore + Compression/DecompressionStream.
    crate::m268_bindings::install_m268(ctx, state)?;

    // `Worker` (M120): Tier 1 dedicated workers — the
    // constructor queues a deferred create action for the
    // engine drain; `MessageEvent` rides with it (the event
    // `postMessage` delivers on both sides).
    prof_install("ws", &mut prof_t);
    crate::worker_bindings::install_worker(ctx, state)?;
    crate::worker_bindings::install_message_event(ctx, state)?;
    // `structuredClone` + `MessageChannel`/`MessagePort`
    // (M193) — after MessageEvent (port delivery builds
    // MessageEvents from its prototype).
    prof_install("worker+message-event", &mut prof_t);
    crate::message_channel_bindings::install_message_channel(ctx, state)?;
    prof_install("message-channel", &mut prof_t);
    crate::broadcast_bindings::install_broadcast_channel(ctx, state)?;
    prof_install("broadcast", &mut prof_t);
    crate::file_picker_bindings::install_file_picker(ctx, state)?;
    prof_install("file-picker", &mut prof_t);
    crate::rejection_bindings::install_promise_rejection_event(ctx, state)?;

    // M67: minimal `IntersectionObserver` (initial entries
    // only — see `intersection.rs` for the honest subset).
    // Puppeteer's `page.click` needs it via
    // `isIntersectingViewport`; without the global every click
    // threw.
    let io_ctor = crate::intersection::build_intersection_observer_constructor(ctx, state)?;
    global
        .set(js_string!("IntersectionObserver"), io_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;

    // M198: `ResizeObserver` Tier 1 (Window-only, like IO).
    let ro_ctor = crate::resize::build_resize_observer_constructor(ctx, state)?;
    global
        .set(js_string!("ResizeObserver"), ro_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;

    global
        .set(js_string!("Node"), node_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;

    // M158: `NodeList` / `HTMLCollection` globals (abstract
    // constructors — `new` and plain calls throw `Illegal
    // constructor`, like `Node`).
    global
        .set(js_string!("NodeList"), nodelist_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    global
        .set(js_string!("HTMLCollection"), htmlcollection_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    // M162: `HTMLFormControlsCollection` / `RadioNodeList`
    // globals (same abstract-constructor shape).
    global
        .set(
            js_string!("HTMLFormControlsCollection"),
            formcontrolscollection_ctor,
            false,
            ctx,
        )
        .map_err(|e| boa_error_to_js(&e, None))?;
    global
        .set(js_string!("RadioNodeList"), radionodelist_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;

    // M103: `XPathResult` (abstract constructor + 10 constants;
    // prototype in `__veyra_refs` as `__xpath_result_proto`).
    prof_install("xhr/ws/worker/message/filepicker", &mut prof_t);
    crate::xpath_bindings::install_xpath_result(ctx, state)?;

    // `Element` / `HTMLElement` / `HTML*Element` / `Range`
    // (M54): abstract constructors (all throw `Illegal
    // constructor`); `Range` is the one constructible global
    // of the set.
    global
        .set(js_string!("Element"), element_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    global
        .set(js_string!("HTMLElement"), html_element_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    global
        .set(js_string!("SVGElement"), svg_element_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    global
        .set(js_string!("DOMStringMap"), dom_string_map_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    // M237: `ValidityState` abstract constructor.
    let validity_state_ctor = crate::validation::validity_state_ctor(ctx, state)?;
    global
        .set(js_string!("ValidityState"), validity_state_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    for (name, ctor) in html_ctors {
        global
            .set(js_string!(name.as_str()), ctor, false, ctx)
            .map_err(|e| boa_error_to_js(&e, None))?;
    }
    global
        .set(js_string!("HTMLUnknownElement"), unknown_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    global
        .set(js_string!("Range"), range_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    global
        .set(js_string!("ShadowRoot"), shadow_root_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    global
        .set(
            js_string!("DocumentFragment"),
            document_fragment_ctor,
            false,
            ctx,
        )
        .map_err(|e| boa_error_to_js(&e, None))?;
    // `Document` / `DOMRect` / `DOMRectReadOnly` / `NodeFilter`
    // / `Selection` (M58). `Document` and `Selection` are
    // abstract constructors (both `new` and plain call throw
    // `Illegal constructor`); `DOMRect` / `DOMRectReadOnly` are
    // constructible; `NodeFilter` is a plain namespace object.
    global
        .set(js_string!("Document"), document_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    // M242 node-family globals (descriptor normalized by
    // the registry sweep at end of install).
    for (name, ctor) in [
        ("CharacterData", character_data_ctor),
        ("Text", text_ctor),
        ("Comment", comment_ctor),
        ("CDATASection", cdata_section_ctor),
        ("ProcessingInstruction", processing_instruction_ctor),
        ("Attr", attr_ctor),
        ("DocumentType", document_type_ctor),
        ("HTMLDocument", html_document_ctor),
    ] {
        crate::interface_registry::define_interface_global(
            ctx,
            name,
            BoaValue::from(ctor),
        )?;
    }
    // M242: DOMTokenList / NamedNodeMap globals over the
    // live protos (classList/attributes instances chain to
    // these objects).
    let token_list_proto = crate::class_list_bindings::token_list_proto(state, ctx);
    let dom_token_list_ctor =
        build_abstract_constructor(ctx, state, "DOMTokenList", &token_list_proto)?;
    crate::interface_registry::define_interface_global(
        ctx,
        "DOMTokenList",
        BoaValue::from(dom_token_list_ctor),
    )?;
    let named_node_map_proto = crate::attr_bindings::named_node_map_proto(state, ctx);
    let named_node_map_ctor =
        build_abstract_constructor(ctx, state, "NamedNodeMap", &named_node_map_proto)?;
    crate::interface_registry::define_interface_global(
        ctx,
        "NamedNodeMap",
        BoaValue::from(named_node_map_ctor),
    )?;
    global
        .set(js_string!("DOMRect"), dom_rect_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    global
        .set(js_string!("DOMRectReadOnly"), dom_rect_readonly_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    global
        .set(js_string!("NodeFilter"), node_filter, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    global
        .set(js_string!("Selection"), selection_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;

    let event_ctor = build_event_constructor(ctx, state, &event_proto)?;
    global
        .set(js_string!("Event"), event_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;

    let custom_event_ctor = build_custom_event_constructor(ctx, state, &custom_event_proto)?;
    global
        .set(js_string!("CustomEvent"), custom_event_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;

    let progress_event_ctor =
        build_progress_event_constructor(ctx, state, &progress_event_proto)?;
    global
        .set(js_string!("ProgressEvent"), progress_event_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;

    let error_event_ctor = build_error_event_constructor(ctx, state, &error_event_proto)?;
    global
        .set(js_string!("ErrorEvent"), error_event_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;

    let page_transition_event_ctor = build_page_transition_event_constructor(
        ctx,
        state,
        &page_transition_event_proto,
    )?;
    global
        .set(
            js_string!("PageTransitionEvent"),
            page_transition_event_ctor,
            false,
            ctx,
        )
        .map_err(|e| boa_error_to_js(&e, None))?;

    let dom_exception_ctor = build_dom_exception_constructor(ctx, state, &dom_exception_proto)?;
    global
        .set(js_string!("DOMException"), dom_exception_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;

    let mouse_event_ctor = build_mouse_event_constructor(ctx, state, &mouse_event_proto)?;
    global
        .set(js_string!("MouseEvent"), mouse_event_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;

    let keyboard_event_ctor =
        build_keyboard_event_constructor(ctx, state, &keyboard_event_proto)?;
    global
        .set(js_string!("KeyboardEvent"), keyboard_event_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;

    let input_event_ctor = build_input_event_constructor(ctx, state, &input_event_proto)?;
    global
        .set(js_string!("InputEvent"), input_event_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;

    let touch_ctor = build_touch_constructor(ctx, state, &touch_proto)?;
    global
        .set(js_string!("Touch"), touch_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;

    let touch_event_ctor = build_touch_event_constructor(ctx, state, &touch_event_proto)?;
    global
        .set(js_string!("TouchEvent"), touch_event_ctor, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;

    // `navigator` (M40): exactly one property
    // (`maxTouchPoints`); nothing else is exposed.
    let navigator = build_navigator(ctx, state)?;
    global
        .set(js_string!("navigator"), navigator, false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;

    // `localStorage` / `sessionStorage` (M49): the per-kind
    // protos are kept in `__veyra_refs`; the instances
    // themselves are Proxies built lazily by `storage_instance`
    // on first access (the hook is not installed yet at
    // install time). The globals are accessors: the getter
    // throws a `SecurityError` `TypeError` for opaque origins
    // (fail closed) and returns the instance otherwise.
    let local_proto = build_storage_proto(ctx, state, StorageKind::Local)?;
    let session_proto = build_storage_proto(ctx, state, StorageKind::Session)?;
    // M248: Storage interface — one shared parent proto both
    // per-kind protos chain to, so `localStorage instanceof
    // Storage` and the session twin both hold (audit M246).
    let storage_proto = JsObject::with_object_proto(ctx.intrinsics());
    local_proto.set_prototype(Some(storage_proto.clone()));
    session_proto.set_prototype(Some(storage_proto.clone()));
    store_in_refs(
        state,
        "__storage_proto",
        BoaValue::from(storage_proto.clone()),
        ctx,
    );
    let storage_ctor = crate::interface_registry::build_illegal_constructor(
        ctx,
        state,
        "Storage",
        &storage_proto,
    )?;
    crate::interface_registry::define_interface_global(
        ctx,
        "Storage",
        BoaValue::from(storage_ctor),
    )?;
    store_in_refs(
        state,
        "__local_storage_proto",
        BoaValue::from(local_proto),
        ctx,
    );
    store_in_refs(
        state,
        "__session_storage_proto",
        BoaValue::from(session_proto),
        ctx,
    );
    let get_local = native_fn(ctx, "get localStorage", 0, state, |_this, _args, state, ctx| {
        storage_instance(state, StorageKind::Local, ctx)
    });
    define_accessor(&global, "localStorage", Some(get_local), None, ctx)?;
    let get_session =
        native_fn(ctx, "get sessionStorage", 0, state, |_this, _args, state, ctx| {
            storage_instance(state, StorageKind::Session, ctx)
        });
    define_accessor(&global, "sessionStorage", Some(get_session), None, ctx)?;

    // IndexedDB (M51): factory + `IDBKeyRange` on the global
    // object (see `indexed_db_bindings::install_indexed_db`).
    prof_install("mid-modules(blob..xpath+window/document)", &mut prof_t);
    crate::indexed_db_bindings::install_indexed_db(ctx, state)?;

    // Window EventTarget (M24): `window` IS the global object, so
    // these methods live on it directly. Listeners are stored in
    // `HostState::window_listeners` (keyed by type only — window
    // is not a node). Semantics mirror the node methods (M7):
    // non-callable listeners ignored, duplicates (same listener +
    // type + capture) not added twice, removal matches capture.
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
            // Deduplicate: same listener + type + capture already
            // registered (spec). The stored callbacks are compared
            // by object identity through `__veyra_refs`.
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
            // Snapshot the candidates first (no state borrow held
            // while comparing identities through `__veyra_refs`).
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
                // M101: `on*` handlers live in the same vec but
                // are a separate registration path —
                // `removeEventListener` must not remove them
                // (spec). The live on* ref ids are exactly the
                // values of `window_on_handlers`.
                if state.borrow().window_on_handlers.values().any(|id| *id == entry.ref_id) {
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
            let result =
                crate::events::dispatch_event_at_window(ctx, state, &event_state, &event_obj);
            Ok(js_bool(result))
        },
    );

    // `window.on*` (M101): the whole GlobalEventHandlers +
    // WindowEventHandlers family, table-driven from the
    // `onpopstate` pattern (M57) — see
    // `install_window_event_handlers`. `onpopstate` is one row
    // of the table; its behavior is unchanged.
    prof_install("indexeddb", &mut prof_t);
    install_window_event_handlers(&global, ctx, state)?;

    // `fetch` — last (see the install-order invariant above).
    set_method(&global, ctx, state, "fetch", 1, |_this, args, state, ctx| {
        fetch_binding(args, state, ctx)
    });

    set_method(&global, ctx, state, "setTimeout", 2, |_this, args, state, ctx| {
        set_timer(TimerKind::Timeout, args, state, ctx)
    });
    set_method(&global, ctx, state, "setInterval", 2, |_this, args, state, ctx| {
        set_timer(TimerKind::Interval, args, state, ctx)
    });
    set_method(&global, ctx, state, "clearTimeout", 1, |_this, args, state, ctx| {
        clear_timer(args, state, ctx);
        Ok(BoaValue::undefined())
    });
    set_method(&global, ctx, state, "clearInterval", 1, |_this, args, state, ctx| {
        clear_timer(args, state, ctx);
        Ok(BoaValue::undefined())
    });
    // `window.reportError(e)` (M175, HTML §8.1.4.6): report
    // an exception `e` for this global — fires the `error`
    // event through the same path as an uncaught throw (a real
    // `ErrorEvent`, cancelable, 5-arg `window.onerror` call).
    // The message is the exception's `message` when it is a
    // string, else the string coercion of the value; the
    // `error` attribute is the value itself. No source /
    // line / column is known (0 / document URL), and the
    // in-error-reporting-mode guard applies (a `reportError`
    // from inside an `onerror` handler does not re-dispatch).
    set_method(&global, ctx, state, "reportError", 1, |_this, args, state, ctx| {
        let arg = args.first().cloned().unwrap_or(BoaValue::undefined());
        crate::events::report_error_event(ctx, state, arg);
        Ok(BoaValue::undefined())
    });
    // `requestAnimationFrame` / `cancelAnimationFrame` (M35):
    // callbacks are queued in `HostState` and drained by
    // `BoaRuntime::tick` — no new thread, no new cadence.
    set_method(
        &global,
        ctx,
        state,
        "requestAnimationFrame",
        1,
        |_this, args, state, ctx| request_animation_frame(args, state, ctx),
    );
    set_method(
        &global,
        ctx,
        state,
        "cancelAnimationFrame",
        1,
        |_this, args, state, ctx| {
            cancel_animation_frame(args, state, ctx);
            Ok(BoaValue::undefined())
        },
    );
    // `performance` (M35): `now()` + `timeOrigin` only.
    let performance = build_performance(ctx, state)?;
    global
        .set(js_string!("performance"), BoaValue::from(performance), false, ctx)
        .map_err(|e| boa_error_to_js(&e, None))?;
    // `window.isSecureContext` (M188): live getter over the
    // document URL (potentially-trustworthy rules).
    let get = native_fn(ctx, "get isSecureContext", 0, state, |_this, _args, state, _ctx| {
        Ok(BoaValue::from(is_secure_context(state)))
    });
    define_accessor(&global, "isSecureContext", Some(get), None, ctx)?;
    // `window.getComputedStyle(element, pseudo?)` (M37;
    // M242 live CSSStyleProperties): values resolve through
    // the style hook at read time. The values come from
    // the engine's style hook; without a hook the runtime is
    // bare and this throws a `TypeError` (never guessed
    // values — a guessed `display` would corrupt the
    // driver's visible-state checks). A non-Element argument
    // is a TypeError; a non-null, non-`""` pseudo returns an
    // EMPTY declaration (Veyra computes no pseudo style).
    set_method(
        &global,
        ctx,
        state,
        "getComputedStyle",
        2,
        |_this, args, state, ctx| {
            let node = arg_node(args, 0)?;
            if !matches!(node.borrow().kind, NodeKind::Element(_)) {
                return Err(type_error(
                    "getComputedStyle requires an Element argument",
                ));
            }
            // M252: a pseudo argument must name a real
            // pseudo-element (Chrome throws SyntaxError
            // otherwise); valid ones return the honest
            // empty declaration (no pseudo style computed).
            let pseudo_non_empty = match args.get(1) {
                None => false,
                Some(v) if v.is_null() || v.is_undefined() => false,
                Some(v) => {
                    let raw = v
                        .to_string(ctx)
                        .map(|s| s.to_std_string_lossy())
                        .unwrap_or_default();
                    if raw.is_empty() {
                        false
                    } else {
                        let name = raw.trim_start_matches(':').to_ascii_lowercase();
                        const PSEUDOS: &[&str] = &[
                            "before", "after", "first-line", "first-letter",
                            "selection", "marker", "placeholder", "backdrop",
                            "file-selector-button", "grammar-error",
                            "spelling-error", "target-text", "highlight",
                            "view-transition", "view-transition-group",
                            "view-transition-image-pair",
                            "view-transition-old", "view-transition-new",
                        ];
                        if !raw.starts_with(':') || !PSEUDOS.contains(&name.as_str()) {
                            return Err(throw_dom_exception(
                                ctx,
                                "SyntaxError",
                                &format!(
                                    "Failed to execute 'getComputedStyle' on 'Window': The pseudo-element provided, '{raw}', is not a valid pseudo-element."
                                ),
                            ));
                        }
                        true
                    }
                }
            };
            // M265: CSS animations/transitions sync before
            // the style read, so a just-changed class reads
            // its transition start value, not the end value.
            crate::waapi_bindings::sync_css_animations(ctx, state);
            // M252: pattern/select overlay fresh before the
            // style read, so :valid in the sheet is honest.
            crate::validation::refresh_overlay_tree(
                ctx,
                &crate::form::tree_root(&node),
                state,
            );
            let hook = state.borrow().shared.borrow().style_hook.clone();
            let Some(hook) = hook else {
                return Err(type_error(
                    "getComputedStyle requires a layout engine (no style hook installed)",
                ));
            };
            let _ = hook(&node);
            computed_style_object(&node, pseudo_non_empty, ctx, state)
                .map(BoaValue::from)
                .map_err(|e| type_error(e.to_string()))
        },
    );
    // Boa 0.22 does NOT define `queueMicrotask` in a default
    // `Context` — provide it as a native that enqueues a generic
    // job running the callback.
    set_method(
        &global,
        ctx,
        state,
        "queueMicrotask",
        1,
        |_this, args, state, ctx| {
            let Some(callback) = args.first().and_then(|v| v.as_object()) else {
                return Err(type_error("queueMicrotask requires a function argument"));
            };
            if JsFunction::from_object(callback.clone()).is_none() {
                return Err(type_error("queueMicrotask requires a function argument"));
            }
            let ref_id = next_ref_id(state);
            store_in_refs(state, &format!("__cb_{ref_id}"), BoaValue::from(callback), ctx);
            let state2 = state.clone();
            let realm = ctx.realm().clone();
            ctx.enqueue_job(
                boa_engine::job::GenericJob::new(
                    move |ctx: &mut Context| {
                        let result = call_stored_callback_thrown(
                            ctx,
                            &state2,
                            ref_id,
                            &BoaValue::undefined(),
                            &[],
                        );
                        state2.borrow_mut().host_jobs_run += 1;
                        delete_from_refs(&state2, &format!("__cb_{ref_id}"), ctx);
                        match result {
                            Ok(_) => Ok(BoaValue::undefined()),
                            Err((err, thrown)) => {
                                crate::events::record_and_report_callback_error(
                                    ctx, &state2, err, thrown,
                                );
                                Ok(BoaValue::undefined())
                            }
                        }
                    },
                    realm,
                )
                .into(),
            );
            Ok(BoaValue::undefined())
        },
    );

    // M234: navigator batch + window globals (self/screen/
    // origin/alert/requestIdleCallback/visualViewport/
    // EventTarget/Image/Audio/Option/DOMMatrix/DOMPoint) +
    // performance entries. Augments the navigator /
    // performance singletons installed above.
    prof_install("window-handlers+misc", &mut prof_t);
    crate::navigator_window_bindings::install_navigator_window(&global, ctx, state)?;

    // M240: canvas globals (ImageData constructor +
    // CanvasRenderingContext2D / CanvasGradient /
    // CanvasPattern interface objects).
    crate::canvas_bindings::install_canvas_globals(&global, ctx, state)?;

    // M257: media globals (TimeRanges/track lists/TextTrack/
    // VTTCue/RemotePlayback/MediaError interface objects).
    crate::media_bindings::install_media_globals(&global, ctx, state)?;

    // M258: WAAPI globals (Animation/KeyframeEffect/
    // AnimationEffect/AnimationTimeline/DocumentTimeline).
    crate::waapi_bindings::install_waapi_globals(&global, ctx, state)?;

    // M235: event constructor batch (UIEvent/Pointer/Wheel/
    // Focus/Drag/Clipboard/Composition/HashChange/PopState/
    // Storage/Close/Animation/Transition/BeforeUnload/
    // Submit/FormData/Toggle).
    crate::event_ctors::install_event_ctors(&global, ctx, state)?;

    // M251: autonomous custom elements registry.
    crate::custom_elements::install_custom_elements(&global, ctx, state)?;

    // M194 (issue 109): Symbol.toStringTag on every host
    // prototype + singleton, once all constructors exist.
    prof_install("navigator+canvas+event-ctors", &mut prof_t);
    install_to_string_tags(ctx, state, false);
    // M242: finish interface-object parent chains +
    // global descriptors from the registry table.
    prof_install("toStringTag-sweep", &mut prof_t);
    crate::interface_registry::wire_interface_chains(
        ctx,
        &HTML_ELEMENT_TABLE
            .iter()
            .map(|(ctor, _)| *ctor)
            .collect::<Vec<_>>(),
    );
    prof_install("registry-sweep", &mut prof_t);

    Ok(())
}

#[cfg(test)]
mod table_label_tests {
    use super::*;

    fn el(tag: &str) -> NodeRef {
        Node::element(tag)
    }

    fn child(parent: &NodeRef, tag: &str) -> NodeRef {
        let c = Node::element(tag);
        append_child(parent, c.clone()).unwrap();
        c
    }

    fn with_id(node: &NodeRef, id: &str) -> NodeRef {
        node.borrow_mut().set_attribute("id", id);
        node.clone()
    }

    fn with_type(node: &NodeRef, ty: &str) -> NodeRef {
        node.borrow_mut().set_attribute("type", ty);
        node.clone()
    }

    fn with_for(node: &NodeRef, for_id: &str) -> NodeRef {
        node.borrow_mut().set_attribute("for", for_id);
        node.clone()
    }

    /// Pointer-equality for node lists (`Vec<NodeRef>` has no `PartialEq`).
    fn same_nodes(a: &[NodeRef], b: &[NodeRef]) -> bool {
        a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| Rc::ptr_eq(x, y))
    }

    /// Mixed thead/tbody/tfoot table, in document order.
    fn mixed_table() -> (NodeRef, Vec<NodeRef>) {
        let doc = Node::document();
        let table = child(&doc, "table");
        let cap = child(&table, "caption");
        let head = child(&table, "thead");
        let r0 = child(&head, "tr");
        let r1 = child(&head, "tr");
        let body1 = child(&table, "tbody");
        let r2 = child(&body1, "tr");
        let r3 = child(&body1, "tr");
        let foot = child(&table, "tfoot");
        let r4 = child(&foot, "tr");
        let body2 = child(&table, "tbody");
        let r5 = child(&body2, "tr");
        let _ = cap;
        (table, vec![r0, r1, r2, r3, r4, r5])
    }

    #[test]
    fn table_rows_interleave_document_order() {
        let (table, rows) = mixed_table();
        assert!(same_nodes(&table_rows(&table), &rows));
        // caption / tHead / tFoot: first child of that tag.
        assert_eq!(
            first_child_element(&table, "caption").unwrap().borrow().tag_name(),
            Some("caption")
        );
        assert_eq!(
            first_child_element(&table, "thead").unwrap().borrow().tag_name(),
            Some("thead")
        );
        assert_eq!(
            first_child_element(&table, "tfoot").unwrap().borrow().tag_name(),
            Some("tfoot")
        );
        // tBodies: both tbody children, in tree order.
        let bodies = child_elements_with_tag(&table, "tbody");
        assert_eq!(bodies.len(), 2);
        // Absent on a bare table.
        let bare = Node::element("table");
        assert!(table_rows(&bare).is_empty());
        assert!(first_child_element(&bare, "caption").is_none());
        assert!(first_child_element(&bare, "thead").is_none());
        assert!(first_child_element(&bare, "tfoot").is_none());
        assert!(child_elements_with_tag(&bare, "tbody").is_empty());
    }

    #[test]
    fn section_rows_and_indices() {
        let (table, rows) = mixed_table();
        // rowIndex counts against the whole table's rows.
        for (i, r) in rows.iter().enumerate() {
            assert_eq!(row_index(r), i as i64, "row {i}");
        }
        // sectionRowIndex counts per section.
        assert_eq!(section_row_index(&rows[0]), 0);
        assert_eq!(section_row_index(&rows[1]), 1);
        assert_eq!(section_row_index(&rows[2]), 0);
        assert_eq!(section_row_index(&rows[3]), 1);
        assert_eq!(section_row_index(&rows[4]), 0);
        assert_eq!(section_row_index(&rows[5]), 0);
        // Section rows are the section's own tr children.
        let head = parent_node(&rows[0]).unwrap();
        assert!(same_nodes(&section_rows(&head), &[rows[0].clone(), rows[1].clone()]));
        // A tr directly under <table> has sectionRowIndex -1
        // but a real rowIndex.
        let direct = child(&table, "tr");
        assert_eq!(section_row_index(&direct), -1);
        assert_eq!(row_index(&direct), 6);
        // Detached tr: -1 both.
        let detached = Node::element("tr");
        assert_eq!(row_index(&detached), -1);
        assert_eq!(section_row_index(&detached), -1);
    }

    #[test]
    fn row_cells_and_cell_index() {
        let (_table, rows) = mixed_table();
        let row = &rows[2];
        let th = child(row, "th");
        let td1 = child(row, "td");
        let td2 = child(row, "td");
        assert!(same_nodes(
            &row_cells(row),
            &[th.clone(), td1.clone(), td2.clone()]
        ));
        assert_eq!(cell_index(&th), 0);
        assert_eq!(cell_index(&td1), 1);
        assert_eq!(cell_index(&td2), 2);
        // Detached cell: -1; a cell whose parent is not a tr: -1.
        let detached = Node::element("td");
        assert_eq!(cell_index(&detached), -1);
        let div = Node::element("div");
        let stray = child(&div, "td");
        assert_eq!(cell_index(&stray), -1);
    }

    #[test]
    fn label_control_explicit_implicit_null() {
        let doc = Node::document();
        // Explicit for=id.
        let lab1 = with_for(&child(&doc, "label"), "nm");
        let input = with_id(&child(&doc, "input"), "nm");
        assert!(label_control(&lab1).map_or(false, |c| Rc::ptr_eq(&c, &input)));
        // Implicit wrapping label.
        let lab2 = child(&doc, "label");
        let wrapped = child(&lab2, "input");
        assert!(label_control(&lab2).map_or(false, |c| Rc::ptr_eq(&c, &wrapped)));
        // No match at all.
        let lab3 = with_for(&child(&doc, "label"), "ghost");
        assert!(label_control(&lab3).is_none());
        // for points at a non-labelable element.
        let div = with_id(&child(&doc, "div"), "dv");
        let _ = div;
        let lab4 = with_for(&child(&doc, "label"), "dv");
        assert!(label_control(&lab4).is_none());
        // Descendant wins over the for target.
        let lab5 = with_for(&child(&doc, "label"), "nm");
        let inner = child(&lab5, "button");
        assert!(label_control(&lab5).map_or(false, |c| Rc::ptr_eq(&c, &inner)));
        // Empty for attribute: no control.
        let lab6 = with_for(&child(&doc, "label"), "");
        assert!(label_control(&lab6).is_none());
    }

    #[test]
    fn labels_explicit_implicit_multiple_empty() {
        let doc = Node::document();
        let input = with_id(&child(&doc, "input"), "a");
        let lab1 = with_for(&child(&doc, "label"), "a");
        let lab2 = child(&doc, "label");
        let _wrapped = child(&lab2, "span");
        // lab2 wraps only a span — not a label of the input.
        assert!(same_nodes(&labels_of(&input), &[lab1.clone()]));
        // A wrapping label joins, in tree order.
        let lab3 = child(&doc, "label");
        let inner = child(&lab3, "input");
        let _ = inner;
        // lab3's control is the inner input, not `input`.
        assert!(same_nodes(&labels_of(&input), &[lab1.clone()]));
        // Second explicit label for the same input (tree order).
        let lab4 = with_for(&child(&doc, "label"), "a");
        assert!(same_nodes(&labels_of(&input), &[lab1.clone(), lab4.clone()]));
        // Unlabelled control: empty array.
        let plain = child(&doc, "input");
        assert!(labels_of(&plain).is_empty());
        // Hidden input is not labelable (gate pins shape (b)).
        let hidden = with_type(&with_id(&child(&doc, "input"), "h"), "hidden");
        assert!(!is_labelable(&hidden));
        // ...but the other labelable tags are.
        for tag in ["button", "meter", "output", "progress", "select", "textarea"] {
            assert!(is_labelable(&Node::element(tag)), "{tag}");
        }
        assert!(!is_labelable(&Node::element("div")));
    }

    #[test]
    fn nested_table_rows_excluded_per_whatwg() {
        // M154 fix-up: WHATWG counts only a `tr` whose nearest
        // table ancestor is the table itself — rows of a nested
        // table are EXCLUDED from the outer table's `rows`
        // (the M154 plan's literal "all tr descendants" rule was
        // wrong here; the §5.1 deviation is closed by this fix).
        let doc = Node::document();
        let outer = child(&doc, "table");
        let r0 = child(&outer, "tr");
        let cell = child(&r0, "td");
        let inner = child(&cell, "table");
        let r1 = child(&inner, "tr");
        assert!(same_nodes(&table_rows(&outer), &[r0.clone()]));
        assert!(same_nodes(&table_rows(&inner), &[r1.clone()]));
        // rowIndex also resolves against the nearest table.
        assert_eq!(row_index(&r0), 0);
        assert_eq!(row_index(&r1), 0);
    }

    // M157: table mutation methods (§5).

    #[test]
    fn insert_row_empty_table_creates_tbody() {
        let table = Node::element("table");
        let (tr, change) = table_insert_row(&table, -1).unwrap();
        assert_eq!(child_elements_with_tag(&table, "tbody").len(), 1);
        let body = child_elements_with_tag(&table, "tbody")
            .into_iter()
            .next()
            .unwrap();
        assert!(same_nodes(&section_rows(&body), &[tr.clone()]));
        assert!(same_nodes(&table_rows(&table), &[tr.clone()]));
        // Step 3: the recorded node is the tbody, not the tr
        // (the tr went into a detached tbody first).
        match &change {
            TableChange::Inserted { parent, added } => {
                assert!(Rc::ptr_eq(parent, &table));
                assert!(Rc::ptr_eq(added, &body));
            }
            _ => panic!("expected an insertion record, got {change:?}"),
        }
    }

    #[test]
    fn insert_row_empty_tbody_appends_without_new_tbody() {
        let table = Node::element("table");
        let body = child(&table, "tbody");
        let (tr, _) = table_insert_row(&table, -1).unwrap();
        assert_eq!(child_elements_with_tag(&table, "tbody").len(), 1);
        assert!(same_nodes(&section_rows(&body), &[tr.clone()]));
    }

    #[test]
    fn insert_row_index_bounds_throw() {
        let (table, rows) = mixed_table();
        assert!(matches!(
            table_insert_row(&table, -2),
            Err(TableOpError::IndexSize)
        ));
        assert!(matches!(
            table_insert_row(&table, rows.len() as i64 + 1),
            Err(TableOpError::IndexSize)
        ));
        // Section bounds are the section's rows, not the table's.
        let head = parent_node(&rows[0]).unwrap();
        assert!(matches!(
            section_insert_row(&head, 3),
            Err(TableOpError::IndexSize)
        ));
        // Cell bounds.
        let row = &rows[2];
        assert!(matches!(
            row_insert_cell(row, -2),
            Err(TableOpError::IndexSize)
        ));
        assert!(matches!(
            row_insert_cell(row, 1),
            Err(TableOpError::IndexSize)
        ));
    }

    #[test]
    fn insert_row_truncates_fractional_index() {
        assert_eq!(to_long(1.5), 1);
        assert_eq!(to_long(-1.5), -1);
        assert_eq!(to_long(2.9), 2);
        assert_eq!(to_long(f64::NAN), 0);
        // At the algorithm level: index 1 lands at 1.
        let (table, rows) = mixed_table();
        let (tr, _) = table_insert_row(&table, 1).unwrap();
        assert_eq!(row_index(&tr), 1);
        assert_eq!(table_rows(&table).len(), rows.len() + 1);
    }

    #[test]
    fn delete_row_minus_one_empty_table_noops() {
        let table = Node::element("table");
        assert!(matches!(
            table_delete_row(&table, -1),
            Ok(TableChange::None)
        ));
        assert!(table_rows(&table).is_empty());
        // deleteRow(0) on the empty table throws.
        assert!(matches!(
            table_delete_row(&table, 0),
            Err(TableOpError::IndexSize)
        ));
    }

    #[test]
    fn create_thead_position_after_caption_colgroup() {
        let table = Node::element("table");
        let cap = child(&table, "caption");
        let cg = child(&table, "colgroup");
        let body = child(&table, "tbody");
        let _r = child(&body, "tr");
        let (head, _) = table_first_or_create(&table, "thead", thead_anchor).unwrap();
        let kids = element_children(&table);
        assert!(same_nodes(&kids, &[cap, cg, head.clone(), body]));
        // Second call returns the same element, no mutation.
        let (again, change) = table_first_or_create(&table, "thead", thead_anchor).unwrap();
        assert!(Rc::ptr_eq(&again, &head));
        assert!(matches!(change, TableChange::None));
    }

    #[test]
    fn create_tbody_always_creates_new() {
        let table = Node::element("table");
        let cap = child(&table, "caption");
        let body0 = child(&table, "tbody");
        let foot = child(&table, "tfoot");
        let (b1, _) = table_create_tbody(&table).unwrap();
        let (b2, _) = table_create_tbody(&table).unwrap();
        assert!(!Rc::ptr_eq(&b1, &b2));
        // After the last tbody each time — b1 lands between
        // body0 and the tfoot, NOT at the table end (§7).
        let kids = element_children(&table);
        assert!(same_nodes(&kids, &[cap, body0, b1, b2, foot]));
    }

    #[test]
    fn insert_cell_always_creates_td() {
        let (_table, rows) = mixed_table();
        let row = &rows[2];
        let _th = child(row, "th");
        let (cell, _) = row_insert_cell(row, -1).unwrap();
        assert_eq!(cell.borrow().tag_name_lower().as_deref(), Some("td"));
        assert_eq!(cell_index(&cell), 1);
        // insertCell(0) before the first cell.
        let (first, _) = row_insert_cell(row, 0).unwrap();
        assert_eq!(cell_index(&first), 0);
        assert_eq!(cell_index(&cell), 2);
    }

    #[test]
    fn section_insert_row_scoped_to_section() {
        let (table, rows) = mixed_table();
        // The thead has 2 rows while the table has 6.
        let head = parent_node(&rows[0]).unwrap();
        assert_eq!(section_rows(&head).len(), 2);
        assert_eq!(table_rows(&table).len(), 6);
        // Index 2 is in range for the table but out of range
        // for the section.
        assert!(matches!(
            section_insert_row(&head, 3),
            Err(TableOpError::IndexSize)
        ));
        let (tr, _) = section_insert_row(&head, 2).unwrap();
        assert_eq!(section_row_index(&tr), 2);
        assert_eq!(row_index(&tr), 2);
        assert_eq!(section_rows(&head).len(), 3);
        // Section deleteRow(-1) removes the section's last row only.
        let change = section_delete_row(&head, -1).unwrap();
        assert!(matches!(change, TableChange::Removed { .. }));
        assert_eq!(section_rows(&head).len(), 2);
        assert_eq!(table_rows(&table).len(), 6);
    }

    #[test]
    fn delete_cell_minus_one_empty_row_noops() {
        let row = Node::element("tr");
        assert!(matches!(
            row_delete_cell(&row, -1),
            Ok(TableChange::None)
        ));
        assert!(row_cells(&row).is_empty());
        assert!(matches!(
            row_delete_cell(&row, 0),
            Err(TableOpError::IndexSize)
        ));
        // With one cell, deleteCell(-1) removes it.
        let _cell = child(&row, "td");
        let change = row_delete_cell(&row, -1).unwrap();
        assert!(matches!(change, TableChange::Removed { .. }));
        assert!(row_cells(&row).is_empty());
    }

    // -- M159: meter / progress / output value IDL --

    fn with_attrs(node: &NodeRef, attrs: &[(&str, &str)]) -> NodeRef {
        for (k, v) in attrs {
            node.borrow_mut().set_attribute(k, v);
        }
        node.clone()
    }

    #[test]
    fn parse_html_float_cases() {
        // Valid per the HTML floating-point rules.
        assert_eq!(parse_html_float("0"), Some(0.0));
        assert_eq!(parse_html_float("23.2"), Some(23.2));
        assert_eq!(parse_html_float(".5"), Some(0.5));
        assert_eq!(parse_html_float("5."), Some(5.0));
        assert_eq!(parse_html_float("+.5e-2"), Some(0.005));
        assert_eq!(parse_html_float("  1.5  "), Some(1.5));
        assert_eq!(parse_html_float("Infinity"), Some(f64::INFINITY));
        assert_eq!(parse_html_float("-Infinity"), Some(f64::NEG_INFINITY));
        assert_eq!(parse_html_float("+Infinity"), Some(f64::INFINITY));
        assert_eq!(parse_html_float("1e3"), Some(1000.0));
        assert_eq!(parse_html_float("-0"), Some(0.0));
        // Errors: empty, NaN, bare inf, trailing junk, hex,
        // no digits.
        for bad in [
            "", "   ", "abc", "NaN", "nan", "inf", "+inf", "-inf", "1abc", "0x10", ".", "e5",
            "1e", "--1", "1.2.3",
        ] {
            assert_eq!(parse_html_float(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn format_js_number_cases() {
        assert_eq!(format_js_number(0.0), "0");
        assert_eq!(format_js_number(-0.0), "0");
        assert_eq!(format_js_number(0.5), "0.5");
        assert_eq!(format_js_number(23.2), "23.2");
        assert_eq!(format_js_number(100.0), "100");
        assert_eq!(format_js_number(1e21), "1e+21");
        assert_eq!(format_js_number(1e-7), "1e-7");
        assert_eq!(format_js_number(1e-6), "0.000001");
        assert_eq!(format_js_number(f64::NAN), "NaN");
        assert_eq!(format_js_number(f64::INFINITY), "Infinity");
        assert_eq!(format_js_number(f64::NEG_INFINITY), "-Infinity");
        assert_eq!(format_js_number(-0.5), "-0.5");
        assert_eq!(format_js_number(100000.0), "100000");
    }

    #[test]
    fn meter_defaults() {
        let m = el("meter");
        assert_eq!(
            meter_values(&m),
            MeterValues {
                minimum: 0.0,
                maximum: 1.0,
                actual: 0.0,
                low: 0.0,
                high: 1.0,
                optimum: 0.5,
            }
        );
    }

    #[test]
    fn meter_reflection_and_clamping() {
        // Full reflection.
        let m = with_attrs(
            &el("meter"),
            &[
                ("min", "0"),
                ("max", "60"),
                ("value", "23.2"),
                ("low", "10"),
                ("high", "50"),
                ("optimum", "40"),
            ],
        );
        let v = meter_values(&m);
        assert_eq!(
            v,
            MeterValues {
                minimum: 0.0,
                maximum: 60.0,
                actual: 23.2,
                low: 10.0,
                high: 50.0,
                optimum: 40.0,
            }
        );
        // Value clamps into [min, max] both ways.
        let hi = with_attrs(&el("meter"), &[("max", "60"), ("value", "99")]);
        assert_eq!(meter_values(&hi).actual, 60.0);
        let lo = with_attrs(&el("meter"), &[("min", "10"), ("value", "-5")]);
        assert_eq!(meter_values(&lo).actual, 10.0);
        // max below min: the maximum IS the minimum.
        let inv = with_attrs(&el("meter"), &[("min", "5"), ("max", "3")]);
        let v = meter_values(&inv);
        assert_eq!((v.minimum, v.maximum, v.actual), (5.0, 5.0, 5.0));
        // low/high/optimum clamps; high below low IS low.
        // (No min/max here, so the range is 0..1: high=5
        // clamps to the maximum 1.0.)
        let lh = with_attrs(
            &el("meter"),
            &[("low", "-10"), ("high", "5"), ("optimum", "99")],
        );
        let v = meter_values(&lh);
        assert_eq!((v.low, v.high, v.optimum), (0.0, 1.0, 1.0));
        let hl = with_attrs(
            &el("meter"),
            &[("min", "0"), ("max", "60"), ("low", "50"), ("high", "10")],
        );
        let v = meter_values(&hl);
        assert_eq!((v.low, v.high), (50.0, 50.0));
        // Optimum defaults to the midpoint of the range.
        let mid = with_attrs(&el("meter"), &[("min", "10"), ("max", "20")]);
        assert_eq!(meter_values(&mid).optimum, 15.0);
        // Negative ranges are legal (no non-negativity rule
        // in the live text — the plan §1 guess was wrong).
        let neg = with_attrs(
            &el("meter"),
            &[("min", "-10"), ("max", "-2"), ("value", "-5")],
        );
        let v = meter_values(&neg);
        assert_eq!((v.minimum, v.maximum, v.actual, v.optimum), (-10.0, -2.0, -5.0, -6.0));
        // Invalid attributes fall back to the per-member
        // default.
        let bad = with_attrs(
            &el("meter"),
            &[
                ("min", "abc"),
                ("max", "abc"),
                ("value", "abc"),
                ("low", "abc"),
                ("high", "abc"),
                ("optimum", "abc"),
            ],
        );
        let v = meter_values(&bad);
        assert_eq!(
            v,
            MeterValues {
                minimum: 0.0,
                maximum: 1.0,
                actual: 0.0,
                low: 0.0,
                high: 1.0,
                optimum: 0.5,
            }
        );
    }

    #[test]
    fn progress_values_cases() {
        // Indeterminate: no value attribute.
        let p = el("progress");
        assert_eq!(
            progress_values(&p),
            ProgressValues {
                determinate: false,
                current: 0.0,
                maximum: 1.0,
            }
        );
        // Determinate, in range.
        let p = with_attrs(&el("progress"), &[("max", "100"), ("value", "30")]);
        assert_eq!(
            progress_values(&p),
            ProgressValues {
                determinate: true,
                current: 30.0,
                maximum: 100.0,
            }
        );
        // Value above the maximum caps at the maximum.
        let p = with_attrs(&el("progress"), &[("value", "5")]);
        assert_eq!(progress_values(&p).current, 1.0);
        // A present-but-invalid value is determinate with
        // current 0.
        let p = with_attrs(&el("progress"), &[("value", "abc")]);
        let v = progress_values(&p);
        assert!(v.determinate && v.current == 0.0);
        // value="0" is determinate with current 0; a
        // negative value is current 0 too.
        let p = with_attrs(&el("progress"), &[("value", "0")]);
        assert!(progress_values(&p).determinate);
        let p = with_attrs(&el("progress"), &[("value", "-3")]);
        assert_eq!(progress_values(&p).current, 0.0);
    }

    #[test]
    fn progress_max_edges() {
        // max <= 0 or unparseable → the maximum is 1.0.
        for bad in ["0", "-3", "abc", ""] {
            let p = with_attrs(&el("progress"), &[("max", bad)]);
            assert_eq!(progress_values(&p).maximum, 1.0, "max={bad:?}");
        }
        let p = with_attrs(&el("progress"), &[("max", "2.5")]);
        assert_eq!(progress_values(&p).maximum, 2.5);
    }

    // -- JS-level member tests (M158 follow-up §2.5 shape) --
    // A real BoaRuntime over a parsed document; `var`
    // throughout (one realm — the M133/M134/M151
    // duplicate-`const` trap).

    #[cfg(feature = "js")]
    fn runtime_for(html: &str) -> crate::runtime::BoaRuntime {
        crate::runtime::BoaRuntime::new(&veyra_html::parse_document(html).document)
            .expect("runtime creation")
    }

    #[cfg(feature = "js")]
    fn eval_bool(rt: &mut crate::runtime::BoaRuntime, src: &str) -> bool {
        match rt.eval(src, "test").expect("eval succeeds") {
            crate::runtime::JsValue::Bool(b) => b,
            other => panic!("expected a boolean from {src:?}, got {other:?}"),
        }
    }

    #[cfg(feature = "js")]
    const MPO_FIXTURE: &str = "<html><head></head><body>\
        <meter id=\"m0\"></meter>\
        <meter id=\"m1\" min=\"0\" max=\"60\" value=\"23.2\" low=\"10\" high=\"50\" optimum=\"40\"></meter>\
        <meter id=\"m2\" min=\"5\" max=\"3\" value=\"99\"></meter>\
        <progress id=\"p0\"></progress>\
        <progress id=\"p1\" max=\"100\" value=\"30\"></progress>\
        <progress id=\"p2\" max=\"0\" value=\"5\"></progress>\
        <output id=\"o0\">42</output>\
        <output id=\"o1\"></output>\
        </body></html>";

    #[test]
    #[cfg(feature = "js")]
    fn meter_js_members() {
        let mut rt = runtime_for(MPO_FIXTURE);
        // Defaults + full reflection + the max<min edge.
        assert!(eval_bool(
            &mut rt,
            "var m0 = document.getElementById('m0'); \
             var m1 = document.getElementById('m1'); \
             var m2 = document.getElementById('m2'); \
             m0.value === 0 && m0.min === 0 && m0.max === 1 && \
             m0.low === 0 && m0.high === 1 && m0.optimum === 0.5 && \
             m1.value === 23.2 && m1.min === 0 && m1.max === 60 && \
             m1.low === 10 && m1.high === 50 && m1.optimum === 40 && \
             m2.min === 5 && m2.max === 5 && m2.value === 5"
        ));
        // Setters write through to the attributes (best
        // representation); reads clamp; negatives are legal.
        assert!(eval_bool(
            &mut rt,
            "var m0 = document.getElementById('m0'); \
             m0.value = 0.75; \
             var a = m0.value === 0.75 && m0.getAttribute('value') === '0.75'; \
             m0.value = 5; \
             var b = m0.value === 1 && m0.getAttribute('value') === '5'; \
             m0.min = -2; \
             var c = m0.min === -2 && m0.getAttribute('min') === '-2'; \
             a && b && c"
        ));
        // instanceof + .labels still works (M154 guard).
        assert!(eval_bool(
            &mut rt,
            "var m0 = document.getElementById('m0'); \
             m0 instanceof HTMLMeterElement && m0.labels.length === 0"
        ));
    }

    #[test]
    #[cfg(feature = "js")]
    fn progress_js_members() {
        let mut rt = runtime_for(MPO_FIXTURE);
        // Indeterminate vs determinate vs max<=0.
        assert!(eval_bool(
            &mut rt,
            "var p0 = document.getElementById('p0'); \
             var p1 = document.getElementById('p1'); \
             var p2 = document.getElementById('p2'); \
             p0.value === 0 && p0.position === -1 && p0.max === 1 && \
             p1.value === 30 && p1.max === 100 && p1.position === 0.3 && \
             p2.max === 1 && p2.value === 1 && p2.position === 1"
        ));
        // Setting value flips an indeterminate bar to
        // determinate.
        assert!(eval_bool(
            &mut rt,
            "var p0 = document.getElementById('p0'); \
             p0.value = 0.5; \
             p0.value === 0.5 && p0.position === 0.5 && \
             p0.getAttribute('value') === '0.5'"
        ));
        // instanceof + .labels still works (M154 guard).
        assert!(eval_bool(
            &mut rt,
            "var p0 = document.getElementById('p0'); \
             p0 instanceof HTMLProgressElement && p0.labels.length === 0"
        ));
    }

    #[test]
    #[cfg(feature = "js")]
    fn output_js_value_default_value_type() {
        let mut rt = runtime_for(MPO_FIXTURE);
        // Fresh elements read their text content; `type`
        // is "output" and readonly.
        assert!(eval_bool(
            &mut rt,
            "var o0 = document.getElementById('o0'); \
             var o1 = document.getElementById('o1'); \
             o0.value === '42' && o0.defaultValue === '42' && \
             o0.type === 'output' && o0 instanceof HTMLOutputElement && \
             o1.value === '' && o1.defaultValue === ''"
        ));
        assert!(eval_bool(
            &mut rt,
            "var o0 = document.getElementById('o0'); \
             try { o0.type = 'x'; } catch (e) {} \
             o0.type === 'output'"
        ));
    }

    #[test]
    #[cfg(feature = "js")]
    fn output_js_value_mode_freezes_default() {
        let mut rt = runtime_for(MPO_FIXTURE);
        // Setting value freezes the default at the old text;
        // setting defaultValue in value mode touches only
        // the default.
        assert!(eval_bool(
            &mut rt,
            "var o0 = document.getElementById('o0'); \
             o0.value = '7'; \
             var a = o0.value === '7' && o0.defaultValue === '42' && \
                     o0.textContent === '7'; \
             o0.defaultValue = '9'; \
             var b = o0.defaultValue === '9' && o0.value === '7' && \
                     o0.textContent === '7'; \
             a && b"
        ));
    }

    #[test]
    #[cfg(feature = "js")]
    fn output_js_default_value_set_replaces_text() {
        let mut rt = runtime_for(MPO_FIXTURE);
        // In default mode, setting defaultValue replaces the
        // text; a later direct text change moves the default
        // with it.
        assert!(eval_bool(
            &mut rt,
            "var o1 = document.getElementById('o1'); \
             o1.defaultValue = 'hi'; \
             var a = o1.defaultValue === 'hi' && o1.value === 'hi' && \
                     o1.textContent === 'hi'; \
             o1.textContent = 'yo'; \
             var b = o1.defaultValue === 'yo' && o1.value === 'yo'; \
             a && b"
        ));
    }

    #[test]
    #[cfg(feature = "js")]
    fn output_js_noop_value_set_flips_mode() {
        let mut rt = runtime_for(MPO_FIXTURE);
        // Even a no-op `.value` set flips the element into
        // value mode (Chromium sets the flag before the
        // equality early-return): a later direct text change
        // no longer moves the default.
        assert!(eval_bool(
            &mut rt,
            "var o0 = document.getElementById('o0'); \
             o0.value = '42'; \
             o0.textContent = 'x'; \
             o0.defaultValue === '42' && o0.value === 'x'"
        ));
    }

    // M160: the synchronous pushState fold — pure helper, no
    // Boa needed. A push from the middle of the history
    // (after back()) truncates the forward entries: the new
    // length is index + 2, not length + 1.
    #[test]
    fn fold_history_action_push_from_start() {
        // Fresh page: length 1, index 0 → push → length 2,
        // index 1.
        assert_eq!(crate::runtime::fold_history_action(1, 0, true), (2, 1));
    }

    #[test]
    fn fold_history_action_push_from_middle() {
        // Three entries, current index 1 (went back once) →
        // push truncates the forward entry: length 3, index 2.
        assert_eq!(crate::runtime::fold_history_action(3, 1, true), (3, 2));
    }

    #[test]
    fn fold_history_action_push_twice() {
        // Two pushes in one script: the second fold reads the
        // first fold's cells.
        let (len, index) = crate::runtime::fold_history_action(1, 0, true);
        assert_eq!(crate::runtime::fold_history_action(len, index, true), (3, 2));
    }

    #[test]
    fn fold_history_action_replace_unchanged() {
        // Replace never moves the position or the length.
        assert_eq!(crate::runtime::fold_history_action(3, 1, false), (3, 1));
        assert_eq!(crate::runtime::fold_history_action(1, 0, false), (1, 0));
    }
}

/// M167: `try_consume` unit tests (pure Rust, no Boa). This
/// module lives in `bindings.rs`, which is `#[cfg(feature =
/// "js")]` — so these run in default / realtext / nodefault
/// but NOT in the stub battery (`--no-default-features`).
#[cfg(test)]
mod response_body_tests {
    use super::*;

    fn data(body: Option<Vec<u8>>) -> ResponseData {
        ResponseData {
            body,
            used: Cell::new(false),
            body_stream: Cell::new(0),
            status: 200,
            status_text: "OK".to_string(),
            url: "http://example.com/x".to_string(),
            response_type: "basic".to_string(),
            redirected: false,
            headers: vec![],
            headers_guard: HeadersGuard::Immutable,
        }
    }

    #[test]
    fn try_consume_fresh_marks_used() {
        let d = data(Some(b"hello".to_vec()));
        assert_eq!(try_consume(&d).unwrap(), b"hello".to_vec());
        assert!(d.used.get(), "first consume marks the body used");
    }

    #[test]
    fn try_consume_second_rejects() {
        let d = data(Some(b"hello".to_vec()));
        assert!(try_consume(&d).is_ok());
        let err = try_consume(&d).unwrap_err();
        assert!(
            err.contains("already used"),
            "second consume rejects: {err}"
        );
        assert!(d.used.get(), "stays used after the rejected consume");
    }

    #[test]
    fn try_consume_null_body_stays_unused() {
        // Fetch §5.3 consume-body step 5: a null body resolves
        // empty WITHOUT disturbing — `bodyUsed` stays false,
        // and a repeat consume still resolves (never unusable).
        let d = data(None);
        assert_eq!(try_consume(&d).unwrap(), b"".to_vec());
        assert!(!d.used.get(), "null body never marks used");
        assert_eq!(try_consume(&d).unwrap(), b"".to_vec());
        assert!(!d.used.get(), "still unused after a repeat null consume");
    }
}
