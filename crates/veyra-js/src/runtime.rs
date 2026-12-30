//! `BoaRuntime`: one JavaScript runtime per loaded document.
//!
//! With the `js` feature on this wraps a Boa 0.22 `Context` with the
//! Veyra bindings installed (`bindings::install_globals`). With the
//! feature off the same public API exists as an inert stub: `eval`
//! errors, timers never fire, scripts never run, and event dispatch
//! falls back to the Rust-only walk in `veyra-dom` — so `Engine`
//! needs no `cfg` gates for JS.
//!
//! ## Why logs live in two places
//!
//! Native functions (console, timer callbacks) only ever hold
//! `Rc<RefCell<HostState>>`, so they append to the *staging*
//! buffers in `HostState`. A `&[T]` borrowed out of a `RefCell`
//! cannot be returned from a `&self` method, so every public entry
//! point that can run JS (`eval`, `tick`, `drain_jobs`,
//! `dispatch_event`) drains staging into the plain `Vec`s owned by
//! `BoaRuntime` before returning — `console_logs()` /
//! `script_errors()` then return slices of those owned vecs, which
//! is sound. Nothing observable is ever left in staging between
//! calls.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::indexed_db::IdbValue;
use veyra_core::CredentialsMode;
use veyra_dom::{get_elements_by_tag_name, Document, Node, NodeRef};

#[cfg(feature = "js")]
use boa_engine::builtins::promise::PromiseState;
#[cfg(feature = "js")]
use boa_engine::object::builtins::JsPromise;
#[cfg(feature = "js")]
use boa_engine::object::builtins::JsArray;
#[cfg(feature = "js")]
use boa_engine::property::PropertyKey;
#[cfg(feature = "js")]
use boa_engine::{Context, JsError as BoaError, JsObject, JsString, JsValue as BoaValue, Module, Source};

/// Default per-script size cap (1 MiB). A larger script is skipped
/// and recorded as an error, never truncated silently.
/// M220 A200-M6: real bundles routinely exceed 1 MiB.
pub const DEFAULT_MAX_SCRIPT_BYTES: usize = 8 * 1024 * 1024;

/// Maximum effective serialization depth (M23): the BiDi spec
/// leaves `maxObjectDepth` unbounded by default, but an unbounded
/// recursive walk is a stack-overflow vector on a hostile page (a
/// 100k-deep nesting would blow the engine thread's stack). 512 is
/// far deeper than any real `evaluate` result; the node budget is
/// the second guard.
const SERIALIZE_MAX_DEPTH: u32 = 512;
/// Maximum serialized nodes per `serialize_object` call (M23):
/// terminates cyclic / heavily-shared graphs that the depth cap
/// alone cannot bound (a cycle re-serializes at every level until
/// the depth cap, and a shared subtree is serialized at every
/// occurrence).
const SERIALIZE_MAX_NODES: usize = 100_000;

/// Opaque handle for a JS object that outlived an `eval`. Objects
/// live inside the runtime; the host only ever holds the id.
pub type JsObjectId = u64;

/// A JS value, as seen from the host. M214: BigInt is modelled
/// (decimal string — the BiDi/CDP wire form); Symbol is still
/// stringified, and any object (including functions) becomes an
/// opaque `Object` id.
#[derive(Debug, Clone, PartialEq)]
pub enum JsValue {
    Undefined,
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    BigInt(String),
    Object(JsObjectId),
}

/// M214: one node of the `serialize_object` walk — a typed tree
/// instead of `serde_json::Value`, because a nested BigInt has
/// no JSON representation (the old walk failed whole-object on
/// one BigInt leaf). BiDi maps `BigInt` to
/// `{type: 'bigint', value: '<decimal>'}` in pairs; the CDP
/// `returnByValue` conversion refuses a tree containing one
/// (handle-only, the pre-M214 behaviour).
#[derive(Debug, Clone, PartialEq)]
pub enum SerializedValue {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    BigInt(String),
    Array(Vec<SerializedValue>),
    Object(Vec<(String, SerializedValue)>),
}

impl SerializedValue {
    pub fn is_array(&self) -> bool {
        matches!(self, SerializedValue::Array(_))
    }
    /// CDP `returnByValue` JSON form; `None` when the tree
    /// contains a BigInt (no honest JSON leaf for it).
    pub fn to_json(&self) -> Option<serde_json::Value> {
        Some(match self {
            SerializedValue::Null => serde_json::Value::Null,
            SerializedValue::Bool(b) => serde_json::Value::Bool(*b),
            SerializedValue::Number(n) => match serde_json::Number::from_f64(*n) {
                Some(n) => serde_json::Value::Number(n),
                None => serde_json::Value::Null,
            },
            SerializedValue::String(s) => serde_json::Value::String(s.clone()),
            SerializedValue::BigInt(_) => return None,
            SerializedValue::Array(items) => serde_json::Value::Array(
                items.iter().map(|i| i.to_json()).collect::<Option<Vec<_>>>()?,
            ),
            SerializedValue::Object(pairs) => serde_json::Value::Object(
                pairs
                    .iter()
                    .map(|(k, v)| Some((k.clone(), v.to_json()?)))
                    .collect::<Option<serde_json::Map<_, _>>>()?,
            ),
        })
    }
}

/// One own (or inherited, when `own_only` is false) property of
/// a live object, for CDP `Runtime.getProperties` (M27).
/// `is_node` marks DOM-node values, so the server can tag their
/// RemoteObjects with `subtype: "node"` (Playwright's
/// `createHandle` only builds an `ElementHandle` for those).
/// `enumerable` comes from the JS engine itself (`Object.keys`,
/// M31 — see `BoaRuntime::enumerable_keys`): it is never guessed
/// in Rust, so a non-enumerable property (`length`, a
/// `defineProperty` with `enumerable: false`) honestly reports
/// `false`. Boa 0.22 exposes no public descriptor query (same
/// note as `serialize_object_value`); `Object.keys` is the
/// engine's own answer instead.
#[derive(Debug, Clone)]
pub struct ObjectProperty {
    pub name: String,
    pub value: JsValue,
    pub is_node: bool,
    pub enumerable: bool,
}

/// One argument to a `callFunctionOn`-style call (CDP
/// `Runtime.callFunctionOn`, M21). A plain host value maps
/// directly; a live object passes by its handle (resolved back
/// to the stored Boa value); a JSON literal (compact text) is
/// materialized in the page as a parenthesized literal — the
/// shape clients serialize plain objects/arrays in (e.g.
/// Playwright's evaluation-argument encoding `{v: ...}` /
/// `{a: [...], id: ...}`), which must reach the page as a JS
/// object with exactly that structure.
///
/// `NodeSharedId` (M53, BiDi): a DOM node by its BiDi
/// `sharedId`. The runtime CANNOT resolve it — the node store
/// lives in the engine (`TabJs`), not in the runtime — so the
/// engine resolves it to an `ObjectId` BEFORE delegating here
/// (`Engine::call_function_on`). A `NodeSharedId` reaching
/// `call_function_on_inner` is a host bug and errors honestly
/// instead of resolving nowhere.
#[derive(Debug, Clone)]
pub enum CallArgument {
    Value(JsValue),
    ObjectId(JsObjectId),
    Json(String),
    NodeSharedId(String),
}

/// A JavaScript-level error, as reported to the host. `line` is
/// M128: Boa 0.22 surfaces the throw position only inside the
/// message string — but NOT in the `(unknown at:LINE:COL)` shape
/// M7 assumed. Live probes (`veyra js-eval`, 2026-11-23):
/// `Error: boom-1 (js-eval:1:7)` + `    at <main> (js-eval:1:7)`;
/// a string throw has no position on the first line (only the
/// first stack frame carries it); a SyntaxError reports
/// `at line 1, col 7 (native)`. `parse_boa_error_position`
/// (below) parses all three shapes out of the message, and
/// `boa_error_to_js` populates `line`/`column` from it — before
/// M128 `line` was never populated anywhere in veyra-js.
/// Both are 1-based, exactly as Boa reports them; CDP converts
/// to 0-based at the protocol layer (M96).
#[derive(Debug, Clone)]
pub struct JsError {
    pub message: String,
    pub filename: Option<String>,
    pub line: Option<u32>,
    /// 1-based column of the throw, when Boa reported one (M128).
    pub column: Option<u32>,
}

impl JsError {
    pub fn new(message: impl Into<String>) -> Self {
        JsError {
            message: message.into(),
            filename: None,
            line: None,
            column: None,
        }
    }

    pub fn with_filename(mut self, filename: impl Into<String>) -> Self {
        self.filename = Some(filename.into());
        self
    }
}

impl fmt::Display for JsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.filename {
            Some(name) => write!(f, "{name}: {}", self.message),
            None => write!(f, "{}", self.message),
        }
    }
}

impl std::error::Error for JsError {}

/// The result of one `fetch()` call, as produced by the host hook.
/// `status_text` is NOT on the wire in M8: the binding derives it
/// from `status` via a static reason-phrase table (see
/// `bindings::reason_phrase`).
#[derive(Debug, Clone)]
pub struct FetchResult {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// Final URL after redirects (the `Response.url` value).
    pub final_url: String,
    /// M152: at least one redirect hop was followed — the
    /// `Response.redirected` value (Fetch §5.5: true iff the
    /// response's URL list has more than one entry).
    pub redirected: bool,
}

/// The host side of `fetch()`: `(url, method, headers, body, credentials)` →
/// the response, or an error string (which the binding turns into
/// a rejected promise with a `TypeError`). `Engine` installs a hook
/// backed by its `ResourceLoader` (same client, cache, cookies,
/// redirect and TLS rules as navigation); without a hook, `fetch()`
/// rejects. The plan's contract was `(url, method)`; the headers
/// parameter is additive so `init.headers` works end-to-end (see
/// RESOURCE_EVALUATION.md §8). M65: `body` is the request body
/// (`Some` for a POST with a string body, `None` for a GET).
/// M140: the 5th parameter is the credentials mode for the fetch
/// (`fetch()`'s `init.credentials`, XHR's `withCredentials`, or
/// `Omit` for a preflight) — the client enforces it per hop.
/// M202: host hook answering "does HSTS cover this host?"
/// for the ws: -> wss: upgrade in the WebSocket binding.
pub type HstsHook = Rc<dyn Fn(&str) -> bool>;

/// M220 A200-M7: host hook resolving the `Cookie` header for a
/// WebSocket handshake: `(ws_url, document_url) -> Option<String>`.
pub type WsCookieHook = Rc<dyn Fn(&str, Option<&str>) -> Option<String>>;

/// M233: host hook for `document.cookie`:
/// `(document_url, None)` reads the cookie string for that
/// URL (non-HttpOnly, `""` when none); `(document_url,
/// Some(value))` stores one cookie-string (the setter) and
/// the return is ignored. Backed by the browser context's
/// cookie jar in the engine.
pub type DocumentCookieHook = Rc<dyn Fn(&str, Option<&str>) -> String>;

/// M245: user-prompt hook (BiDi `handleUserPrompt`): called
/// with (type, message, default value) from alert/confirm/
/// prompt; returns (accepted, user text). `None` from the
/// hook = no automation handler — the binding auto-dismisses
/// exactly as before M245. The hook may BLOCK the JS thread
/// waiting for the automation decision (the network-pause
/// model); it must bound that wait itself.
pub type PromptHook = Rc<dyn Fn(&str, &str, Option<&str>) -> Option<(bool, Option<String>)>>;

pub type FetchHook = Rc<
    dyn Fn(
            &str,
            &str,
            &[(String, String)],
            Option<&[u8]>,
            CredentialsMode,
        ) -> Result<FetchResult, String>,
>;

/// M208 (A200-H11): one owned `fetch()` / XHR network request
/// handed to the async hook — everything the host needs to run
/// the request on another thread (no borrows into JS state).
#[derive(Debug, Clone)]
pub struct AsyncFetchRequest {
    pub url: String,
    pub method: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    pub credentials: CredentialsMode,
}

/// M208 (A200-H11): the async host side of `fetch()` / XHR.
/// Returns `Some(rx)` when the request was dispatched (the
/// result arrives on the channel; `BoaRuntime::tick` polls it
/// and settles the promise / XHR delivery), or `None` when the
/// host cannot run it asynchronously (e.g. the HTTP client
/// cannot fork — test doubles) — the caller then falls back to
/// the synchronous `FetchHook` exactly as before M208.
pub type AsyncFetchHook = Rc<
    dyn Fn(
        AsyncFetchRequest,
    ) -> Option<std::sync::mpsc::Receiver<Result<FetchResult, String>>>,
>;

/// The host side of `HTMLImageElement.complete` /
/// `naturalWidth` / `naturalHeight` (M54): `(resolved_url)` →
/// the load outcome for that URL in the current document, or
/// `None` when the URL was never attempted. `Engine` installs a
/// hook backed by the tab's per-load image-state map
/// (populated by `load_images`); without a hook, every `src`d
/// image reads as never-attempted (`complete === false`,
/// natural size 0) — never a guessed `true`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageState {
    /// Decoded successfully; the intrinsic (pixel) size.
    Loaded(u32, u32),
    /// Fetch or decode failed (a 4xx/5xx is a fetch failure
    /// here — the loader returns `Err` for those).
    Failed,
}

/// `(resolved_url)` → the image load outcome, or `None` when
/// the URL was never attempted. See `ImageState`.
pub type ImageHook = Rc<dyn Fn(&str) -> Option<ImageState>>;

/// M240: `(resolved_url)` → the decoded pixels for
/// `drawImage` / `createPattern` with an `<img>` source,
/// backed by the engine's image cache. `None` = not decoded
/// (never attempted, failed, or evicted) — the binding then
/// throws `InvalidStateError` like a broken image.
pub type ImagePixelsHook =
    Rc<dyn Fn(&str) -> Option<Rc<veyra_resource::DecodedImage>>>;

/// The host side of `Element.getBoundingClientRect()` (M35):
/// `(node)` → its border box `(x, y, width, height)` in CSS px,
/// viewport-relative, or `None` when the node has no layout box
/// (`display:none`, detached, never laid out). `Engine` installs
/// a hook backed by its geometry map, refreshed on every layout
/// rebuild; without a hook, `getBoundingClientRect()` throws a
/// `TypeError` (never fake zeros). The tuple keeps `veyra-js`
/// free of a `veyra-layout` dependency.
pub type LayoutHook = Rc<dyn Fn(&NodeRef) -> Option<(f32, f32, f32, f32)>>;

/// The host side of `window.getComputedStyle()` /
/// `Element.checkVisibility()` (M37): `(node)` → the node's
/// computed style, or `None` when the node has no entry in the
/// engine's style map (detached nodes — the map only covers
/// elements of the active document). `Engine` installs a hook
/// backed by its flat style snapshot, refreshed whenever the
/// style map is rebuilt; without a hook, both methods throw a
/// `TypeError` instead of returning guessed values. The `Rc`
/// keeps the per-call cost a pointer clone, not a 72-entry map
/// clone.
pub type StyleHook = Rc<dyn Fn(&NodeRef) -> Option<Rc<veyra_style::ComputedStyle>>>;

/// The host side of `document.elementFromPoint()` /
/// `document.elementsFromPoint()` (M37): `(x, y)` → the elements
/// whose border boxes contain the point, topmost first (deepest,
/// ties broken by later document order — the non-positioned
/// paint-order approximation, see `hit_test` in
/// `veyra-engine-api`). `Engine` installs a hook backed by its
/// geometry map (refreshed on every layout rebuild) over the
/// current document root; without a hook, both methods throw a
/// `TypeError` instead of returning a guessed element.
pub type HitTestHook = Rc<dyn Fn(f64, f64) -> Vec<NodeRef>>;

/// The host side of scrolling (M88): `(node, x, y)` → scroll
/// the node to that offset, clamped to its max, and update the
/// shared scroll maps synchronously (so a `scrollTop` read in
/// the same script sees the new value). Returns `true` when the
/// node scrolled (a scroll container, or the document element —
/// scrolling `<html>` scrolls the document); `false` when the
/// node cannot scroll (never laid out, detached, not a scroll
/// container). `Engine` installs a hook backed by the tab's
/// `ScrollMaps` (see `crate::scroll`); without a hook, every
/// scroll member throws a `TypeError` instead of pretending
/// to scroll. The hook is the ONLY way JS reaches the
/// compositor's `scroll_node` — the Engine syncs the maps to
/// the compositor in `after_js_for`.
pub type ScrollHook = Rc<dyn Fn(&NodeRef, f32, f32) -> bool>;

/// Init for a host-dispatched `MouseEvent` (M37). `screen_x` /
/// `screen_y` equal the client coordinates when the host does not
/// know better (there is one screen: the viewport). Defaults are
/// the host-dispatch defaults: bubbles + cancelable + composed.
#[derive(Debug, Clone, Copy)]
pub struct MouseEventInit {
    pub client_x: f64,
    pub client_y: f64,
    pub screen_x: f64,
    pub screen_y: f64,
    pub button: i32,
    pub buttons: u32,
    pub detail: u32,
    /// M235: CDP modifier mask (1=Alt, 2=Ctrl, 4=Meta,
    /// 8=Shift) and movement delta from the previous host
    /// mouse position.
    pub modifiers: u32,
    pub movement_x: f64,
    pub movement_y: f64,
    pub bubbles: bool,
    pub cancelable: bool,
    pub composed: bool,
}

impl Default for MouseEventInit {
    fn default() -> Self {
        MouseEventInit {
            client_x: 0.0,
            client_y: 0.0,
            screen_x: 0.0,
            screen_y: 0.0,
            button: 0,
            buttons: 0,
            detail: 0,
            modifiers: 0,
            movement_x: 0.0,
            movement_y: 0.0,
            bubbles: true,
            cancelable: true,
            composed: true,
        }
    }
}

/// One touch point (M40): the Rust shape of a `Touch` — plain
/// data, no GC-managed pointers (`target` is a `NodeRef`, like
/// the other node fields `EventState` carries). `page_x` /
/// `page_y` and `screen_x` / `screen_y` equal the client
/// coordinates in Veyra (no scrolling, one screen: the
/// viewport); the engine fills them that way and the `Touch`
/// constructor defaults them the same way. Defaults are the
/// constructor defaults: radius 1, rotation 0, force 1.
#[derive(Debug, Clone)]
pub struct TouchPoint {
    pub identifier: i64,
    pub target: Option<NodeRef>,
    pub client_x: f64,
    pub client_y: f64,
    pub page_x: f64,
    pub page_y: f64,
    pub screen_x: f64,
    pub screen_y: f64,
    pub radius_x: f64,
    pub radius_y: f64,
    pub rotation_angle: f64,
    pub force: f64,
}

impl Default for TouchPoint {
    fn default() -> Self {
        TouchPoint {
            identifier: 0,
            target: None,
            client_x: 0.0,
            client_y: 0.0,
            page_x: 0.0,
            page_y: 0.0,
            screen_x: 0.0,
            screen_y: 0.0,
            radius_x: 1.0,
            radius_y: 1.0,
            rotation_angle: 0.0,
            force: 1.0,
        }
    }
}

/// Init for a host-dispatched `TouchEvent` (M40): the three
/// touch lists plus the modifier flags and the dispatch flags.
/// Built by `Engine::dispatch_touch_event` from its active-touch
/// tracking; the `TouchEvent` constructor in bindings.rs builds
/// the same `EventState` fields from a JS init dict.
#[derive(Debug, Clone, Default)]
pub struct TouchEventInit {
    pub touches: Vec<TouchPoint>,
    pub target_touches: Vec<TouchPoint>,
    pub changed_touches: Vec<TouchPoint>,
    pub alt_key: bool,
    pub ctrl_key: bool,
    pub meta_key: bool,
    pub shift_key: bool,
    pub bubbles: bool,
    pub cancelable: bool,
    pub composed: bool,
}

/// Init for a dispatched `KeyboardEvent` (M38) — the fields the
/// `KeyboardEvent.prototype` accessors read, plus the dispatch
/// flags. Built by `BoaRuntime::dispatch_key_event` from the CDP
/// parameters (the driver supplies `key` / `code` / `text` /
/// `windowsVirtualKeyCode` / `location` / `modifiers`).
#[derive(Debug, Clone)]
pub struct KeyboardEventInit {
    pub bubbles: bool,
    pub cancelable: bool,
    pub composed: bool,
    pub key: String,
    pub code: String,
    pub key_code: i32,
    pub char_code: i32,
    pub location: i32,
    pub repeat: bool,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub meta: bool,
}

impl Default for KeyboardEventInit {
    fn default() -> Self {
        KeyboardEventInit {
            bubbles: true,
            cancelable: true,
            composed: true,
            key: String::new(),
            code: String::new(),
            key_code: 0,
            char_code: 0,
            location: 0,
            repeat: false,
            ctrl: false,
            shift: false,
            alt: false,
            meta: false,
        }
    }
}

/// Init for a dispatched `InputEvent` (M38) — `data` is `None`
/// for deletions and `insertLineBreak`.
#[derive(Debug, Clone)]
pub struct InputEventInit {
    pub bubbles: bool,
    pub cancelable: bool,
    pub composed: bool,
    pub data: Option<String>,
    pub input_type: String,
    pub is_composing: bool,
}

impl Default for InputEventInit {
    fn default() -> Self {
        InputEventInit {
            bubbles: true,
            cancelable: false,
            composed: true,
            data: None,
            input_type: String::new(),
            is_composing: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsoleLevel {
    Log,
    Info,
    Warn,
    Error,
    /// `console.debug` (M161): a real level, not an alias of
    /// `Log` — Playwright's `setContent` tags its evaluate
    /// with `console.debug(tag)` and only honors the tag when
    /// the console message type is `"debug"` (its
    /// `interceptConsoleMessage` returns false otherwise), so
    /// a `Log` mapping would silently hang `setContent` on
    /// the `load` wait.
    Debug,
}

#[derive(Debug, Clone)]
pub struct ConsoleEntry {
    pub level: ConsoleLevel,
    pub message: String,
}

/// The seam for a future engine swap. Covers evaluation, jobs and
/// console only — the DOM bindings are implemented against
/// `BoaRuntime` concretely (see the honesty note in `lib.rs`).
pub trait JsRuntime {
    fn eval(&mut self, source: &str, filename: &str) -> Result<JsValue, JsError>;
    /// Like `eval`, but when the completion value is a Promise it
    /// drains microtask jobs until the promise settles and returns
    /// the settled value (or the rejection reason as a `JsError`).
    /// The default implementation is plain `eval` (no promise
    /// handling) — the real runtime overrides it. A promise that
    /// waits on a FUTURE timer or a fetch never settles here and
    /// errors instead of hanging: the engine is synchronous and
    /// Boa has no interrupt. (M35: while awaiting, the real
    /// runtime also pumps `tick`, so a promise waiting on a
    /// tick-driven callback with no delay — `requestAnimationFrame`,
    /// an already-due timer — DOES settle; see
    /// `await_promise_value`.) M105: `wait: Some(bound)` lets
    /// the real runtime sleep-slice until the promise settles
    /// or the bound elapses (BiDi only); the default ignores it.
    fn eval_awaited(
        &mut self,
        source: &str,
        filename: &str,
        wait: Option<Duration>,
    ) -> Result<JsValue, JsError> {
        let _ = wait;
        self.eval(source, filename)
    }
    /// Start an awaited evaluation (M111 §2.9): like
    /// `eval_awaited`, but a promise that is still pending after
    /// the fast drain rounds comes back as `Pending(id)` instead
    /// of blocking — the engine polls it with `poll_awaited`
    /// while ticking ALL runtimes. The default (stub) never
    /// produces a promise: plain `eval`, always `Settled`.
    fn eval_awaited_start(
        &mut self,
        source: &str,
        filename: &str,
    ) -> Result<AwaitedStart, JsError> {
        self.eval(source, filename).map(AwaitedStart::Settled)
    }
    /// Poll a pending awaited promise (M111 §2.9): drain microtask
    /// jobs once and report the settlement — `Some(Ok(value))` /
    /// `Some(Err(reason))` when settled, `None` while pending.
    /// The default never sees a `Pending` id (the stub's
    /// `eval_awaited_start` always settles), so it reports the
    /// honest "did not settle" error instead of spinning.
    fn poll_awaited(
        &mut self,
        ref_id: u64,
        filename: &str,
    ) -> Option<Result<JsValue, JsError>> {
        let _ = (ref_id, filename);
        Some(Err(JsError::new(
            "promise did not settle after draining jobs",
        )))
    }
    /// Drop a pending awaited promise without polling it (M111
    /// §2.9): the engine calls this when the wait bound elapses.
    /// The default is a no-op (the stub never stores one).
    fn cancel_awaited(&mut self, _ref_id: u64) {}
    /// Start an awaited `callFunctionOn` (M111 §2.9): the
    /// `eval_awaited_start` twin for `call_function_on`. The
    /// default delegates to the blocking `call_function_on` and
    /// wraps the result as `Settled` (the stub never produces a
    /// pending promise).
    fn call_function_on_start(
        &mut self,
        function_source: &str,
        this_object: Option<JsObjectId>,
        args: &[CallArgument],
        await_promise: bool,
    ) -> Result<AwaitedStart, JsError> {
        self.call_function_on(function_source, this_object, args, await_promise, None)
            .map(AwaitedStart::Settled)
    }
    /// Call a function (given as source, evaluated as an
    /// expression) with a `this` value and arguments — CDP
    /// `Runtime.callFunctionOn` (M21). The default is the
    /// disabled error; the real runtime overrides it. `this`
    /// is `None` for the global object. With `await_promise`
    /// a promise result is drained until it settles, like
    /// `eval_awaited`. M105: `wait` is the real-time bound
    /// passed through to the await path (BiDi only); the
    /// default ignores it.
    fn call_function_on(
        &mut self,
        function_source: &str,
        this_object: Option<JsObjectId>,
        args: &[CallArgument],
        await_promise: bool,
        wait: Option<Duration>,
    ) -> Result<JsValue, JsError> {
        let _ = (function_source, this_object, args, await_promise, wait);
        Err(JsError::new("JavaScript is disabled"))
    }
    /// Serialize a JS object (by its `__veyra_refs` id) to a JSON
    /// value — BiDi `script.evaluate` / `script.callFunction`
    /// results with `resultOwnership: "none"` (M23). The default
    /// is `None` (not serializable); the real runtime overrides
    /// it with the JSON-shaped walk. `max_depth` is the client's
    /// `maxObjectDepth` (`u32::MAX` = absent).
    fn serialize_object(
        &mut self,
        id: JsObjectId,
        max_depth: u32,
    ) -> Option<SerializedValue> {
        let _ = (id, max_depth);
        None
    }
    fn drain_jobs(&mut self) -> usize;
    fn console_logs(&self) -> &[ConsoleEntry];
    fn clear_console(&mut self);
}

/// One-shot or repeating timer, driven by `BoaRuntime::tick`.
/// Only constructed when the `js` feature is on; the stub build
/// keeps the type for the shared `HostState` shape.
#[cfg_attr(not(feature = "js"), allow(dead_code))]
#[derive(Debug, Clone)]
pub(crate) struct Timer {
    pub kind: TimerKind,
    pub due: Instant,
    /// Delay between firings (repeating timers only).
    pub interval: Duration,
    /// Ref id of the stored callback in `__veyra_refs`.
    pub ref_id: u64,
}

#[cfg_attr(not(feature = "js"), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TimerKind {
    Timeout,
    Interval,
}

/// Inline event-handler content-attribute state (M106), keyed by
/// (node pointer, event type) in `HostState::node_inline_handlers`.
/// `last_attribute` is the `on<type>` attribute value as last
/// synced (its presence/absence AND text); `ref_id` is `Some` iff
/// the compiled inline handler is currently the live `on*` entry
/// in `listeners`. The two fields are independent on purpose: the
/// M101 IDL setter removes the live entry (clearing `ref_id`)
/// WITHOUT touching `last_attribute`, so an unchanged attribute
/// does not reactivate after `el.onclick = null`, while a later
/// attribute change is still detected by comparison.
#[derive(Debug, Clone, Default)]
pub(crate) struct InlineHandlerState {
    pub last_attribute: Option<String>,
    pub ref_id: Option<u64>,
}

/// One JS event listener, stored in `HostState::listeners` keyed by
/// (node pointer, event type) — and, for the window (M24), in
/// `HostState::window_listeners` keyed by event type alone.
/// Registration order is preserved in the `Vec`; the capture flag
/// lives on the entry so the target phase can run listeners in
/// registration order regardless of it.
/// Mutable state of one `AbortSignal` (M83, moved here M238 so
/// `ListenerEntry` can tag `{signal}` listeners in stub builds
/// too). Plain Rust data only — the abort reason JS value lives
/// in `__veyra_refs`, never here.
#[cfg_attr(not(feature = "js"), allow(dead_code))]
#[derive(Debug, Default)]
pub(crate) struct AbortSignalState {
    pub id: u64,
    pub aborted: bool,
    pub listeners: HashMap<String, Vec<ListenerEntry>>,
    pub on_handlers: HashMap<String, u64>,
    /// M238: `AbortSignal.any()` dependents aborted (same
    /// reason) when this signal aborts.
    pub dependents: Vec<Rc<RefCell<AbortSignalState>>>,
}

#[cfg_attr(not(feature = "js"), allow(dead_code))]
#[derive(Debug, Clone)]
pub(crate) struct ListenerEntry {
    /// Ref id of the stored callback in `__veyra_refs`.
    pub ref_id: u64,
    pub capture: bool,
    pub once: bool,
    /// Parsed from `{ passive }` (M24) and stored, but NOT
    /// enforced: a passive listener calling `preventDefault`
    /// still sets `default_prevented` (documented deviation).
    /// Kept because the spec stores it; the `allow` is
    /// deliberate, not a leftover.
    #[allow(dead_code)]
    pub passive: bool,
    /// M238: `{signal}` option — the listener is removed when
    /// this signal aborts (skip at dispatch + purge of the
    /// node/window maps on abort).
    pub abort_signal: Option<Rc<RefCell<AbortSignalState>>>,
}

/// Editable value state of one `<input>` / `<textarea>` (M38),
/// keyed by node pointer in `HostState::input_state` (the M7
/// `listeners` pattern). `value` is the LIVE value — the DOM is
/// never written back (the `value` attribute stays the default).
/// Positions are CHAR indices into `value` (for BMP text that
/// equals JS's UTF-16 units; astral characters differ — a
/// documented limitation, eval §3). `anchor` is the selection
/// anchor (the fixed end while Shift extends the focus end);
/// `selection_start` / `selection_end` are always min/max, as
/// JS exposes them. `value_at_focus` is the value when the
/// element gained focus — `change` fires on blur iff the value
/// moved since then.
/// One file selected on an `<input type=file>` (M195): the
/// bytes are read eagerly by the automation layer
/// (`DOM.setFileInputFiles` / `input.setFiles`) or copied from
/// a JS `File` assigned to `input.files`. Plain Rust data —
/// shared across the tab's realms via `input_state`, like the
/// rest of `InputState`. `pub`: the devtools/BiDi servers
/// construct these from disk paths and hand them through the
/// actor; the type lives here (ungated) so both builds name it.
#[derive(Debug, Clone)]
pub struct SelectedFile {
    pub name: String,
    pub type_: String,
    /// Milliseconds since the epoch (the `File.lastModified`
    /// IDL value).
    pub last_modified: f64,
    /// `Arc`, not `Rc`: the automation servers build these on
    /// their own threads and send them through the actor
    /// channel to the engine thread (M195). The JS side
    /// copies into its `Rc` world at the boundary.
    pub bytes: std::sync::Arc<Vec<u8>>,
    /// M229: the on-disk path automation selected, when it
    /// came from one (`DOM.setFileInputFiles` /
    /// `input.setFiles` / file-chooser accept). Never exposed
    /// to page JS as a string — it backs
    /// `FileSystemFileHandle.createWritable` and directory
    /// handles through closure-captured native helpers.
    /// `None` for JS-constructed `File`s.
    pub path: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct InputState {
    pub value: String,
    pub default_value: String,
    pub selection_start: usize,
    pub selection_end: usize,
    pub anchor: usize,
    /// M236: `selectionDirection` ("none"/"forward"/
    /// "backward", HTML Standard text-control selection).
    pub selection_direction: String,
    pub value_at_focus: String,
    /// Selected files (M195): only meaningful for
    /// `type=file`; every other type reads `files === null`
    /// and this stays empty.
    pub files: Vec<SelectedFile>,
    /// Checkedness (M66): only meaningful for checkbox/radio
    /// (other types read `false` and ignore writes — see
    /// `form::is_checked` / `set_checked`). Default from the
    /// `checked` attribute, captured in `ensure_input_state`.
    pub checked: bool,
    /// M241: `input.indeterminate` — IDL-only state, never
    /// reflected to an attribute (spec); default false.
    pub indeterminate: bool,
}

/// Per-element media state (M147): the mutable IDL numbers
/// of an `<audio>` / `<video>` element, keyed by node
/// pointer in `SharedDocState.media_state` (the
/// `input_state` precedent). Everything else on the media
/// surface is attribute-backed (`src`, `muted`, `loop`,
/// `autoplay`, `controls`, `preload`, `poster`) or pinned
/// (`duration` NaN, `paused` true, `currentTime` 0).
#[derive(Debug, Clone)]
pub(crate) struct MediaState {
    pub volume: f64,
    pub playback_rate: f64,
    pub default_playback_rate: f64,
    /// M257: `muted` IDL state. `None` until first write —
    /// the getter then reads the `muted` content attribute
    /// (which is `defaultMuted`, the initial value).
    pub muted: Option<bool>,
    /// M257: `sinkId` — always "" (no output-device routing;
    /// `setSinkId` rejects honestly, so it never changes).
    pub sink_id: String,
    /// M257: text tracks created via `addTextTrack` (the
    /// only tracks that can exist — no decoder, no <track>
    /// loading; recorded remainder).
    pub text_tracks: Vec<TextTrackState>,
    /// M257: monotonic id source for text tracks.
    pub next_track_id: u64,
}

/// One `addTextTrack`-created text track (M257).
#[derive(Debug, Clone)]
pub(crate) struct TextTrackState {
    pub id: u64,
    pub kind: String,
    pub label: String,
    pub language: String,
    pub mode: String,
    pub cues: Vec<TextCueState>,
}

/// One cue on a text track (M257, VTTCue subset).
#[derive(Debug, Clone)]
pub(crate) struct TextCueState {
    pub id: String,
    pub start_time: f64,
    pub end_time: f64,
    pub text: String,
}

impl Default for MediaState {
    fn default() -> Self {
        Self {
            volume: 1.0,
            playback_rate: 1.0,
            default_playback_rate: 1.0,
            muted: None,
            sink_id: String::new(),
            text_tracks: Vec::new(),
            next_track_id: 1,
        }
    }
}

/// Per-element output state (M159): the value-mode flag and
/// the frozen default value of an `<output>` element, keyed
/// by node pointer in `SharedDocState.output_state` (the
/// `input_state` / `media_state` precedent). The live HTML
/// Standard (§4.10.12) calls the frozen half the element's
/// "default value override": in default mode (`value_mode`
/// false) the default value IS the descendant text content,
/// so nothing is stored (`default_value` is unused); the
/// first `.value` set flips the element into value mode and
/// freezes the default at the text it had.
#[derive(Debug, Clone)]
pub(crate) struct OutputState {
    pub value_mode: bool,
    pub default_value: String,
}

impl Default for OutputState {
    fn default() -> Self {
        Self {
            value_mode: false,
            default_value: String::new(),
        }
    }
}

/// The CDP `Input.dispatchKeyEvent` event type (M38). `Char`
/// inserts text without a key event (the `char` type); the
/// others dispatch `keydown` / `keyup` with the editing
/// consequences of `keyDown` (keypress / beforeinput / input).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyEventKind {
    KeyDown,
    RawKeyDown,
    KeyUp,
    Char,
}

/// Replace the current selection of `state` with `text` and
/// collapse the caret after it (M38 — shared by `insert_text`
/// and the printable-char path of `dispatch_key_event`).
/// Positions are char indices.
fn replace_selection(state: &mut InputState, text: &str) {
    let mut chars: Vec<char> = state.value.chars().collect();
    let start = state.selection_start.min(chars.len());
    let end = state.selection_end.min(chars.len());
    chars.splice(start..end, text.chars());
    state.value = chars.into_iter().collect();
    let caret = start + text.chars().count();
    state.selection_start = caret;
    state.selection_end = caret;
    state.anchor = caret;
}

/// Delete the selection, or one char before (`backward`) /
/// after (forward) the caret when the selection is collapsed.
/// Returns `false` when nothing was deleted (caret at the
/// edge) — the caller then dispatches no `input` event.
fn delete_selection_or_char(state: &mut InputState, backward: bool) -> bool {
    let mut chars: Vec<char> = state.value.chars().collect();
    let start = state.selection_start.min(chars.len());
    let end = state.selection_end.min(chars.len());
    if start != end {
        chars.drain(start..end);
        state.value = chars.into_iter().collect();
        state.selection_start = start;
        state.selection_end = start;
        state.anchor = start;
        return true;
    }
    if backward {
        if start == 0 {
            return false;
        }
        chars.remove(start - 1);
        state.value = chars.into_iter().collect();
        state.selection_start = start - 1;
        state.selection_end = start - 1;
        state.anchor = start - 1;
        true
    } else {
        if start >= chars.len() {
            return false;
        }
        chars.remove(start);
        state.value = chars.into_iter().collect();
        state.selection_start = start;
        state.selection_end = start;
        state.anchor = start;
        true
    }
}

/// The active (focus) end of the selection: the end that is not
/// the anchor; when collapsed, both ends coincide.
fn caret_focus(state: &InputState) -> usize {
    if state.anchor == state.selection_start {
        state.selection_end
    } else {
        state.selection_start
    }
}

/// Collapse the selection to `caret`.
fn collapse_to(state: &mut InputState, caret: usize) {
    let caret = caret.min(state.value.chars().count());
    state.selection_start = caret;
    state.selection_end = caret;
    state.anchor = caret;
}

/// Extend the selection from the anchor to `focus`.
fn extend_to(state: &mut InputState, focus: usize) {
    let focus = focus.min(state.value.chars().count());
    state.selection_start = state.anchor.min(focus);
    state.selection_end = state.anchor.max(focus);
    state.selection_direction = if focus < state.anchor {
        "backward".to_string()
    } else {
        "forward".to_string()
    };
}

/// Char index of the start of `caret`'s line.
fn line_start(chars: &[char], caret: usize) -> usize {
    let mut i = caret.min(chars.len());
    while i > 0 && chars[i - 1] != '\n' {
        i -= 1;
    }
    i
}

/// Char index just past the end of `caret`'s line (the `\n`
/// itself, or the value end).
fn line_end(chars: &[char], caret: usize) -> usize {
    let mut i = caret.min(chars.len());
    while i < chars.len() && chars[i] != '\n' {
        i += 1;
    }
    i
}

/// Move the caret for an arrow / Home / End key (M38). Without
/// Shift the selection collapses (a non-collapsed selection
/// collapses to its start on Left, its end on Right); with
/// Shift the anchor stays and the focus end moves. Up/Down move
/// by visual line in a textarea (column preserved, clamped to
/// the target line's length) and are a no-op in a single-line
/// input. No events are dispatched by any of these.
fn move_caret(state: &mut InputState, key: &str, shift: bool, is_textarea: bool) {
    let chars: Vec<char> = state.value.chars().collect();
    let len = chars.len();
    let focus = caret_focus(state);
    match key {
        "ArrowLeft" => {
            if shift {
                extend_to(state, focus.saturating_sub(1));
            } else if state.selection_start != state.selection_end {
                collapse_to(state, state.selection_start);
            } else {
                collapse_to(state, focus.saturating_sub(1));
            }
        }
        "ArrowRight" => {
            if shift {
                extend_to(state, focus.saturating_add(1).min(len));
            } else if state.selection_start != state.selection_end {
                collapse_to(state, state.selection_end);
            } else {
                collapse_to(state, focus.saturating_add(1).min(len));
            }
        }
        "Home" => {
            let target = if is_textarea {
                line_start(&chars, focus)
            } else {
                0
            };
            if shift {
                extend_to(state, target);
            } else {
                collapse_to(state, target);
            }
        }
        "End" => {
            let target = if is_textarea {
                line_end(&chars, focus)
            } else {
                len
            };
            if shift {
                extend_to(state, target);
            } else {
                collapse_to(state, target);
            }
        }
        "ArrowUp" => {
            if !is_textarea {
                return;
            }
            let ls = line_start(&chars, focus);
            if ls == 0 {
                return;
            }
            let col = focus - ls;
            let prev_end = ls - 1;
            let prev_start = line_start(&chars, prev_end);
            let prev_len = prev_end - prev_start;
            let target = prev_start + col.min(prev_len);
            if shift {
                extend_to(state, target);
            } else {
                collapse_to(state, target);
            }
        }
        "ArrowDown" => {
            if !is_textarea {
                return;
            }
            let le = line_end(&chars, focus);
            if le >= len {
                return;
            }
            let col = focus - line_start(&chars, focus);
            let next_start = le + 1;
            let next_end = line_end(&chars, next_start);
            let next_len = next_end - next_start;
            let target = next_start + col.min(next_len);
            if shift {
                extend_to(state, target);
            } else {
                collapse_to(state, target);
            }
        }
        _ => {}
    }
}

/// Shared host state. Native closures capture ONLY this
/// (`Rc<RefCell<HostState>>`) — it contains no GC-managed value
/// except `JsObject` clones of objects reachable from the JS global
/// (`refs`), which the GC traces from its own roots. Never store a
/// callback, listener or wrapper `JsValue` directly in here: those
/// live as properties of the `__veyra_refs` object, keyed by numeric
/// ref id (see `lib.rs`).
///
/// One deferred history mutation (M57), recorded by a JS
/// `history` method and applied by `Engine::after_js_for` in
/// call order. The state was already structured-cloned at call
/// time (`clone_js_value`), so the drain never throws a
/// `DataCloneError`; a URL (if any) was already resolved +
/// same-origin-checked at call time. NEVER run a traversal
/// inline from a JS native fn — the engine is mid-evaluation
/// when JS runs.
#[derive(Debug, Clone)]
pub enum HistoryAction {
    /// `history.back()` / `forward()` / `go(delta)`: traverse
    /// `delta` entries from the current one (`go(0)` = reload).
    Traverse { delta: i32 },
    /// `history.pushState(state, _, url)`: new entry with `url`
    /// (or the current URL when `None`).
    PushState { state: IdbValue, url: Option<String> },
    /// `history.replaceState(state, _, url)`: current entry keeps
    /// its position, new state + URL.
    ReplaceState { state: IdbValue, url: Option<String> },
}

/// Fold one `pushState` / `replaceState` against the current
/// (length, index) cells, synchronously (M160, HTML §7.4.4:
/// SPA navigations are synchronous — a read in the same
/// script must see the new values). Pure, so it unit-tests
/// without Boa.
///
/// - push: the new entry lands at `index + 1` and the forward
///   entries are truncated, so the new length is `index + 2`
///   (NOT `length + 1` — a push from the middle of the
///   history after `back()` proves it).
/// - replace: position and length are unchanged.
pub fn fold_history_action(len: usize, index: usize, push: bool) -> (usize, usize) {
    if push {
        // M203 A200-H8: mirror the engine's entry cap so a
        // pushState loop reads the capped length in the same
        // script, not a length the drain then shrinks.
        let new_len = (index + 2).min(veyra_core::MAX_HISTORY_ENTRIES);
        (new_len, new_len - 1)
    } else {
        (len, index)
    }
}

/// `document.write` state machine (M161, HTML §8.4 — Tier 1,
/// write sesudah load). Pure, so it unit-tests without Boa;
/// the bindings drive it and the engine drains the queued
/// rewrite in `after_js_for_in_realm`.
///
/// - `open()`: a fresh script-created parser — the buffer is
///   cleared and the parser flag set. The DOM itself is NOT
///   cleared here: the clearing happens at the drain, when
///   `load_html_no_push` replaces the document wholesale. A
///   synchronous clear would contradict the pinned drain
///   semantics (eval §4): in the same script after `close()`,
///   the OLD DOM must still be visible.
/// - `write(text)`: implicit open (§8.4.3 step 9) when no
///   parser is active, then append.
/// - `writeln(text)`: `write(text)` + U+000A (§8.4.4).
/// - `close(url)`: without an active parser this is a no-op
///   (§8.4.2); otherwise it queues ONE rewrite (url, buffer)
///   and clears the parser flag. A second `close()` in the
///   same evaluate overwrites the queued rewrite — the same
///   end state as Chrome (the second `open()` cleared the
///   first document).
/// - `take_rewrite()`: the drain's once-per-evaluate guard —
///   taking consumes the queued rewrite, so a second drain
///   in the same evaluate finds nothing.
#[derive(Debug, Clone, Default)]
pub struct DocumentWriteState {
    buffer: String,
    parser_active: bool,
    rewrite: Option<(String, String)>,
}

impl DocumentWriteState {
    pub fn open(&mut self) {
        self.buffer.clear();
        self.parser_active = true;
    }

    pub fn write(&mut self, text: &str) {
        if !self.parser_active {
            self.open();
        }
        self.buffer.push_str(text);
    }

    pub fn writeln(&mut self, text: &str) {
        self.write(text);
        self.buffer.push('\n');
    }

    /// Returns `true` when a rewrite was queued.
    pub fn close(&mut self, url: &str) -> bool {
        if !self.parser_active {
            return false;
        }
        self.rewrite = Some((url.to_string(), std::mem::take(&mut self.buffer)));
        self.parser_active = false;
        true
    }

    pub fn take_rewrite(&mut self) -> Option<(String, String)> {
        self.rewrite.take()
    }

    /// For tests: is a script-created parser active?
    #[cfg(test)]
    pub fn parser_active(&self) -> bool {
        self.parser_active
    }

    /// For tests: the buffered text (not yet closed).
    #[cfg(test)]
    pub fn buffer(&self) -> &str {
        &self.buffer
    }
}

/// One deferred form submission (M66): queued by the runtime
/// (`form::submit_form` / `request_submit` / the click default
/// action / Enter), drained by `Engine::after_js_for` (the M57
/// pattern) — never navigate inline from a binding: the engine
/// is mid-evaluation when JS runs.
#[derive(Debug, Clone)]
pub struct SubmitAction {
    pub url: String,
    /// `"GET"` | `"POST"` (uppercased at build time).
    pub method: String,
    /// The urlencoded body for POST; `None` for GET.
    pub body: Option<Vec<u8>>,
    /// The POST body's `Content-Type` (M195): `None` = the
    /// urlencoded default; `Some` carries the multipart type
    /// with its boundary for `enctype=multipart/form-data`.
    pub content_type: Option<String>,
    /// M202: form `target` attribute (submitter `formtarget`
    /// wins); `None` = `_self`.
    pub target: Option<String>,
    /// M202: form `referrerpolicy` attribute.
    pub referrer_policy: Option<String>,
    /// M217: form `rel=noopener/noreferrer` severs the
    /// popup opener.
    pub noopener: bool,
}

/// One deferred anchor navigation (M67): queued by the
/// runtime (`form::click_default_action` on an `<a href>`),
/// drained by `Engine::after_js_for` (the M57/M66 pattern) —
/// never navigate inline from a binding: the engine is
/// mid-evaluation when JS runs. A plain GET; the engine
/// drains it with `navigate_with_body(url, "GET", None)`.
/// M174: `replace` marks a `location.replace()` navigation —
/// the drain replaces the current history entry instead of
/// pushing (fragment-only replaces in place via the replace
/// variant of `apply_fragment_only`).
#[derive(Debug, Clone)]
pub struct NavigateAction {
    pub url: String,
    pub replace: bool,
    /// M202: anchor `target` (`_top`/`_parent` queue; other
    /// non-`_self` targets stay a no-op — no popup path).
    pub target: Option<String>,
    /// M202: anchor `referrerpolicy` attribute.
    pub referrer_policy: Option<String>,
    /// M217: cross-tab window registry id minted by
    /// `window.open` for a popup target, so the drain binds
    /// the SAME entry the returned WindowProxy points at.
    /// `None` for anchor/form popups (entry minted at drain).
    pub window_id: Option<u64>,
    /// M217: `noopener` (features / `rel=noopener` /
    /// `noreferrer`): the popup gets no opener — no
    /// `window.opener`, no CDP `openerId`, and
    /// `window.open` returns `null` (spec).
    pub noopener: bool,
}

/// One deferred page reload (M174): `location.reload()`
/// appends here; `Engine::after_js_for` drains it by calling
/// `reload_with_loader` — never reload inline from a binding:
/// the engine is mid-evaluation when JS runs, and a reload
/// rebuilds the runtime.
#[derive(Debug, Clone, Copy)]
pub struct ReloadAction;

/// M203 (A200-H7): pending deferred navigations / form
/// submissions kept per drain. A script queueing 10k
/// `location.href` sets or submits in one task used to make
/// the engine execute 10k navigations; the queue now keeps
/// at most this many (consecutive duplicates coalesce, and
/// once full the LAST slot is replaced so the final
/// destination is the last one assigned — the
/// `location.href = a; location.href = b` end state).
pub(crate) const MAX_PENDING_NAVIGATIONS: usize = 16;
/// M203 (A200-H7/H8): pending deferred history actions per
/// drain. `pushState` beyond this in one task throws
/// `SecurityError` (Chrome throttles pushState the same way,
/// at a far lower rate); traversals coalesce by summing.
pub(crate) const MAX_PENDING_HISTORY_ACTIONS: usize = 1000;
/// M203 (A200-H8): console entries retained per realm
/// (oldest dropped). A `console.log` loop used to grow the
/// staging + owned vecs without bound.
pub const MAX_CONSOLE_ENTRIES: usize = 10_000;
/// M203 (A200-H8): blob URLs registered per document and
/// their total bytes. Beyond either, `createObjectURL`
/// throws `QuotaExceededError` honestly.
pub(crate) const MAX_BLOB_URLS: usize = 10_000;
pub(crate) const MAX_BLOB_URL_BYTES: usize = 256 * 1024 * 1024;
/// M203 (A200-H6): clipboard text cap (bytes). A larger
/// `writeText` rejects `QuotaExceededError`.
pub(crate) const MAX_CLIPBOARD_BYTES: usize = 16 * 1024 * 1024;

/// M203 (A200-H6): the per-browser-context clipboard store.
/// Before M203 this was a bare `String`: any origin could
/// read what another origin wrote, with no secure-context
/// or permission check. Now the writer's serialized origin
/// is recorded, and a cross-origin read needs an explicit
/// grant (automation `Browser.grantPermissions` →
/// `Engine::grant_permissions`). Grants are
/// `(permission, origin)` pairs — permission is the web
/// name (`clipboard-read` / `clipboard-write`), origin the
/// serialized origin or `"*"` for all origins.
/// M245: a Boa value as a BiDi RemoteValue JSON shape for
/// `script.message` channel data. Primitives exact; arrays
/// and plain objects recursively (depth-capped); anything
/// else degrades to its string form — channel data is
/// automation payload, never page-observable.
#[cfg(feature = "js")]
fn remote_value_json(value: &BoaValue, ctx: &mut Context, depth: usize) -> serde_json::Value {
    if value.is_undefined() {
        return serde_json::json!({"type": "undefined"});
    }
    if value.is_null() {
        return serde_json::json!({"type": "null"});
    }
    if let Some(b) = value.as_boolean() {
        return serde_json::json!({"type": "boolean", "value": b});
    }
    if let Some(n) = value.as_number() {
        return if n.is_finite() {
            serde_json::json!({"type": "number", "value": n})
        } else {
            serde_json::json!({"type": "number", "value": n.to_string()})
        };
    }
    if let Some(s) = value.as_string() {
        return serde_json::json!({"type": "string", "value": s.to_std_string_lossy()});
    }
    if let Some(big) = value.as_bigint() {
        return serde_json::json!({"type": "bigint", "value": big.to_string()});
    }
    if depth < 8 {
        if let Some(obj) = value.as_object() {
            if obj.is_array() {
                let len = obj
                    .get(boa_engine::js_string!("length"), ctx)
                    .ok()
                    .and_then(|v| v.as_number())
                    .unwrap_or(0.0) as usize;
                let items: Vec<serde_json::Value> = (0..len.min(1024))
                    .map(|i| {
                        obj.get(i as u32, ctx)
                            .map(|v| remote_value_json(&v, ctx, depth + 1))
                            .unwrap_or_else(|_| serde_json::json!({"type": "undefined"}))
                    })
                    .collect();
                return serde_json::json!({"type": "array", "value": items});
            }
            if let Ok(keys) = obj.own_property_keys(ctx) {
                let mut pairs = Vec::new();
                for key in keys {
                    if let boa_engine::property::PropertyKey::String(name) = key {
                        let name = name.to_std_string_lossy();
                        if let Ok(v) = obj.get(boa_engine::JsString::from(name.as_str()), ctx) {
                            pairs.push(serde_json::json!([
                                name,
                                remote_value_json(&v, ctx, depth + 1)
                            ]));
                        }
                    }
                }
                return serde_json::json!({"type": "object", "value": pairs});
            }
        }
    }
    serde_json::json!({
        "type": "string",
        "value": value.to_string(ctx).map(|s| s.to_std_string_lossy()).unwrap_or_default()
    })
}

#[derive(Debug, Default)]
pub struct ClipboardStore {
    pub text: String,
    /// Serialized origin of the last writer (`None` = opaque
    /// / unknown writer, or nothing written yet).
    pub writer_origin: Option<String>,
    granted: std::collections::HashSet<(String, String)>,
    /// M245: explicit permission states set via BiDi
    /// `permissions.setPermission`: (name, origin) -> state
    /// ("granted"/"denied"/"prompt"); origin "*" = all.
    states: std::collections::HashMap<(String, String), String>,
}

impl ClipboardStore {
    pub fn new() -> Self {
        ClipboardStore::default()
    }

    /// Record an automation permission grant. `origin: None`
    /// grants every origin (`"*"`). CDP names are normalized
    /// by the caller (`Engine::grant_permissions`).
    pub fn grant(&mut self, permission: &str, origin: Option<&str>) {
        self.granted.insert((
            permission.to_string(),
            origin.unwrap_or("*").to_string(),
        ));
    }

    /// Drop every grant (CDP `Browser.resetPermissions`).
    pub fn reset_permissions(&mut self) {
        self.granted.clear();
        self.states.clear();
    }

    /// M245: set one permission state (BiDi
    /// `permissions.setPermission`). "granted" also records
    /// the grant so clipboard enforcement agrees; other
    /// states drop any grant for the pair.
    pub fn set_permission_state(&mut self, permission: &str, origin: Option<&str>, state: &str) {
        let origin = origin.unwrap_or("*").to_string();
        self.states
            .insert((permission.to_string(), origin.clone()), state.to_string());
        if state == "granted" {
            self.granted.insert((permission.to_string(), origin));
        } else {
            self.granted.remove(&(permission.to_string(), origin));
        }
    }

    /// M245: the explicit state for (permission, origin), if
    /// set — exact origin wins over the "*" entry.
    pub fn permission_state(&self, permission: &str, origin: Option<&str>) -> Option<&str> {
        if let Some(o) = origin {
            if let Some(state) = self.states.get(&(permission.to_string(), o.to_string())) {
                return Some(state);
            }
        }
        self.states
            .get(&(permission.to_string(), "*".to_string()))
            .map(|s| s.as_str())
    }

    pub fn has_grant(&self, permission: &str, origin: Option<&str>) -> bool {
        self.granted
            .contains(&(permission.to_string(), "*".to_string()))
            || origin.is_some_and(|o| {
                self.granted
                    .contains(&(permission.to_string(), o.to_string()))
            })
    }

    /// May `reader_origin` read the current text? Same origin
    /// as the writer (or nothing written / unknown writer
    /// with empty text) always may; a cross-origin read of
    /// another origin's text needs a `clipboard-read` grant
    /// for the reader's origin.
    pub fn can_read(&self, reader_origin: Option<&str>) -> bool {
        if self.text.is_empty() {
            return true;
        }
        match (&self.writer_origin, reader_origin) {
            (Some(writer), Some(reader)) if writer == reader => true,
            // Both opaque (file:/about: writer, file:/about:
            // reader): no serialized origin exists to compare;
            // a serialized-origin writer is still protected
            // from an opaque reader by the arm above missing.
            (None, None) => true,
            _ => self.has_grant("clipboard-read", reader_origin),
        }
    }

    /// Clear text + writer (dispose / `clear_data`, M4).
    /// Grants survive `clear_data` (they are automation
    /// configuration, reset via `reset_permissions`); a
    /// disposed context's whole store is dropped by the
    /// engine, grants included.
    pub fn clear(&mut self) {
        self.text.clear();
        self.writer_origin = None;
    }
}

/// One deferred worker lifecycle action (M120): queued by the
/// runtime (`new Worker()` / `worker.terminate()` / the worker
/// scope's `close()`), drained by `Engine::after_js_for` (the
/// M57/M66/M67 pattern) — never create or destroy a runtime
/// inline from a binding: the engine is mid-evaluation when JS
/// runs, and a worker needs the engine's HTTP client, its
/// worker registry and its lifecycle events. `Create` carries
/// the ABSOLUTE script URL (the constructor already resolved
/// it against the document URL) and the page-side host
/// object's ref id (`__worker_<host_ref>` in `__veyra_refs`),
/// so the engine can bind the created worker back to its
/// `Worker` object. `Terminate` carries the engine-assigned
/// worker id.
#[derive(Debug, Clone)]
pub enum WorkerAction {
    Create { url: String, host_ref: u64 },
    Terminate { worker_id: u64 },
    /// Page-side `terminate()` (M120): realm-blind — the
    /// `Worker` object may live in ANY realm of the tab (its
    /// binding knows its own `host_ref` but not the worker
    /// id, which only the engine knows). The engine resolves
    /// `host_ref` to a live worker and terminates it, or —
    /// when the `Create` is still pending — drops the pending
    /// `Create` so the worker never starts.
    TerminateHost { host_ref: u64 },
}

/// `document.readyState` (M80): the loading state of the
/// document this runtime belongs to. One value per tab —
/// each tab has its own `BoaRuntime` / `HostState` (M41), so
//  a navigation in tab B never changes tab A's state.
/// `Loading` is the default: a fresh runtime starts there
/// (navigation start / parse), the engine moves it to
/// `Interactive` at DOMContentLoaded and to `Complete` when
/// the load finishes. A failed navigation leaves the old
/// runtime — and its old state — in place; the engine never
/// fakes `Complete` on a failed load.
/// M250: geolocation override delivered to
/// `navigator.geolocation` (engine store resolution).
#[derive(Debug, Clone, PartialEq)]
pub enum GeolocationOverride {
    Coordinates {
        latitude: f64,
        longitude: f64,
        accuracy: f64,
        altitude: Option<f64>,
        altitude_accuracy: Option<f64>,
        heading: Option<f64>,
        speed: Option<f64>,
    },
    PositionUnavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReadyState {
    #[default]
    Loading,
    Interactive,
    Complete,
}

impl ReadyState {
    pub fn as_str(self) -> &'static str {
        match self {
            ReadyState::Loading => "loading",
            ReadyState::Interactive => "interactive",
            ReadyState::Complete => "complete",
        }
    }
}

/// Document state shared by every realm of one tab (M111).
/// One `SharedDocState` per document: the main runtime and every
/// sandbox runtime of the tab hold the SAME `Rc<RefCell<...>>`,
/// so the document root, the DOM truth, history, hooks and the
/// viewport are one truth seen from all realms. Per-realm JS
/// state (listeners, timers, refs, wrapper cache) stays in
/// `HostState`.
///
/// `next_ref_id` lives here, not in `HostState`: object-handle
/// ids must be unique per TAB, not per realm — with per-realm
/// counters starting at 1, a main-realm handle could collide
/// with a DIFFERENT object in a sandbox realm and resolve to
/// the wrong object instead of the honest "Could not find
/// object" error (§2.3). A shared counter makes a cross-realm
/// handle always miss, never alias.
#[cfg_attr(not(feature = "js"), allow(dead_code))]

/// One live child frame as the bindings see it (M179): the
/// frame's own runtime + document. The engine creates/removes
/// entries as iframes load/navigate/are removed.
pub struct FrameEntry {
    pub runtime: Rc<RefCell<BoaRuntime>>,
    pub doc_root: NodeRef,
    pub url: String,
    pub name: String,
    /// Parent frame id (`None` = parent is the top window, id 0).
    pub parent: Option<u64>,
    pub iframe_node: NodeRef,
    /// M201 H2: effective sandbox flags (`None` = not sandboxed).
    pub sandbox: Option<veyra_core::SandboxFlags>,
    /// M201 H3: this frame document's security policy.
    pub policy: veyra_core::DocumentPolicy,
    /// M204 H13: `document.referrer` for this frame document,
    /// kept so an isolated world built later over the same
    /// document gets the same value as the frame realm.
    /// M204 A200-M18: document generation of this frame —
    /// 0 for the first document, +1 per reload/navigation
    /// (the frame id is stable, the realm id is not).
    pub generation: u64,
    pub document_referrer: String,
    /// M204 H13: outermost ancestor URL (site-for-cookies),
    /// kept for the same isolated-world hook install.
    pub top_level_url: String,
}

/// The per-tab frame registry (M179), shared into every runtime
/// of the tab through `SharedDocState::frames` so a binding in
/// any realm can resolve a frame id to its runtime/document.
/// Frame id 0 is the top-level window (`top_runtime` /
/// `top_doc_root` / `top_url`, refreshed by the engine on every
/// top navigation); child ids are engine-minted in a partitioned
/// space. Ungated (stub-safe): the engine seam uses it in both
/// builds, only the bindings are Boa.
/// One queued `window.postMessage` delivery (M191): the
/// binding clones the payload into an `IdbValue` (the shared
/// structured-clone subset), validates `targetOrigin`, and
/// queues here; the TARGET realm's `tick` drains its own
/// messages after microtasks and dispatches the `message`
/// event — never synchronously inside `postMessage`.
pub struct WindowMessage {
    pub target_frame: u64,
    pub source_frame: u64,
    /// Serialized origin of the sender document.
    pub origin: String,
    pub data: IdbValue,
    /// M193: transferred `MessagePort` ids, materialized in
    /// the target realm as `event.ports`.
    pub ports: Vec<u64>,
}

/// One queued `MessagePort.postMessage` delivery (M193).
pub struct PortMessage {
    pub data: IdbValue,
    /// Transferred port ids riding with the message.
    pub ports: Vec<u64>,
}

/// One `MessagePort`'s realm-independent state (M193): the
/// port lives in the tab registry, the JS wrapper (with
/// listeners) is per-realm. `owner_host` is the `host_id`
/// of the realm currently holding the port; transfer moves
/// ownership at materialization in the target realm.
pub struct PortState {
    pub entangled: Option<u64>,
    pub queue: VecDeque<PortMessage>,
    /// Queue enabled (`start()` / `onmessage` set).
    pub started: bool,
    pub closed: bool,
    /// Transferred away: sender reference neutered, in
    /// transit until materialized in the target realm.
    pub detached: bool,
    pub owner_host: u64,
    /// M193: wrapper generation — bumped on every
    /// materialization so a transferred-away reference stays
    /// neutered even when the port lands back in the same
    /// realm (spec: the old object never revives).
    pub generation: u64,
}

#[derive(Default)]
pub struct FrameRegistry {
    pub frames: HashMap<u64, FrameEntry>,
    /// Iframe element node pointer -> frame id.
    pub by_node: HashMap<usize, u64>,
    pub top_runtime: Option<Rc<RefCell<BoaRuntime>>>,
    pub top_doc_root: Option<NodeRef>,
    pub top_url: String,
    /// M201 H3: top document policy (frame-src gate source).
    pub top_policy: veyra_core::DocumentPolicy,
    /// M191: pending `window.postMessage` deliveries, FIFO.
    pub pending_messages: VecDeque<WindowMessage>,
    /// M193: live `MessagePort` states by id.
    pub ports: HashMap<u64, PortState>,
    /// M193: next port id (starts at 1 via `Default` + first
    /// mint pre-incrementing in the channel constructor —
    /// see `next_port_id` use there; 0 is never a live port
    /// because the constructor mints from the counter and
    /// immediately advances it).
    pub next_port_id: u64,
    /// M184: tab-wide input value state shared by all realms.
    pub input_state: Rc<RefCell<HashMap<usize, InputState>>>,
}

impl FrameRegistry {
    /// M184: drop shared input states (new top document).
    pub fn clear_input_state(&self) {
        self.input_state.borrow_mut().clear();
    }

    /// The runtime + document root + url behind a frame id
    /// (0 = top window).
    pub fn resolve(
        &self,
        frame_id: u64,
    ) -> Option<(Rc<RefCell<BoaRuntime>>, NodeRef, String)> {
        if frame_id == 0 {
            match (&self.top_runtime, &self.top_doc_root) {
                (Some(rt), Some(root)) => {
                    Some((rt.clone(), root.clone(), self.top_url.clone()))
                }
                _ => None,
            }
        } else {
            self.frames
                .get(&frame_id)
                .map(|f| (f.runtime.clone(), f.doc_root.clone(), f.url.clone()))
        }
    }

    pub fn name_of(&self, frame_id: u64) -> String {
        if frame_id == 0 {
            String::new()
        } else {
            self.frames
                .get(&frame_id)
                .map(|f| f.name.clone())
                .unwrap_or_default()
        }
    }

    /// Parent frame id (0 for top-level frames and the top
    /// window itself).
    pub fn parent_of(&self, frame_id: u64) -> u64 {
        if frame_id == 0 {
            0
        } else {
            self.frames
                .get(&frame_id)
                .and_then(|f| f.parent)
                .unwrap_or(0)
        }
    }

    /// Direct child frame ids of `frame_id` (0 = top), in
    /// creation order (ids are monotonic).
    pub fn children_of(&self, frame_id: u64) -> Vec<u64> {
        let mut ids: Vec<u64> = self
            .frames
            .iter()
            .filter(|(_, f)| f.parent.unwrap_or(0) == frame_id)
            .map(|(id, _)| *id)
            .collect();
        ids.sort_unstable();
        ids
    }
}

pub struct SharedDocState {
    pub(crate) document_root: NodeRef,
    pub(crate) document_url: Option<String>,
    /// `document.readyState` (M80): starts `Loading` for a
    /// fresh runtime; the engine moves it to `Interactive`
    /// at DOMContentLoaded and `Complete` at load finish.
    pub(crate) ready_state: ReadyState,
    /// M192: `document.visibilityState` — true when this
    /// tab is not the browser foreground tab. Engine-synced.
    pub(crate) visibility_hidden: bool,
    /// Host hook for `HTMLImageElement.complete` /
    /// `naturalWidth` / `naturalHeight` (M54), installed by
    /// `Engine` (`BoaRuntime::set_image_hook`). `None` means
    /// the runtime is bare and every `src`d image reads as
    /// never-attempted (complete `false`, natural size 0).
    pub(crate) image_hook: Option<ImageHook>,
    /// M240: decoded-pixel hook for canvas drawImage(img).
    pub(crate) image_pixels_hook: Option<ImagePixelsHook>,
    /// Host hook for `Element.getBoundingClientRect()` (M35),
    /// installed by `Engine` (`BoaRuntime::set_layout_hook`).
    /// `None` means the runtime is bare (no engine) and the
    /// method throws a `TypeError`.
    pub(crate) layout_hook: Option<LayoutHook>,
    /// Host hook for `window.getComputedStyle()` /
    /// `Element.checkVisibility()` (M37), installed by `Engine`
    /// (`BoaRuntime::set_style_hook`). `None` means the runtime
    /// is bare and both methods throw a `TypeError`.
    pub(crate) style_hook: Option<StyleHook>,
    /// Host hook for `document.elementFromPoint()` /
    /// `document.elementsFromPoint()` (M37), installed by
    /// `Engine` (`BoaRuntime::set_hit_test_hook`). `None` means
    /// the runtime is bare and both methods throw a `TypeError`.
    pub(crate) hit_test_hook: Option<HitTestHook>,
    /// Host hook for scrolling (M88), installed by `Engine`
    /// (`BoaRuntime::set_scroll_hook`). `None` means the
    /// runtime is bare and every scroll member throws a
    /// `TypeError`.
    pub(crate) scroll_hook: Option<ScrollHook>,
    /// Per-tab scroll state (M88): node scroll offsets, the
    /// ancestor-adjust map, and the document offset. Plain
    /// `f32` data — no JS values — shared (`Rc`) between the
    /// `ScrollHook` closure, the layout/hit-test hook
    /// closures, and the Engine (which populates it at layout
    /// refresh and drains it after JS). The `Rc`s are cloned
    /// out at setup, so a hook never borrows `HostState`
    /// itself while a binding holds a borrow.
    pub(crate) scroll_maps: crate::scroll::ScrollMaps,
    /// Focused element (M38): `None` means the document body is
    /// the active element (`document.activeElement` falls back
    /// to `<body>`). Set only by `focus_element` / cleared by
    /// `blur_focused` (bindings.rs).
    pub(crate) active_element: Option<NodeRef>,
    /// Input value state (M38): node pointer → `InputState`,
    /// lazily created on first access (bindings.rs
    /// `ensure_input_state`).
    /// M184: shared across the tab's realms (top/frames/
    /// sandbox) via FrameRegistry — same-origin cross-realm
    /// reads of a child input's value must see edits.
    pub(crate) input_state: Rc<RefCell<HashMap<usize, InputState>>>,
    /// Per-element media state (M147): node pointer →
    /// `MediaState`, lazily created on first access
    /// (media_bindings `ensure_media_state`).
    pub(crate) media_state: HashMap<usize, MediaState>,
    /// Per-element output state (M159): node pointer →
    /// `OutputState`, lazily created on first access
    /// (bindings.rs `ensure_output_state`).
    pub(crate) output_state: HashMap<usize, OutputState>,
    /// M237: custom validity messages (`setCustomValidity`),
    /// node pointer → message (absent = ""). Shared across
    /// the tab's realms like `input_state`.
    pub(crate) custom_validity: HashMap<usize, String>,
    /// M268: pointer capture map, pointerId -> capture target
    /// (`setPointerCapture`). Engine pointer events retarget
    /// to the capture node; implicit release on pointerup.
    pub(crate) pointer_captures: HashMap<i64, NodeRef>,
    /// Clipboard store (M147): the per-browser-context
    /// in-memory text, installed by the engine
    /// (`BoaRuntime::set_clipboard_store`) into every fresh
    /// runtime of the context. `None` in a bare runtime —
    /// `readText()` then resolves `""` (a fresh context).
    /// The `Rc` is shared, so the text survives runtime
    /// rebuilds (navigation) via the engine's map.
    pub(crate) clipboard: Option<Rc<RefCell<ClipboardStore>>>,
    /// Set by any binding that mutates the DOM; `Engine` polls it
    /// after every JS entry point and calls the single invalidation
    /// point `Engine::note_dom_mutation()`.
    pub(crate) mutated: bool,
    /// M232: monotonic DOM-mutation generation, bumped by
    /// `mark_mutated`. The engine's layout/style hooks compare
    /// it against the generation they last flushed to decide
    /// whether a synchronous style+layout recompute is due
    /// (forced reflow). `Rc<Cell>` so hook closures can read
    /// it without borrowing `SharedDocState`.
    pub(crate) mutation_generation: Rc<Cell<u64>>,
    /// M260: style-only generation, bumped by `mark_mutated`
    /// (with the layout generation) and by
    /// `bump_style_generation` alone (value/selection/validity
    /// writes restyle synchronously but must not force a
    /// layout flush). The style hook keys its cache on this.
    pub(crate) style_generation: Rc<Cell<u64>>,
    /// M265: DOM/style-source change generation for the CSS
    /// animation/transition synchronizer. Bumped by
    /// `mark_mutated` only — overlay frame updates
    /// (`mark_overlay_changed`) must not retrigger a sync.
    pub(crate) dom_change_generation: Rc<Cell<u64>>,
    /// Host hook for `fetch()`, installed by `Engine`
    /// (`BoaRuntime::set_fetch_hook`). `None` means `fetch()` is
    /// unavailable and rejects with a `TypeError`.
    pub(crate) fetch_hook: Option<FetchHook>,
    /// M245: user-prompt hook (`BoaRuntime::set_prompt_hook`).
    pub(crate) prompt_hook: Option<PromptHook>,
    /// M220 A200-M7: WebSocket handshake cookie hook.
    pub(crate) ws_cookie_hook: Option<WsCookieHook>,
    /// M233: `document.cookie` host hook.
    pub(crate) document_cookie_hook: Option<DocumentCookieHook>,
    /// M208 (A200-H11): async fetch/XHR hook
    /// (`BoaRuntime::set_async_fetch_hook`). `None` (or a
    /// `None` return per request) keeps the synchronous
    /// `fetch_hook` path.
    pub(crate) async_fetch_hook: Option<AsyncFetchHook>,
    /// M202 H9: keepalive body bytes currently in flight for
    /// this document (Fetch quota: 64 KiB total). Fetch is
    /// synchronous, so a keepalive request is fully sent
    /// before `fetch()` returns — including from a
    /// pagehide/unload handler, before navigation commits —
    /// which is the unload delivery guarantee; this counter
    /// enforces the cumulative quota while it is in flight.
    pub(crate) keepalive_inflight_bytes: usize,
    /// Host hook for module imports, installed by `Engine`
    /// (`BoaRuntime::set_module_fetch_hook`). `None` means every
    /// import fails with a recorded error; entry modules still
    /// parse (inline modules need no fetch).
    pub(crate) module_fetch_hook: Option<crate::loader::ModuleFetchHook>,
    /// The document's import map (M136), installed by `Engine`
    /// (`BoaRuntime::set_import_map`) from the first valid
    /// `<script type="importmap">` before any module element.
    /// `None` means no map is registered and bare specifiers
    /// fail with the no-map message. Lives next to
    /// `document_url` because it is per-realm, per-document
    /// state with the same lifetime; a navigation rebuilds the
    /// runtime, so a fresh document starts with no map.
    pub(crate) import_map: Option<crate::import_map::ImportMap>,
    /// The CORS preflight cache (M138, Fetch Standard §4.9):
    /// key → expiry instant. Lives next to `import_map`
    /// because it is the same kind of state — per-document,
    /// rebuilt on navigation, never shared across documents
    /// (the cache INSTANCE is the network-partition boundary,
    /// so the key carries no separate partition field).
    /// JS-only: only `fetch_binding` touches it.
    #[cfg(feature = "js")]
    pub(crate) preflight_cache: crate::cors::PreflightCache,
    /// Host hook for `window.localStorage` /
    /// `window.sessionStorage` (M49), installed by `Engine`
    /// (`BoaRuntime::set_storage_hook`). `None` means the
    /// bindings throw a `TypeError` instead of returning a
    /// fake empty store.
    pub(crate) storage_hook: Option<crate::storage::StorageHook>,
    /// Host hook for `window.indexedDB` (M51), installed by
    /// `Engine` (`BoaRuntime::set_idb_hook`). `None` means the
    /// bindings throw a `TypeError` instead of returning a
    /// fake empty factory.
    pub(crate) idb_hook: Option<crate::indexed_db::IdbHook>,
    /// M261: Cache Storage hook (context+origin partition).
    pub(crate) cache_hook: Option<crate::cache_storage::CacheHook>,
    /// Viewport in CSS px, set by `Engine` (M12 Fase B). Read by
    /// the `window.innerWidth` / `window.innerHeight` getters.
    /// `Cell` (not a plain field) so the getters can read it while
    /// `HostState` is borrowed elsewhere.
    pub(crate) viewport: Cell<(f32, f32)>,
    /// M215: device pixel ratio (1.0 default; CDP deviceScaleFactor emulation). `window.devicePixelRatio` + srcset choice read it.
    pub(crate) device_pixel_ratio: Cell<f32>,
    /// M232: emulated color scheme / reduced motion for
    /// `matchMedia` (engine-forwarded, like the viewport).
    pub(crate) color_scheme: Cell<veyra_css::ColorScheme>,
    pub(crate) reduced_motion: Cell<veyra_css::ReducedMotion>,
    /// Emulated touch points (M40): `navigator.maxTouchPoints`
    /// reads this cell — `0` when touch emulation is off (the
    /// default), `N` when `Emulation.setTouchEmulationEnabled`
    /// turned it on (`1` unless the CDP param said otherwise).
    /// `Cell` for the same reason as `viewport`: the getter
    /// reads it while `HostState` may be borrowed elsewhere.
    pub(crate) max_touch_points: Cell<u32>,
    /// M218: offline emulation flag; `navigator.onLine` = !offline, fetch/XHR fail while set.
    pub(crate) offline: Cell<bool>,
    /// M249: BiDi emulation overrides resolved by the engine
    /// store for this tab. Shared doc state, so window,
    /// sandbox, frame and worker realms of the tab all read
    /// the same value. `None` = no override (engine default).
    pub(crate) user_agent_override: RefCell<Option<String>>,
    pub(crate) locale_override: RefCell<Option<String>>,
    pub(crate) orientation_override: RefCell<Option<String>>,
    pub(crate) screen_area_override: Cell<Option<(u32, u32)>>,
    /// M250: BiDi geolocation override for this tab
    /// (`None` = no override and no real provider — the
    /// binding answers an honest error, never fabricated
    /// coordinates).
    pub(crate) geolocation_override: RefCell<Option<GeolocationOverride>>,
    /// Navigation-history length (M52): `window.history.length`
    /// reads this cell — the tab's history length at the time
    /// this runtime was built for the current document (the
    /// length only changes on a navigation, which rebuilds the
    /// runtime). `Cell` for the same reason as `viewport`.
    pub(crate) history_length: Cell<usize>,
    /// Navigation-history index (M160): the current entry's
    /// index into the tab's history. `pushState` folds
    /// synchronously against this + `history_length` (a push
    /// from the middle truncates forward entries, so the new
    /// length is `index + 2`, not `length + 1`). Maintained
    /// by the engine at every site that maintains
    /// `history_length` (setup, navigation, the pushState /
    /// replaceState / traverse drain arms). `Cell` for the
    /// same reason as `history_length`.
    pub(crate) history_index: Cell<usize>,
    /// Current entry's history state (M57): `window.history.state`
    /// reads this — `None` means no state (reads as `null`).
    /// Set by `Engine` at setup (`set_history_state`) from the
    /// per-tab state vector; `pushState` / `replaceState`
    /// mutations reach it through the same path (the drain
    /// re-injects after mutating the vector).
    pub(crate) history_state: Option<IdbValue>,
    /// `window.history.scrollRestoration` (M57): stored attribute
    /// only — restoration across navigations is unimplemented
    /// (M88: scrolling exists now; restoration still does not).
    /// `false` = `"auto"` (default), `true` = `"manual"`. `Cell`
    /// so the accessor can write it while `HostState` is borrowed.
    pub(crate) history_scroll_restoration_manual: Cell<bool>,
    /// Deferred history actions (M57): `history.back()` /
    /// `forward()` / `go()` / `pushState()` / `replaceState()`
    /// append here; `Engine::after_js_for` drains them in call
    /// order after the script task. See `HistoryAction`.
    pub(crate) history_actions: RefCell<Vec<HistoryAction>>,
    /// Deferred form submissions (M66): `form.submit()` /
    /// `requestSubmit()` / the click default action / Enter
    /// append here; `Engine::after_js_for` drains them right
    /// after the history actions. See `form::SubmitAction`.
    pub(crate) submit_actions: RefCell<Vec<SubmitAction>>,
    /// Deferred anchor navigations (M67): clicking an
    /// `<a href>` appends here; `Engine::after_js_for`
    /// drains them right after the form submissions. See
    /// `NavigateAction`.
    pub(crate) navigate_actions: RefCell<Vec<NavigateAction>>,
    /// M214: deferred file-chooser requests — a click whose
    /// default action hit an `<input type=file>` (directly or
    /// via its `<label>`) appends the input node here;
    /// `Engine::after_js_for` drains them and the actor
    /// broadcasts CDP `Page.fileChooserOpened` / BiDi
    /// `input.fileDialogOpened`. Capped like navigations.
    pub(crate) file_chooser_requests: RefCell<Vec<NodeRef>>,
    /// Deferred page reloads (M174): `location.reload()`
    /// appends here; `Engine::after_js_for` drains them by
    /// calling `reload_with_loader`, right after the
    /// navigations and before the `document.write` rewrite.
    /// See `ReloadAction`.
    pub(crate) reload_actions: RefCell<Vec<ReloadAction>>,
    /// `document.write` state (M161): the write buffer, the
    /// script-created-parser flag and the one queued rewrite
    /// (see `DocumentWriteState`). The bindings drive it;
    /// `Engine::after_js_for` drains the queued rewrite
    /// LAST, after every other deferred action.
    pub(crate) write_state: RefCell<DocumentWriteState>,
    /// M204 H13: document selection shared across realms
    /// (utility world selectText must be visible to main).
    #[cfg(feature = "js")]
    pub(crate) selection: Rc<RefCell<Option<veyra_dom::live_range::LiveRangeRef>>>,
    #[cfg(feature = "js")]
    pub(crate) selection_backward: Rc<Cell<bool>>,
    /// M236: coalesced `selectionchange` queued (drained as a
    /// task in `tick`, document realm).
    #[cfg(feature = "js")]
    pub(crate) selectionchange_pending: Rc<Cell<bool>>,
    /// Deferred worker lifecycle actions (M120): `new
    /// Worker()` / `worker.terminate()` / the worker scope's
    /// `close()` append here; `Engine::after_js_for` drains
    /// them in call order after the other deferred actions.
    /// See `WorkerAction`.
    pub(crate) worker_actions: RefCell<Vec<WorkerAction>>,
    /// Inbound `postMessage` payloads waiting for each worker
    /// (M120): worker id → JSON strings, in send order. The
    /// page runtime's `postMessage` pushes here (or into
    /// `worker_pending_by_host` when the worker has not been
    /// created yet); the worker runtime's `tick` pops its own
    /// queue and dispatches one `message` event per payload.
    /// JSON strings only — structured clone is out of scope
    /// for Tier 1 (see `worker_bindings.rs`).
    pub(crate) worker_inbound: RefCell<HashMap<u64, VecDeque<crate::indexed_db::IdbValue>>>,
    /// Outbound `postMessage` payloads from workers to the page
    /// (M120): (worker id, JSON string), in send order. The
    /// worker runtime's `postMessage` pushes here;
    /// `Engine::after_js_for` drains them and dispatches one
    /// `message` event per payload at the page's `Worker`
    /// object. Kept separate from `worker_inbound` so the two
    /// directions never share a queue.
    pub(crate) worker_outbound: RefCell<Vec<(u64, crate::indexed_db::IdbValue)>>,
    /// `postMessage` payloads posted to a `Worker` object whose
    /// engine worker has not been created yet (M120): host ref
    /// id → JSON strings, in send order. `new Worker()` queues
    /// the create action, and the engine drains it only in
    /// `after_js_for` — a `postMessage` in the SAME evaluate
    /// would otherwise throw on a worker that does not exist
    /// yet. On creation the engine moves these into
    /// `worker_inbound[worker_id]`, preserving send order.
    pub(crate) worker_pending_by_host: RefCell<HashMap<u64, Vec<crate::indexed_db::IdbValue>>>,
    /// Per-`<select>` selected-option indices (M66): node
    /// pointer → selected indices into the option list, in
    /// document order. Lazily created by
    /// `form::ensure_select_state` (defaults from the
    /// `selected` attributes / the first non-disabled option).
    pub(crate) select_state: HashMap<usize, Vec<usize>>,
    /// M234: selectedness of detached <option> nodes
    /// (keyed by node ptr), set via the `selected` IDL
    /// setter / `new Option(..., selected)` before the
    /// option has an owner <select>.
    pub(crate) option_selectedness: HashMap<usize, bool>,
    /// Past names map (M162, WHATWG HTML §4.10.3): per-form
    /// name → the element the form's named getter resolved
    /// that name to, so a rename keeps resolving the old
    /// name. Key `(form pointer, name)` → the node (held
    /// strongly — one node per distinct resolved name, per
    /// document; the entry is validated LAZILY at read time
    /// (`form::lookup_past_form_name`): the node must still
    /// be in the form's tree AND still be owned by the form,
    /// else the entry is dropped. The owner itself is never
    /// stored — always recomputed from the live tree.
    /// Lives here (shared main + sandbox realms, M111), not
    /// in per-runtime `HostState`.
    pub(crate) past_form_names: HashMap<(usize, String), NodeRef>,
    /// Time origin for `performance.now()` (M35): captured ONCE
    /// at `SharedDocState` creation. `now()` is `state.now -
    /// time_origin`; `state.now` moves on every tick, the origin
    /// never does. The epoch twin (`time_origin_epoch_ms`) is
    /// `performance.timeOrigin`, captured at the same moment.
    pub(crate) time_origin: Instant,
    pub(crate) time_origin_epoch_ms: f64,
    /// Canvas 2d surfaces (M85): DOM-node pointer → drawing
    /// surface, per tab (M41/M42 isolation — never shared
    /// across runtimes). The binding creates the surface lazily
    /// on first `getContext('2d')`; `take_canvas_bitmaps`
    /// snapshots the dirty ones into shareable bitmaps for the
    /// display builder. JS-only: the stub build has no bindings,
    /// hence no canvases.
    #[cfg(feature = "js")]
    pub(crate) canvas_surfaces: HashMap<usize, veyra_paint::CanvasSurface>,
    /// True when any canvas surface drew since the last
    /// `take_canvas_bitmaps` (M85). Draws set ONLY this flag —
    /// never `mutated` — so a `fillRect` repaints (paint-dirty
    /// only) without a style+layout rebuild.
    #[cfg(feature = "js")]
    pub(crate) canvas_bitmaps_dirty: bool,
    /// Next `__veyra_refs` object-handle id — tab-global (see
    /// the struct doc): every realm of the tab mints from this
    /// one counter, so a handle can never alias an object of
    /// another realm.
    pub(crate) next_ref_id: u64,
    /// Raw DOM mutations, in order (M111 §2.9): `record_dom_mutation`
    /// appends every mutation here, and every runtime's `tick()`
    /// drains the entries since its own cursor into ITS
    /// observers — so a `MutationObserver` registered in a sandbox
    /// realm fires for mutations made in the main realm (and vice
    /// versa). Observer delivery itself is a microtask job, so
    /// this changes no delivery timing: the mutating runtime
    /// still records synchronously into its own observers and
    /// only OTHER realms go through the log.
    #[cfg(feature = "js")]
    pub(crate) mutation_log: RefCell<Vec<crate::observer::MutationEvent>>,
    /// Per-runtime read cursors into `mutation_log`, keyed by
    /// `HostState::host_id`. A runtime registers its cursor at
    /// `observe()` time (so it never misses a mutation made after
    /// registration) and advances it on every drain; the log is
    /// truncated to the smallest registered cursor, so it stays
    /// bounded by one tick's worth of mutations. `release_document`
    /// unregisters the runtime's cursor.
    #[cfg(feature = "js")]
    pub(crate) mutation_cursors: RefCell<HashMap<u64, usize>>,
    /// The tab's frame registry (M179): shared into every
    /// runtime of the tab by the engine (`set_frame_registry`).
    /// `None` in a bare runtime (no engine) — iframe
    /// `contentWindow` / `contentDocument` then read `null`
    /// honestly. Each frame has its OWN `SharedDocState`; only
    /// this registry handle is shared.
    pub(crate) frames: Option<Rc<RefCell<FrameRegistry>>>,
    /// This runtime's own frame id (M179): `None` = top-level
    /// window, `Some(id)` = a child frame. Set by the engine
    /// right after creation, like `worker_id`.
    pub(crate) frame_id: Option<u64>,
    /// Deferred frame navigations (M179): `(frame id, url)`
    /// queued by `contentWindow.location.href` sets;
    /// `Engine::after_js_for` drains them. Per-document like
    /// the other deferred queues.
    pub(crate) frame_navigations: RefCell<Vec<(u64, String)>>,
    /// The engine-wide cross-tab window registry (M217):
    /// shared into every runtime of every tab by the engine
    /// (`set_window_registry`). `None` in a bare runtime —
    /// `window.open` then queues the navigation and returns
    /// `null` honestly (no proxy can be honoured).
    pub(crate) windows: Option<Rc<RefCell<crate::window_registry::WindowRegistry>>>,
    /// This runtime's own tab id (M217), set with the window
    /// registry. `None` in a bare runtime.
    pub(crate) tab_id: Option<u64>,
    /// This tab's own window-registry id (M217): the entry
    /// other tabs' proxies and this realm's `window.opener`
    /// resolve through.
    pub(crate) window_id: Option<u64>,
    /// This tab's browser context id (M217): named-target
    /// reuse is scoped to it.
    pub(crate) browser_context_id: Option<String>,
    /// M201 H3: document security policy (CSP / Permissions /
    /// Referrer), set by the engine at document install.
    pub(crate) policy: veyra_core::DocumentPolicy,
    /// M201 H2: effective sandbox flags for this document
    /// (`None` = not sandboxed).
    pub(crate) sandbox: Option<veyra_core::SandboxFlags>,
    /// M202: `document.referrer` — the Referer value this
    /// document was loaded with ("" when none / suppressed).
    pub(crate) document_referrer: String,
    /// M202: queued CSP violation reports
    /// `(directive, blocked_uri)`; the engine drains and
    /// POSTs them best-effort (report-uri/report-to).
    pub(crate) csp_reports: Vec<(String, String)>,
    /// M202: automation (CDP/BiDi) evaluate depth. While >0
    /// the CSP eval stub delegates to the real intrinsics:
    /// driver evaluate runs in a utility world in Chrome and
    /// page CSP does not govern it. Page code cannot raise
    /// this itself (only engine evaluate entry points do).
    pub(crate) privileged_eval_depth: u32,
    /// M202: CSP eval stub currently installed in this
    /// realm (runtime is reused across navigations, so the
    /// stub must be removed when a later document allows
    /// eval again).
    pub(crate) csp_eval_stub_installed: bool,
    /// M202: HSTS lookup hook (ws: -> wss: upgrade).
    pub(crate) hsts_hook: Option<HstsHook>,
    /// Blob URL registry (M198): full `blob:<origin>/<uuid>`
    /// URL → (bytes, MIME type). Per-document (hence per-tab:
    /// each tab/frame owns its `SharedDocState`; the tab's
    /// workers and sandbox realms share it, so a worker can
    /// fetch a page-minted blob URL and vice versa — the spec
    /// shape). `revokeObjectURL` removes the entry; a lookup
    /// miss is an honest network failure. JS-only.
    #[cfg(feature = "js")]
    pub(crate) blob_urls: HashMap<String, (Rc<Vec<u8>>, String)>,
    /// Blob URL mint counter (M198): mixed into the uuid so
    /// two mints in the same nanosecond still differ.
    #[cfg(feature = "js")]
    pub(crate) next_blob_id: u64,
    /// M203 A200-H8: total bytes held by `blob_urls`
    /// (maintained on mint/revoke for the byte cap).
    #[cfg(feature = "js")]
    pub(crate) blob_url_bytes: usize,
    /// M234: `navigator.userActivation.hasBeenActive` — set by
    /// trusted input dispatch (mousedown/click/keydown/touch).
    pub(crate) user_has_been_active: Cell<bool>,
    /// M234: last trusted activation instant (`isActive`
    /// transient window, ~5s like Chrome).
    pub(crate) user_last_activation: Cell<Option<Instant>>,
    /// M246: the classic script element currently executing
    /// (`document.currentScript`); set by the executor around
    /// each classic entry, null for modules/evaluate.
    pub(crate) current_script: Option<NodeRef>,
    /// M246: `document.designMode` ("on" = whole document
    /// editable through the contenteditable model).
    pub(crate) design_mode: bool,
}

impl Default for SharedDocState {
    fn default() -> Self {
        SharedDocState {
            document_root: Node::document(),
            document_url: None,
            ready_state: ReadyState::default(),
            visibility_hidden: false,
            image_hook: None,
            image_pixels_hook: None,
            layout_hook: None,
            style_hook: None,
            hit_test_hook: None,
            scroll_hook: None,
            scroll_maps: crate::scroll::ScrollMaps::default(),
            active_element: None,
            input_state: Rc::new(RefCell::new(HashMap::new())),
            media_state: HashMap::new(),
            output_state: HashMap::new(),
            custom_validity: HashMap::new(),
            pointer_captures: HashMap::new(),
            clipboard: None,
            mutated: false,
            mutation_generation: Rc::new(Cell::new(0)),
            style_generation: Rc::new(Cell::new(0)),
            dom_change_generation: Rc::new(Cell::new(0)),
            fetch_hook: None,
            prompt_hook: None,
            ws_cookie_hook: None,
            document_cookie_hook: None,
            async_fetch_hook: None,
            keepalive_inflight_bytes: 0,
            module_fetch_hook: None,
            import_map: None,
            #[cfg(feature = "js")]
            preflight_cache: crate::cors::PreflightCache::default(),
            storage_hook: None,
            idb_hook: None,
            cache_hook: None,
            viewport: Cell::new((800.0, 600.0)),
            device_pixel_ratio: Cell::new(1.0),
            color_scheme: Cell::new(veyra_css::ColorScheme::Light),
            reduced_motion: Cell::new(veyra_css::ReducedMotion::NoPreference),
            max_touch_points: Cell::new(0),
            offline: Cell::new(false),
            user_agent_override: RefCell::new(None),
            locale_override: RefCell::new(None),
            orientation_override: RefCell::new(None),
            screen_area_override: Cell::new(None),
            geolocation_override: RefCell::new(None),
            history_length: Cell::new(0),
            history_index: Cell::new(0),
            history_state: None,
            history_scroll_restoration_manual: Cell::new(false),
            history_actions: RefCell::new(Vec::new()),
            submit_actions: RefCell::new(Vec::new()),
            navigate_actions: RefCell::new(Vec::new()),
            file_chooser_requests: RefCell::new(Vec::new()),
            reload_actions: RefCell::new(Vec::new()),
            write_state: RefCell::new(DocumentWriteState::default()),
            #[cfg(feature = "js")]
            selection: Rc::new(RefCell::new(None)),
            #[cfg(feature = "js")]
            selection_backward: Rc::new(Cell::new(false)),
            #[cfg(feature = "js")]
            selectionchange_pending: Rc::new(Cell::new(false)),
            worker_actions: RefCell::new(Vec::new()),
            worker_inbound: RefCell::new(HashMap::new()),
            worker_outbound: RefCell::new(Vec::new()),
            worker_pending_by_host: RefCell::new(HashMap::new()),
            select_state: HashMap::new(),
            option_selectedness: HashMap::new(),
            past_form_names: HashMap::new(),
            time_origin: Instant::now(),
            time_origin_epoch_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs_f64() * 1000.0)
                .unwrap_or(0.0),
            #[cfg(feature = "js")]
            canvas_surfaces: HashMap::new(),
            #[cfg(feature = "js")]
            canvas_bitmaps_dirty: false,
            next_ref_id: 1,
            #[cfg(feature = "js")]
            mutation_log: RefCell::new(Vec::new()),
            #[cfg(feature = "js")]
            mutation_cursors: RefCell::new(HashMap::new()),
            frames: None,
            frame_id: None,
            frame_navigations: RefCell::new(Vec::new()),
            windows: None,
            tab_id: None,
            window_id: None,
            browser_context_id: None,
            policy: veyra_core::DocumentPolicy::default(),
            sandbox: None,
            document_referrer: String::new(),
            csp_reports: Vec::new(),
            privileged_eval_depth: 0,
            csp_eval_stub_installed: false,
            hsts_hook: None,
            #[cfg(feature = "js")]
            blob_urls: HashMap::new(),
            #[cfg(feature = "js")]
            next_blob_id: 1,
            #[cfg(feature = "js")]
            blob_url_bytes: 0,
            user_has_been_active: Cell::new(false),
            user_last_activation: Cell::new(None),
            current_script: None,
            design_mode: false,
        }
    }
}

impl SharedDocState {
    /// M163: how many DOM mutations landed in `mutation_log`
    /// since the last AX drain — and advance the AX cursor past
    /// them. The AX cursor is a dedicated entry in
    /// `mutation_cursors`, keyed by `u64::MAX` (real
    /// `HostState::host_id`s come from `NEXT_HOST_ID`, which
    /// starts at 1 — no collision). It NEVER consumes the
    /// observers' cursor: the log is truncated to the smallest
    /// registered cursor, exactly like `drain_shared_mutations`,
    /// so an entry survives until every consumer (observers AND
    /// AX) has passed it. A first drain starts at the log's end
    /// (a new document never reports old mutations).
    #[cfg(feature = "js")]
    pub fn ax_drain_mutation_count(&self) -> usize {
        const AX_CURSOR_KEY: u64 = u64::MAX;
        let mut log = self.mutation_log.borrow_mut();
        let mut cursors = self.mutation_cursors.borrow_mut();
        let cursor = cursors
            .get(&AX_CURSOR_KEY)
            .copied()
            .unwrap_or_else(|| log.len());
        let new = log.len() - cursor;
        cursors.insert(AX_CURSOR_KEY, log.len());
        let min = cursors.values().copied().min().unwrap_or(0);
        if min > 0 {
            log.drain(..min);
            for c in cursors.values_mut() {
                *c -= min;
            }
        }
        new
    }
}

/// Process-wide counter for `HostState::host_id` (M111 §2.9):
/// every `HostState` gets a fresh id, so the shared mutation log
/// can key one read cursor per runtime.
static NEXT_HOST_ID: AtomicU64 = AtomicU64::new(1);

/// Per-realm JS state (M111): everything in here belongs to ONE
/// Boa `Context` — its listeners, timers, refs and wrapper cache
/// — and is never shared with another realm of the tab. The
/// document truth lives in `shared` (see `SharedDocState`).
/// Several fields are only touched by the `js` implementation; the
/// stub build keeps them so both builds share one `HostState`.
#[cfg_attr(not(feature = "js"), allow(dead_code))]
pub(crate) struct HostState {
    /// The tab's shared document state (M111): every runtime of
    /// the tab (main + sandboxes) holds the same `Rc`.
    pub shared: Rc<RefCell<SharedDocState>>,
    /// True only for the runtime that owns the document (the one
    /// built by `BoaRuntime::new`); sandbox runtimes built by
    /// `new_sandbox` leave it `false`. Event dispatch uses it to
    /// decide whether an inline (`on*`) handler compiles here
    /// (document realm) or is deferred to the engine drain
    /// (sandbox realm — M111 §2.9).
    pub is_document_realm: bool,
    /// The MAIN runtime this sandbox realm merges its event
    /// dispatch with (M121): `Some` only in a sandbox realm
    /// (set by the engine right after `new_sandbox`); `None`
    /// in the document realm (its walk runs its own listeners
    /// only) and in workers (no DOM). The edge is sandbox →
    /// main, never main → sandbox, so it cannot cycle: the main
    /// runtime's own `merged_peer` is always `None`. The merged
    /// walk borrows the peer per phase (`events::run_phase` /
    /// `run_window_phase`), never for a whole walk.
    #[cfg(feature = "js")]
    pub merged_peer: Option<Rc<RefCell<BoaRuntime>>>,
    /// M229: while true, `merged_peer_for` returns `None` —
    /// an isolated dispatch into a sandbox realm (file-input
    /// events replayed from the document realm) must not
    /// re-run the main realm's listeners.
    pub suppress_merged_peer: bool,
    /// The engine-assigned worker id of THIS runtime (M120):
    /// `Some(id)` only for a worker runtime (built by
    /// `BoaRuntime::new_worker`, set by the engine right after
    /// creation); `None` for the document and sandbox realms.
    /// The worker scope's `close()` / `postMessage` read it to
    /// address the shared queues, and `tick` uses it to find
    /// this runtime's inbound queue. `Cell` so the bindings can
    /// read it while `HostState` is borrowed elsewhere.
    pub worker_id: Cell<Option<u64>>,
    /// Unique id for this `HostState` (M111 §2.9): keys this
    /// runtime's read cursor in `SharedDocState::mutation_cursors`,
    /// so the shared mutation log can be truncated to the slowest
    /// runtime. Assigned from a process-wide counter in
    /// `HostState::new`; a fresh `HostState` (e.g. after
    /// `release_document`) gets a fresh id.
    pub host_id: u64,
    /// Staging buffer: native functions append here during JS
    /// execution; drained into `BoaRuntime`'s owned vecs by every
    /// public entry point before it returns.
    pub console_staging: Vec<ConsoleEntry>,
    /// M204 H15: console.time timers per realm.
    pub console_timers: std::collections::HashMap<String, std::time::Instant>,
    /// Staging buffer for script errors (same discipline).
    pub errors_staging: Vec<JsError>,
    pub timers: HashMap<u64, Timer>,
    pub next_timer_id: u64,
    /// Clock for timers: the `Instant` of the last `tick` (or of
    /// runtime creation). Timers are driven by the caller, never by
    /// a background thread.
    pub now: Instant,
    /// `requestAnimationFrame` callbacks (M35): rAF id → ref id of
    /// the stored callback in `__veyra_refs`. One-shot, drained
    /// by `BoaRuntime::tick` (all pending callbacks fire on the
    /// next tick; registrations during a drain fire on the tick
    /// after that). Same discipline as `timers`.
    pub raf_callbacks: HashMap<u64, u64>,
    /// M227: queued dialog `close` events (spec queues a task;
    /// drained by `tick`, never fired synchronously from close()).
    pub pending_dialog_close: Vec<veyra_dom::NodeRef>,
    /// M262: queued popover `toggle` events (spec task queue;
    /// drained by `tick` like dialog close).
    pub pending_popover_toggle: Vec<(veyra_dom::NodeRef, &'static str, &'static str)>,
    /// M263: queued fullscreenchange/error tasks.
    pub pending_fullscreen_events: Vec<(veyra_dom::NodeRef, &'static str)>,
    pub next_raf_id: u64,
    /// DOM node pointer (`Rc` address) → wrapper ref id in
    /// `__veyra_refs`. Preserves wrapper identity: the same node
    /// always projects to the same JS object.
    pub wrapper_cache: HashMap<usize, u64>,
    /// (node pointer, event type) → listeners in registration order.
    pub listeners: HashMap<(usize, String), Vec<ListenerEntry>>,
    /// Window listeners (M24): event type → listeners in
    /// registration order. Window is not a node, so it cannot use
    /// the (node pointer, type) key of `listeners`.
    pub window_listeners: HashMap<String, Vec<ListenerEntry>>,
    /// M238: signal id → state, for `AbortSignal.timeout()`
    /// timer callbacks (plain u64 capture) and abort purge.
    pub abort_signals: HashMap<u64, Rc<RefCell<AbortSignalState>>>,
    /// `window.on*` handler ref ids (M57, generalized M101):
    /// event type → ref id of the current handler in
    /// `__veyra_refs`. The setter replaces the old entry in
    /// `window_listeners`, so at most one on* handler is live.
    pub window_on_handlers: HashMap<String, u64>,
    /// `on*` handler ref ids for Document/Element nodes (M101):
    /// (node pointer, event type) → ref id of the current
    /// handler in `__veyra_refs`. Mirrors `window_on_handlers`
    /// for the node side; the setter replaces the old entry in
    /// `listeners`, so at most one on* handler is live per
    /// (node, type).
    pub node_on_handlers: HashMap<(usize, String), u64>,
    /// Inline event-handler content-attribute state (M106):
    /// (node pointer, event type) → `InlineHandlerState`. The
    /// `ref_id` (when `Some`) is the compiled inline handler's
    /// live `on*` entry in `listeners`; `last_attribute` is the
    /// attribute value as last synced. At most one `on*` entry
    /// (IDL or inline) is live per (node, type) — see
    /// `remove_live_on_handler` in bindings.rs.
    pub node_inline_handlers: HashMap<(usize, String), InlineHandlerState>,
    /// Inline-handler state for the WINDOW slot (M119): bare
    /// event type → `InlineHandlerState`. The `<body>` /
    /// `<frameset>` element's `on<type>` content attribute for
    /// a window-reflecting name (WHATWG HTML §8.1.8.1 — the
    /// 24-name `WINDOW_REFLECTING` table in events.rs) compiles
    /// into the WINDOW slot, not the node's: `window_listeners`
    /// holds the live entry, `window_on_handlers` the IDL one.
    /// Same one-live-entry rule as the node maps, keyed by
    /// type alone — see `remove_live_window_on_handler` in
    /// bindings.rs.
    pub window_inline_handlers: HashMap<String, InlineHandlerState>,
    /// M128: the spec's `in error reporting mode` flag (WHATWG
    /// HTML §8.1.4.6 "report an exception") — while a window
    /// `error` event is being dispatched for an uncaught error,
    /// errors recorded by the dispatch (e.g. a throwing
    /// `onerror` handler) must NOT re-dispatch. Per-runtime:
    /// the main and sandbox runtimes have separate states.
    pub in_error_reporting_mode: bool,
    /// Host (microtask) jobs run since the last `drain_jobs`.
    pub host_jobs_run: usize,
    /// `MutationObserver` registry (M23): observer id → state.
    /// `BTreeMap` (not `HashMap`) so delivery order is the
    /// deterministic ascending observer id. JS-only: the stub
    /// build has no bindings, hence no observers.
    #[cfg(feature = "js")]
    pub observers: crate::observer::ObserverMap,
    /// Next `MutationObserver` id (starts at 1).
    #[cfg(feature = "js")]
    pub next_observer_id: u64,
    /// `IntersectionObserver` registry (M67): observer id → state
    /// (callback ref + observed targets). Same shape as the
    /// `MutationObserver` registry above; the delivery is
    /// synchronous at `observe()` time, so there is no pending
    /// queue — only the set matters.
    #[cfg(feature = "js")]
    pub intersection_observers: crate::intersection::IntersectionMap,
    /// Next `IntersectionObserver` id (starts at 1).
    #[cfg(feature = "js")]
    pub next_intersection_id: u64,
    /// `ResizeObserver` registry (M198): observer id → state.
    /// Same shape as the intersection registry; delivery runs
    /// in `tick` after rAF (see `resize.rs`).
    #[cfg(feature = "js")]
    pub resize_observers: crate::resize::ResizeMap,
    /// Next `ResizeObserver` id (starts at 1).
    #[cfg(feature = "js")]
    pub next_resize_id: u64,
    /// Current selection range (M58): `window.getSelection()` /
    /// `document.getSelection()` read this — `None` means no
    /// selection (`rangeCount` 0, `toString()` `""`). A plain
    /// `Option<RangeState>` (not `Rc<RefCell<…>>`): nothing else
    /// holds a reference to the range — `addRange` copies the
    /// boundaries in, `getRangeAt` copies them out. JS-only: the
    /// stub build has no bindings, hence no selection.
    /// M204 H13: shared with every realm of the document
    /// (cloned from SharedDocState at construction).
    #[cfg(feature = "js")]
    pub selection: Rc<RefCell<Option<veyra_dom::live_range::LiveRangeRef>>>,
    /// M189: selection direction (anchor after focus).
    #[cfg(feature = "js")]
    pub selection_backward: Rc<Cell<bool>>,
    /// M236: shared coalesced-selectionchange flag.
    #[cfg(feature = "js")]
    pub selectionchange_pending: Rc<Cell<bool>>,
    /// M236: per-realm JS object identity cache for the
    /// selection range (`getRangeAt(0) === getRangeAt(0)`,
    /// and `===` the range passed to `addRange` in this
    /// realm): (state ptr, object).
    #[cfg(feature = "js")]
    pub selection_range_cache: Option<(usize, JsObject)>,
    pub max_script_bytes: usize,
    /// The `__veyra_refs` root object (a property of the global
    /// object, hence GC-reachable). `None` before `install_globals`
    /// and in the no-`js` stub build.
    #[cfg(feature = "js")]
    pub refs: Option<JsObject>,
    /// M194: unhandled-rejection queue shared with the Boa
    /// `HostHooks` of this realm.
    #[cfg(feature = "js")]
    pub rejection_tracker: crate::rejection_bindings::SharedRejectionTracker,
    /// Live `WebSocket` instances (M82): weak handles for the
    /// tick poll (`poll_ws_inbound`) — the registry never keeps a
    /// socket alive; dead entries are pruned on each poll.
    /// JS-only: the stub build has no bindings, hence no sockets.
    #[cfg(feature = "js")]
    pub ws_poll: Vec<Weak<RefCell<crate::ws_bindings::WsState>>>,
    /// Live `EventSource` instances (M254): weak handles for
    /// the tick poll, same shape as `ws_poll`.
    #[cfg(feature = "js")]
    pub es_poll: Vec<Weak<RefCell<crate::eventsource_bindings::EsState>>>,
    /// M208 (A200-H11): in-flight async `fetch()` / XHR
    /// requests of THIS realm (deferred resolvers and XHR
    /// objects live in this realm's `__veyra_refs`), polled
    /// by `BoaRuntime::tick` like `ws_poll`.
    #[cfg(feature = "js")]
    pub pending_async: Vec<crate::bindings::PendingAsync>,
    /// M231: open `IDBDatabase` connections of THIS realm
    /// (the lifecycle registry: `versionchange` targets +
    /// upgrade/delete blockers). Per-realm like `observers` —
    /// a connection from another tab is not visible here
    /// (recorded remainder).
    #[cfg(feature = "js")]
    pub idb_connections: Vec<crate::indexed_db_bindings::IdbConnectionEntry>,
    /// M231: upgrade/delete requests waiting for other
    /// connections of this realm to close, FIFO.
    #[cfg(feature = "js")]
    pub idb_pending: Vec<crate::indexed_db_bindings::IdbPendingRequest>,
    /// M232: live `MediaQueryList` objects of this realm
    /// (weak-ish registry: entries hold the JS object; a
    /// list with no listeners is pruned on viewport change).
    #[cfg(feature = "js")]
    pub media_query_lists: Vec<crate::media_query_bindings::MqlEntry>,
    /// M232: next MediaQueryList id.
    #[cfg(feature = "js")]
    pub next_mql_id: u64,
    /// M234: `console.count` counters per label.
    pub console_counts: std::collections::HashMap<String, u64>,
    /// M234: `console.group` nesting depth (message indent).
    pub console_group_depth: usize,
    /// M234: legacy `window.status` string.
    pub window_status: String,
    /// M234: pending `requestIdleCallback` registrations.
    #[cfg(feature = "js")]
    pub idle_callbacks: Vec<IdleCallback>,
    /// M234: next idle-callback id.
    #[cfg(feature = "js")]
    pub next_idle_id: u64,
    /// M234: `performance.mark/measure` entries (marks and
    /// measures in creation order; the navigation entry is
    /// synthesized on read).
    #[cfg(feature = "js")]
    pub perf_entries: Vec<PerfEntry>,
    /// M259: live PerformanceObservers in this realm.
    #[cfg(feature = "js")]
    pub perf_observers: Vec<PerfObserverState>,
    /// M259: frozen navigation-entry duration (first read);
    /// no loadEventEnd signal exists in state yet.
    #[cfg(feature = "js")]
    pub perf_nav_duration: Option<f64>,
    /// M234: Web Locks state for this realm (held + queue).
    #[cfg(feature = "js")]
    pub locks: std::collections::HashMap<String, LockEntry>,
    /// M234: in-flight lock requests by request id.
    #[cfg(feature = "js")]
    pub lock_requests: std::collections::HashMap<u64, LockRequest>,
    /// M234: next lock request id.
    #[cfg(feature = "js")]
    pub next_lock_id: u64,
    /// M251: custom-elements registry state for this realm
    /// (per-realm isolation: another realm/tab has its own).
    #[cfg(feature = "js")]
    pub ce: crate::custom_elements::CeState,
    /// M251: cheap gate for the native-call reaction drain —
    /// false until the first successful define().
    #[cfg(feature = "js")]
    pub ce_active: std::cell::Cell<bool>,
}

/// M234: one pending `requestIdleCallback`.
#[cfg(feature = "js")]
pub(crate) struct IdleCallback {
    pub id: u64,
    pub ref_id: u64,
    pub registered: Instant,
    pub timeout: Option<std::time::Duration>,
}

/// M234: one `performance` timeline entry (mark or measure).
#[cfg(feature = "js")]
#[derive(Clone)]
pub(crate) struct PerfEntry {
    pub name: String,
    pub entry_type: &'static str,
    pub start_time: f64,
    pub duration: f64,
    /// `__cb_<id>` refs key holding the `detail` value.
    pub detail_ref: Option<u64>,
}

/// M259: one live `PerformanceObserver` in this realm.
#[cfg(feature = "js")]
pub(crate) struct PerfObserverState {
    pub id: u64,
    pub callback_ref: u64,
    pub types: Vec<&'static str>,
    pub queue: Vec<PerfEntry>,
    pub scheduled: bool,
}

/// M234: Web Locks per-name state (one realm; cross-tab
/// locking is a recorded remainder).
#[cfg(feature = "js")]
#[derive(Default)]
pub(crate) struct LockEntry {
    /// Granted holders: (request id, mode).
    pub held: Vec<(u64, String)>,
    /// Waiting request ids, FIFO.
    pub queue: std::collections::VecDeque<u64>,
}

/// M234: one `navigator.locks.request` in flight.
#[cfg(feature = "js")]
pub(crate) struct LockRequest {
    pub name: String,
    pub mode: String,
    pub if_available: bool,
    /// `__cb_<id>` refs key holding the callback.
    pub callback_ref: u64,
    /// Deferred-promise resolver id for the returned promise.
    pub deferred_id: u64,
}

/// M234: record a trusted user activation
/// (`navigator.userActivation`).
#[cfg(feature = "js")]
pub(crate) fn mark_user_activation(state: &Rc<RefCell<HostState>>) {
    let shared = state.borrow().shared.clone();
    let shared = shared.borrow();
    shared.user_has_been_active.set(true);
    shared.user_last_activation.set(Some(Instant::now()));
}

impl HostState {
    /// Build per-realm state over an existing shared document
    /// (M111): the main runtime builds the shared doc from the
    /// `Document`; a sandbox runtime is built over the same
    /// handle, so the two share the document and nothing else.
    pub(crate) fn new(shared: Rc<RefCell<SharedDocState>>) -> Self {
        #[cfg(feature = "js")]
        let (selection, selection_backward, selectionchange_pending) = {
            let sh = shared.borrow();
            (
                sh.selection.clone(),
                sh.selection_backward.clone(),
                sh.selectionchange_pending.clone(),
            )
        };
        HostState {
            shared,
            is_document_realm: false,
            #[cfg(feature = "js")]
            merged_peer: None,
            suppress_merged_peer: false,
            worker_id: Cell::new(None),
            host_id: NEXT_HOST_ID.fetch_add(1, Ordering::Relaxed),
            console_staging: Vec::new(),
            console_timers: std::collections::HashMap::new(),
            errors_staging: Vec::new(),
            timers: HashMap::new(),
            next_timer_id: 1,
            now: Instant::now(),
            raf_callbacks: HashMap::new(),
            pending_dialog_close: Vec::new(),
            pending_popover_toggle: Vec::new(),
            pending_fullscreen_events: Vec::new(),
            next_raf_id: 1,
            wrapper_cache: HashMap::new(),
            listeners: HashMap::new(),
            window_listeners: HashMap::new(),
            abort_signals: HashMap::new(),
            window_on_handlers: HashMap::new(),
            node_on_handlers: HashMap::new(),
            node_inline_handlers: HashMap::new(),
            window_inline_handlers: HashMap::new(),
            in_error_reporting_mode: false,
            host_jobs_run: 0,
            #[cfg(feature = "js")]
            observers: crate::observer::ObserverMap::new(),
            #[cfg(feature = "js")]
            next_observer_id: 1,
            #[cfg(feature = "js")]
            intersection_observers: crate::intersection::IntersectionMap::new(),
            #[cfg(feature = "js")]
            next_intersection_id: 1,
            #[cfg(feature = "js")]
            resize_observers: crate::resize::ResizeMap::new(),
            #[cfg(feature = "js")]
            next_resize_id: 1,
            #[cfg(feature = "js")]
            selection,
            #[cfg(feature = "js")]
            selection_backward,
            #[cfg(feature = "js")]
            selectionchange_pending,
            #[cfg(feature = "js")]
            selection_range_cache: None,
            max_script_bytes: DEFAULT_MAX_SCRIPT_BYTES,
            #[cfg(feature = "js")]
            refs: None,
            #[cfg(feature = "js")]
            rejection_tracker: Default::default(),
            #[cfg(feature = "js")]
            ws_poll: Vec::new(),
            #[cfg(feature = "js")]
            es_poll: Vec::new(),
            #[cfg(feature = "js")]
            pending_async: Vec::new(),
            #[cfg(feature = "js")]
            idb_connections: Vec::new(),
            #[cfg(feature = "js")]
            idb_pending: Vec::new(),
            #[cfg(feature = "js")]
            media_query_lists: Vec::new(),
            #[cfg(feature = "js")]
            next_mql_id: 1,
            console_counts: std::collections::HashMap::new(),
            console_group_depth: 0,
            window_status: String::new(),
            #[cfg(feature = "js")]
            idle_callbacks: Vec::new(),
            #[cfg(feature = "js")]
            next_idle_id: 1,
            #[cfg(feature = "js")]
            perf_entries: Vec::new(),
            #[cfg(feature = "js")]
            perf_observers: Vec::new(),
            #[cfg(feature = "js")]
            perf_nav_duration: None,
            #[cfg(feature = "js")]
            locks: std::collections::HashMap::new(),
            #[cfg(feature = "js")]
            lock_requests: std::collections::HashMap::new(),
            #[cfg(feature = "js")]
            next_lock_id: 1,
            #[cfg(feature = "js")]
            ce: crate::custom_elements::CeState::default(),
            #[cfg(feature = "js")]
            ce_active: std::cell::Cell::new(false),
        }
    }
}

impl Default for HostState {
    fn default() -> Self {
        HostState::new(Rc::new(RefCell::new(SharedDocState::default())))
    }
}

/// Concrete Boa implementation. Bindings are implemented against
/// `BoaRuntime` directly (see the honesty note in `lib.rs`); the
/// `JsRuntime` trait covers the engine seam, not every binding call.
pub struct BoaRuntime {
    #[cfg(feature = "js")]
    context: Context,
    /// The URL-based module loader installed on the `Context`
    /// (M10). Kept so entry modules can reuse its parse cache and
    /// so the executor can diff its module count. `None` in the
    /// no-`js` stub build.
    #[cfg(feature = "js")]
    module_loader: std::rc::Rc<crate::loader::VeyraModuleLoader>,
    state: Rc<RefCell<HostState>>,
    /// Timezone override cell for `Emulation.setTimezoneOverride`
    /// (M147). Boa-free (`Rc<RefCell<..>>` over a parsed zone),
    /// so it exists in the stub build too; the `HostHooks`
    /// that read it are installed only in the `js` build.
    timezone: veyra_core::timezone::TimezoneOverride,
    /// Owned console log (drained from staging; see module docs).
    console_logs: Vec<ConsoleEntry>,
    /// Owned script errors (drained from staging; see module docs).
    script_errors: Vec<JsError>,
}

/// Parse Boa's throw position out of a `JsError` message (M128).
/// Returns 1-based `(line, column)`. Shapes, all observed live
/// from Boa 0.22.0 (`veyra js-eval`, 2026-11-23). Precedence
/// matters — the first line's trailing position is the OUTERMOST
/// frame (where the error escaped), NOT the throw site:
/// `function f(){ throw new Error('deep'); } f();` reports
/// `Error: deep (js-eval:5:2)` on the first line (the `f()` call)
/// but `at f (js-eval:2:9)` on the first frame (the throw).
/// Chrome's `window.onerror` reports the throw site, so:
/// 1. the FIRST stack frame's `(FILE:LINE:COL)` —
///    `    at f (js-eval:2:9)` / `    at <main> (js-eval:1:7)`
///    (a string throw has no position on its first line, only
///    here); split from the right on `:` so a URL filename with
///    a port survives;
/// 2. else the first line's trailing `(FILE:LINE:COL)` — only
///    when there is no stack at all;
/// 3. else `at line L, col C` — a SyntaxError reports
///    `... at line 1, col 7 (native)`.
/// Returns `(None, None)` when no shape matches — the caller
/// then reports `(0, 0)`, never a fabricated position.
/// (M131: the protocol layers now read `line`/`column` from the
/// `JsError` fields populated here — M96's `parse_boa_position`
/// in the protocol crates, which searched for `" at:"` and
/// matched NONE of these shapes, was deleted in M131; see the
/// M131 eval doc §2.1.)
#[cfg(feature = "js")]
pub(crate) fn parse_boa_error_position(message: &str) -> (Option<u32>, Option<u32>) {
    // Shared tail parser: `(FILE:LINE:COL)` → (line, col).
    fn paren_position(s: &str) -> Option<(u32, u32)> {
        let open = s.rfind('(')?;
        let close = s[open + 1..].find(')')?;
        let inside = &s[open + 1..open + 1 + close];
        let (before_col, col) = inside.rsplit_once(':')?;
        let col: u32 = col.parse().ok()?;
        let (_file, line) = before_col.rsplit_once(':')?;
        let line: u32 = line.parse().ok()?;
        Some((line, col))
    }
    // (1) First stack frame — the throw site.
    for line in message.lines() {
        if line.trim_start().starts_with("at ") {
            if let Some(pos) = paren_position(line) {
                return (Some(pos.0), Some(pos.1));
            }
        }
    }
    // (2) First line's trailing position — no stack at all.
    let first_line = message.lines().next().unwrap_or("");
    if let Some(pos) = paren_position(first_line) {
        return (Some(pos.0), Some(pos.1));
    }
    // (3) SyntaxError shape: `... at line 1, col 7 (native)`.
    if let Some(at) = message.find("at line ") {
        let rest = &message[at + 8..];
        if let Some((line_s, col_rest)) = rest.split_once(", col ") {
            let col_digits: String = col_rest
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if let (Ok(line), Ok(col)) =
                (line_s.trim().parse::<u32>(), col_digits.parse::<u32>())
            {
                return (Some(line), Some(col));
            }
        }
    }
    (None, None)
}

/// Convert a Boa error into the host `JsError` (M7). The throw
/// position is parsed out of the message string (Boa 0.22
/// surfaces it nowhere else) and stored 1-based on the error —
/// see `parse_boa_error_position`.
#[cfg(feature = "js")]
pub(crate) fn boa_error_to_js(err: &BoaError, filename: Option<&str>) -> JsError {
    let message = err.to_string();
    let (line, column) = parse_boa_error_position(&message);
    let mut js_err = JsError::new(message);
    js_err.line = line;
    js_err.column = column;
    if let Some(name) = filename {
        js_err.filename = Some(name.to_string());
    }
    js_err
}

impl BoaRuntime {
    /// Move the staging buffers into the owned vecs. Called at the
    /// end of every public entry point that can run JS.
    /// `pub(crate)`: the merged walk (M121, `events.rs`) drains
    /// the PEER runtime's staging at the end of a sandbox walk —
    /// a main listener's `console.log` / throw during the merge
    /// must surface in the same command, exactly as the drain
    /// replay's own `drain_staging` did before it.
    #[cfg_attr(not(feature = "js"), allow(dead_code))]
    pub(crate) fn drain_staging(&mut self) {
        let mut state = self.state.borrow_mut();
        self.console_logs.append(&mut state.console_staging);
        self.script_errors.append(&mut state.errors_staging);
        // M203 A200-H8: retain only the newest entries. The
        // staging push site already caps a single burst, so
        // this bounds accumulation across entry points.
        if self.console_logs.len() > MAX_CONSOLE_ENTRIES {
            let excess = self.console_logs.len() - MAX_CONSOLE_ENTRIES;
            self.console_logs.drain(..excess);
        }
        if self.script_errors.len() > MAX_CONSOLE_ENTRIES {
            let excess = self.script_errors.len() - MAX_CONSOLE_ENTRIES;
            self.script_errors.drain(..excess);
        }
    }

    pub fn console_logs(&self) -> &[ConsoleEntry] {
        &self.console_logs
    }

    pub fn script_errors(&self) -> &[JsError] {
        &self.script_errors
    }

    pub fn clear_console(&mut self) {
        self.console_logs.clear();
        self.state.borrow_mut().console_staging.clear();
    }

    /// Restore console entries into a fresh runtime (M161):
    /// `Engine::setup_js_for` preserves the old runtime's log
    /// across a rebuild, so console output recorded during a
    /// navigation-triggering command is not lost with the old
    /// realm. The actor's watermark diff (`console_new`) stays
    /// exact: preserved entries keep their positions, so the
    /// tail after `before` holds exactly the entries recorded
    /// during the command — including a `console.debug` tag
    /// Playwright's `setContent` waits on.
    /// M209 A200-M10: record an engine-side error (e.g. a
    /// drained navigation that failed) in the console log
    /// instead of swallowing it.
    pub fn push_console_entry(&mut self, level: ConsoleLevel, message: String) {
        self.console_logs.push(ConsoleEntry { level, message });
        if self.console_logs.len() > MAX_CONSOLE_ENTRIES {
            let excess = self.console_logs.len() - MAX_CONSOLE_ENTRIES;
            self.console_logs.drain(..excess);
        }
    }

    pub fn restore_console_logs(&mut self, mut logs: Vec<ConsoleEntry>) {
        // M203 A200-H8: same retention cap as drain_staging.
        if logs.len() > MAX_CONSOLE_ENTRIES {
            let excess = logs.len() - MAX_CONSOLE_ENTRIES;
            logs.drain(..excess);
        }
        self.console_logs = logs;
    }

    /// Record a host-side script error (executor cap skips, eval
    /// failures surfaced by the executor). Called outside JS
    /// execution, so it writes to the owned vec directly.
    pub(crate) fn record_script_error(&mut self, err: JsError) {
        self.script_errors.push(err);
    }

    /// True when this runtime can actually run JavaScript (the `js`
    /// feature is on). The stub always returns false.
    #[cfg(feature = "js")]
    pub fn js_enabled(&self) -> bool {
        true
    }

    /// True when this runtime can actually run JavaScript (the `js`
    /// feature is on). The stub always returns false.
    #[cfg(not(feature = "js"))]
    pub fn js_enabled(&self) -> bool {
        false
    }

    pub fn set_max_script_bytes(&mut self, bytes: usize) {
        self.state.borrow_mut().max_script_bytes = bytes;
    }

    /// The tab's shared document state (M111) — the handle a
    /// sandbox runtime is built from (`new_sandbox`). Feature-
    /// independent: exists in the stub build too.
    pub fn shared_doc(&self) -> Rc<RefCell<SharedDocState>> {
        self.state.borrow().shared.clone()
    }

    /// Set the viewport `window.innerWidth` / `window.innerHeight`
    /// report (M12 Fase B). Called by `Engine` on resize and when
    /// a fresh runtime is created; the getters read this cell, so
    /// no runtime rebuild is needed.
    pub fn set_viewport(&mut self, width: f32, height: f32) {
        let old = self.state.borrow().shared.borrow().viewport.get();
        self.state.borrow().shared.borrow().viewport.set((width, height));
        // M232: MediaQueryList change events on a real resize.
        #[cfg(feature = "js")]
        if old != (width, height) {
            crate::media_query_bindings::notify_media_change(&mut self.context, &self.state);
            self.drain_staging();
        }
    }

    /// M232: forward emulated media preferences for
    /// `matchMedia`; fires `change` on flipped lists.
    pub fn set_media_preferences(
        &mut self,
        scheme: veyra_css::ColorScheme,
        motion: veyra_css::ReducedMotion,
    ) {
        let changed = {
            let state = self.state.borrow();
            let shared = state.shared.borrow();
            let changed = shared.color_scheme.get() != scheme
                || shared.reduced_motion.get() != motion;
            shared.color_scheme.set(scheme);
            shared.reduced_motion.set(motion);
            changed
        };
        #[cfg(feature = "js")]
        if changed {
            crate::media_query_bindings::notify_media_change(&mut self.context, &self.state);
            self.drain_staging();
        }
    }

    /// Set the emulated touch-point count `navigator.maxTouchPoints`
    /// reports (M40). Called by `Engine` when touch emulation is
    /// toggled and when a fresh runtime is created; the getter
    /// reads the cell, so no runtime rebuild is needed.
    /// M215: set the device pixel ratio (emulation-aware).
    pub fn set_device_pixel_ratio(&mut self, dpr: f32) {
        let dpr = if dpr > 0.0 { dpr } else { 1.0 };
        self.state.borrow().shared.borrow().device_pixel_ratio.set(dpr);
    }

    pub fn set_max_touch_points(&mut self, points: u32) {
        self.state.borrow().shared.borrow().max_touch_points.set(points);
    }

    /// M218: set offline emulation; on change dispatch
    /// `offline`/`online` at the window (trusted, no bubble).
    pub fn set_offline(&mut self, offline: bool) {
        let _changed = {
            let state = self.state.borrow();
            let shared = state.shared.borrow();
            let old = shared.offline.get();
            shared.offline.set(offline);
            old != offline
        };
        #[cfg(feature = "js")]
        if _changed && offline {
            // M250: going offline disconnects live
            // WebSockets in this realm (spec network
            // conditions: error + close 1006), before the
            // `offline` event so handlers see final states.
            crate::ws_bindings::disconnect_all_ws(&mut self.context, &self.state);
            // M254: offline aborts live EventSource streams
            // and holds reconnect until online.
            crate::eventsource_bindings::set_sse_offline(&self.state, true);
        }
        #[cfg(feature = "js")]
        if _changed && !offline {
            crate::eventsource_bindings::set_sse_offline(&self.state, false);
        }
        #[cfg(feature = "js")]
        if _changed {
            use crate::bindings::{wrap_event, EventState};
            let kind = if offline { "offline" } else { "online" };
            let event_state = Rc::new(RefCell::new(EventState::new(kind.to_string(), false, false, false)));
            event_state.borrow_mut().is_trusted = true;
            let event_obj = wrap_event(event_state.clone(), &mut self.context, &self.state);
            crate::events::dispatch_event_at_window(&mut self.context, &self.state, &event_state, &event_obj);
            self.drain_staging();
        }
    }
    pub fn is_offline(&self) -> bool {
        self.state.borrow().shared.borrow().offline.get()
    }

    /// M249: BiDi emulation overrides resolved by the engine
    /// store. Cells live in shared doc state, so every realm
    /// of the tab (window/sandbox/frame/worker) reads them.
    pub fn set_user_agent_override(&mut self, ua: Option<&str>) {
        *self.state.borrow().shared.borrow_mut().user_agent_override.borrow_mut() =
            ua.map(|s| s.to_string());
    }

    pub fn set_locale_override(&mut self, locale: Option<&str>) {
        *self.state.borrow().shared.borrow_mut().locale_override.borrow_mut() =
            locale.map(|s| s.to_string());
    }

    pub fn set_geolocation_override(&mut self, geo: Option<GeolocationOverride>) {
        *self.state.borrow().shared.borrow_mut().geolocation_override.borrow_mut() = geo;
    }

    pub fn set_screen_area_override(&mut self, area: Option<(u32, u32)>) {
        self.state.borrow().shared.borrow().screen_area_override.set(area);
    }

    /// M249: orientation override; on an effective type
    /// change fire `change` at screen.orientation and the
    /// legacy `orientationchange` at window (trusted).
    pub fn set_orientation_override(&mut self, orientation: Option<&str>) {
        let changed = {
            let state = self.state.borrow();
            let shared = state.shared.borrow();
            let old = shared.orientation_override.borrow().clone();
            *shared.orientation_override.borrow_mut() =
                orientation.map(|s| s.to_string());
            old.as_deref() != orientation
        };
        #[cfg(feature = "js")]
        if changed {
            crate::navigator_window_bindings::notify_orientation_change(
                &mut self.context,
                &self.state,
            );
            self.drain_staging();
        }
    }

    /// Install the per-browser-context clipboard store (M147):
    /// the shared `Rc` the `navigator.clipboard` binding reads
    /// and writes. Called by `Engine` when a fresh runtime is
    /// created; the store itself lives in the engine's
    /// `clipboard_stores` map, so the text survives runtime
    /// rebuilds (navigation) and is shared by every tab of
    /// the context — but never by another context.
    pub fn set_clipboard_store(&mut self, store: Rc<RefCell<ClipboardStore>>) {
        self.state.borrow().shared.borrow_mut().clipboard = Some(store);
    }

    /// Set the `Emulation.setTimezoneOverride` zone (M147):
    /// the IANA zone NAME (`None` clears, back to system local
    /// time). Called by `Engine` when the override changes and
    /// when a fresh runtime is created; the `HostHooks` read
    /// the cell, so no runtime rebuild is needed.
    pub fn set_timezone_override(&mut self, name: Option<&str>) {
        veyra_core::timezone::set_timezone_cell(&self.timezone, name);
    }

    /// Set the navigation-history length `window.history.length`
    /// reports (M52). Called by `Engine` when a fresh runtime
    /// is created for a document; the getter reads the cell, so
    /// no runtime rebuild is needed. (M160: the length also
    /// changes synchronously inside `pushState` / `replaceState`
    /// now — the binding folds the action into this cell, and
    /// the drain overwrites it with the engine's final value.)
    pub fn set_history_length(&mut self, length: usize) {
        self.state.borrow().shared.borrow().history_length.set(length);
    }

    /// Set the navigation-history index `history_index` holds
    /// (M160): the current entry's index into the tab's
    /// history. Called by `Engine` wherever it maintains
    /// `history_length` (setup, navigation, the pushState /
    /// replaceState / traverse drain arms); the binding's
    /// synchronous fold reads it to compute the post-push
    /// length.
    pub fn set_history_index(&mut self, index: usize) {
        self.state.borrow().shared.borrow().history_index.set(index);
    }

    /// Set the current entry's history state `window.history.state`
    /// (M57). `None` = no state (reads as `null`).
    pub fn set_history_state(&mut self, state: Option<IdbValue>) {
        self.state.borrow().shared.borrow_mut().history_state = state;
    }

    /// Set the document URL `location.href` reads (M57): a
    /// `pushState` / `replaceState` changes the document's URL
    /// without rebuilding the runtime, so the drain updates it
    /// in place (same cell the `location` getter reads).
    pub fn set_document_url(&mut self, url: String) {
        self.state.borrow().shared.borrow_mut().document_url = Some(url);
    }

    /// M201 H2/H3: install document policy + sandbox flags.
    /// M202: when CSP forbids eval, the realm's `eval` /
    /// `Function` (and async/generator constructors) are
    /// replaced with throwing stubs BEFORE any page script
    /// runs. When eval is allowed the intrinsics are left
    /// untouched, so direct-eval scope semantics are exact.
    /// Automation evaluate runs through `Context::eval`
    /// directly and is never blocked (it is not page eval).
    pub fn set_document_policy(
        &mut self,
        policy: veyra_core::DocumentPolicy,
        sandbox: Option<veyra_core::SandboxFlags>,
    ) {
        let eval_allowed = policy.allows_eval();
        let shared = self.state.borrow().shared.clone();
        {
            let mut shared = shared.borrow_mut();
            shared.policy = policy;
            shared.sandbox = sandbox;
        }
        #[cfg(feature = "js")]
        if eval_allowed {
            let installed = shared.borrow().csp_eval_stub_installed;
            if installed {
                shared.borrow_mut().csp_eval_stub_installed = false;
                let restore = r#"
(() => {
  const o = globalThis.__veyra_eval_originals;
  delete globalThis.__veyra_eval_originals;
  if (!o) return;
  Object.defineProperty(globalThis, "eval", {
    value: o.eval, writable: true, configurable: true });
  Object.defineProperty(globalThis, "Function", {
    value: o.Function, writable: true, configurable: true });
  try { Object.defineProperty(o.Function.prototype, "constructor", {
    value: o.Function, writable: true, configurable: true }); } catch (e) {}
  try { Object.defineProperty(
    Object.getPrototypeOf(async function () {}), "constructor",
    { value: o.asyncFn, writable: true, configurable: true }); } catch (e) {}
  try { Object.defineProperty(
    Object.getPrototypeOf(function* () {}), "constructor",
    { value: o.genFn, writable: true, configurable: true }); } catch (e) {}
  try { Object.defineProperty(
    Object.getPrototypeOf(async function* () {}), "constructor",
    { value: o.asyncGenFn, writable: true, configurable: true }); } catch (e) {}
})();
"#;
                let _ = self
                    .context
                    .eval(boa_engine::Source::from_bytes(restore));
            }
        }
        #[cfg(feature = "js")]
        if !eval_allowed && !shared.borrow().csp_eval_stub_installed {
            shared.borrow_mut().csp_eval_stub_installed = true;
            // Temporary report hook: the patch captures it in
            // a closure and deletes the global, so page code
            // cannot reach it.
            {
                let report = crate::bindings::native_fn(
                    &mut self.context,
                    "__veyra_csp_violation",
                    0,
                    &self.state,
                    |_this, _args, state, _ctx| {
                        state
                            .borrow()
                            .shared
                            .borrow_mut()
                            .csp_reports
                            .push(("script-src".to_string(), "eval".to_string()));
                        Ok(BoaValue::undefined())
                    },
                );
                let gate = crate::bindings::native_fn(
                    &mut self.context,
                    "__veyra_csp_eval_gate",
                    0,
                    &self.state,
                    |_this, _args, state, _ctx| {
                        Ok(BoaValue::from(
                            state.borrow().shared.borrow().privileged_eval_depth > 0,
                        ))
                    },
                );
                let global = self.context.global_object();
                let _ = global.set(
                    boa_engine::js_string!("__veyra_csp_eval_gate"),
                    BoaValue::from(gate),
                    false,
                    &mut self.context,
                );
                let _ = global.set(
                    boa_engine::js_string!("__veyra_csp_violation"),
                    BoaValue::from(report),
                    false,
                    &mut self.context,
                );
            }
            // Replace every reachable code-generation entry
            // point. The originals become unreachable from
            // page code: global `eval`/`Function`,
            // `Function.prototype.constructor` (covers
            // `(() => {}).constructor`), and the async /
            // generator function constructors.
            let patch = r#"
(() => {
  const report = globalThis.__veyra_csp_violation;
  delete globalThis.__veyra_csp_violation;
  const gate = globalThis.__veyra_csp_eval_gate;
  delete globalThis.__veyra_csp_eval_gate;
  const refuse = () => {
    try { report(); } catch (e) {}
    throw new EvalError(
      "Refused to evaluate a string as JavaScript because " +
      "'unsafe-eval' is not an allowed source of script in " +
      "the following Content Security Policy directive");
  };
  const OrigFunction = Function;
  const OrigEval = eval;
  const blocked = function (...args) {
    if (gate()) return OrigFunction(...args);
    refuse();
  };
  const blockedEval = function (...args) {
    if (gate()) return OrigEval(...args);
    refuse();
  };
  Object.defineProperty(globalThis, "eval", {
    value: blockedEval, writable: true, configurable: true,
  });
  Object.defineProperty(globalThis, "Function", {
    value: blocked, writable: true, configurable: true,
  });
  try {
    Object.defineProperty(OrigFunction.prototype, "constructor", {
      value: blocked, writable: true, configurable: true,
    });
  } catch (e) {}
  Object.defineProperty(globalThis, "__veyra_eval_originals", {
    value: {
      eval: OrigEval,
      Function: OrigFunction,
      asyncFn: Object.getPrototypeOf(async function () {}).constructor,
      genFn: Object.getPrototypeOf(function* () {}).constructor,
      asyncGenFn: Object.getPrototypeOf(async function* () {}).constructor,
    },
    configurable: true,
  });
  const wrapCtor = (orig) => function (...args) {
    if (gate()) return orig(...args);
    refuse();
  };
  try {
    const o = Object.getPrototypeOf(async function () {}).constructor;
    Object.defineProperty(
      Object.getPrototypeOf(async function () {}), "constructor",
      { value: wrapCtor(o), writable: true, configurable: true });
  } catch (e) {}
  try {
    const o = Object.getPrototypeOf(function* () {}).constructor;
    Object.defineProperty(
      Object.getPrototypeOf(function* () {}), "constructor",
      { value: wrapCtor(o), writable: true, configurable: true });
  } catch (e) {}
  try {
    const o = Object.getPrototypeOf(async function* () {}).constructor;
    Object.defineProperty(
      Object.getPrototypeOf(async function* () {}), "constructor",
      { value: wrapCtor(o), writable: true, configurable: true });
  } catch (e) {}
})();
"#;
            let _ = self
                .context
                .eval(boa_engine::Source::from_bytes(patch));
        }
    }

    /// M202: `document.referrer` for this document.
    pub fn set_document_referrer(&mut self, referrer: String) {
        self.state.borrow().shared.borrow_mut().document_referrer = referrer;
    }

    /// M202: install the HSTS lookup hook.
    pub fn set_hsts_hook(&mut self, hook: HstsHook) {
        self.state.borrow().shared.borrow_mut().hsts_hook = Some(hook);
    }

    /// M202: take queued CSP violation reports.
    /// M202: raise/lower automation-evaluate privilege for
    /// the CSP eval gate (see SharedDocState field).
    pub fn set_privileged_eval(&mut self, on: bool) {
        let state = self.state.borrow();
        let mut shared = state.shared.borrow_mut();
        if on {
            shared.privileged_eval_depth += 1;
        } else {
            shared.privileged_eval_depth =
                shared.privileged_eval_depth.saturating_sub(1);
        }
    }

    pub fn take_csp_reports(&mut self) -> Vec<(String, String)> {
        std::mem::take(&mut self.state.borrow().shared.borrow_mut().csp_reports)
    }

    /// Set `document.readyState` (M80): the engine drives
    /// the transitions (`Loading` is the fresh-runtime
    /// default; `Interactive` at DOMContentLoaded;
    /// `Complete` at load finish). The state cell exists in
    /// both the `js` and the stub build (shared `HostState`).
    pub fn set_ready_state(&mut self, state: ReadyState) {
        self.state.borrow().shared.borrow_mut().ready_state = state;
    }

    /// Read `document.readyState` (M80), for tests and the
    /// engine. The JS binding reads the same cell.
    pub fn ready_state(&self) -> ReadyState {
        self.state.borrow().shared.borrow().ready_state
    }

    /// M192: engine syncs `document.visibilityState`.
    pub fn set_visibility_hidden(&mut self, hidden: bool) {
        self.state.borrow().shared.borrow_mut().visibility_hidden = hidden;
    }

    /// Take the deferred history actions recorded since the last
    /// drain (M57). `Engine::after_js_for` applies them in call
    /// order. Works in the stub build too (empty vec: no JS ran).
    /// M211: resolve a `blob:` URL minted by this document
    /// (dynamic img/script/link loading in the engine).
    pub fn lookup_blob(&self, url: &str) -> Option<(Vec<u8>, String)> {
        #[cfg(feature = "js")]
        {
            crate::blob_bindings::lookup_blob_url(&self.state, url)
                .map(|(bytes, mime)| ((*bytes).clone(), mime))
        }
        #[cfg(not(feature = "js"))]
        {
            let _ = url;
            None
        }
    }

    pub fn take_history_actions(&mut self) -> Vec<HistoryAction> {
        self.state.borrow().shared.borrow().history_actions.take()
    }

    /// Take the queued `document.write` rewrite recorded since
    /// the last drain (M161). `Engine::after_js_for` applies it
    /// LAST, after every other deferred action. `None` when
    /// nothing was queued (or when a previous drain in the same
    /// evaluate already took it — the once-per-evaluate guard).
    pub fn take_write_rewrite(&mut self) -> Option<(String, String)> {
        self.state
            .borrow()
            .shared
            .borrow()
            .write_state
            .borrow_mut()
            .take_rewrite()
    }

    /// Take the deferred form submissions recorded since the
    /// last drain (M66). `Engine::after_js_for` navigates them
    /// in call order, right after the history actions. Works in
    /// the stub build too (empty vec: no JS ran).
    pub fn take_submit_actions(&mut self) -> Vec<SubmitAction> {
        self.state.borrow().shared.borrow().submit_actions.take()
    }

    /// Take the deferred anchor navigations recorded since
    /// the last drain (M67). `Engine::after_js_for`
    /// navigates them in call order, right after the form
    /// submissions. Works in the stub build too (empty vec:
    /// no JS ran).
    pub fn take_navigate_actions(&mut self) -> Vec<NavigateAction> {
        self.state.borrow().shared.borrow().navigate_actions.take()
    }

    /// M214: drain queued file-chooser input nodes.
    pub fn take_file_chooser_requests(&mut self) -> Vec<NodeRef> {
        self.state
            .borrow()
            .shared
            .borrow()
            .file_chooser_requests
            .take()
    }

    /// Take the deferred page reloads recorded since the
    /// last drain (M174). `Engine::after_js_for` reloads
    /// them in call order, right after the navigations.
    /// Works in the stub build too (empty vec: no JS ran).
    pub fn take_reload_actions(&mut self) -> Vec<ReloadAction> {
        self.state.borrow().shared.borrow().reload_actions.take()
    }

    /// The engine-assigned worker id of this runtime (M120):
    /// `Some(id)` only for worker runtimes, `None` otherwise.
    /// Works in the stub build too (always `None`: no worker
    /// can exist without JS).
    pub fn worker_id(&self) -> Option<u64> {
        self.state.borrow().worker_id.get()
    }

    /// Set the worker id (M120): called by the engine right
    /// after `new_worker`, before the script runs.
    pub fn set_worker_id(&mut self, id: u64) {
        self.state.borrow_mut().worker_id.set(Some(id));
    }

    /// Install the tab's frame registry + this runtime's own
    /// frame id (M179): called by the engine right after
    /// creation for the main, sandbox, and frame runtimes.
    /// `frame_id: None` = top-level window.
    pub fn set_frame_registry(
        &mut self,
        registry: Rc<RefCell<FrameRegistry>>,
        frame_id: Option<u64>,
    ) {
        let shared = self.state.borrow().shared.clone();
        let mut shared = shared.borrow_mut();
        shared.input_state = registry.borrow().input_state.clone();
        shared.frames = Some(registry);
        shared.frame_id = frame_id;
    }

    /// Install the engine-wide cross-tab window registry +
    /// this tab's identity in it (M217): called by the engine
    /// for the main, sandbox, and frame runtimes, like
    /// `set_frame_registry`.
    pub fn set_window_registry(
        &mut self,
        registry: Rc<RefCell<crate::window_registry::WindowRegistry>>,
        tab_id: u64,
        window_id: u64,
        browser_context_id: String,
    ) {
        let shared = self.state.borrow().shared.clone();
        let mut shared = shared.borrow_mut();
        shared.windows = Some(registry);
        shared.tab_id = Some(tab_id);
        shared.window_id = Some(window_id);
        shared.browser_context_id = Some(browser_context_id);
    }

    /// Drain deferred frame navigations (M179). Works in the
    /// stub build too (empty vec: no JS ran).
    pub fn take_frame_navigations(&self) -> Vec<(u64, String)> {
        self.state
            .borrow()
            .shared
            .borrow()
            .frame_navigations
            .take()
    }

    /// Drain the tab's deferred worker lifecycle actions
    /// (M120): `new Worker()` / `terminate()` / `close()`
    /// queued by any realm of the tab since the last drain.
    /// Takes from the SHARED state, so draining from any
    /// runtime of the tab is equivalent. Works in the stub
    /// build too (empty vec: no JS ran).
    pub fn take_worker_actions(&self) -> Vec<WorkerAction> {
        self.state.borrow().shared.borrow().worker_actions.take()
    }

    /// Drain the tab's worker→page `postMessage` payloads
    /// (M120): (worker id, JSON string) pairs queued by worker
    /// runtimes since the last drain. The engine dispatches
    /// each at the page's `Worker` object. Works in the stub
    /// build too (empty vec: no JS ran).
    pub fn take_worker_outbound(&self) -> Vec<(u64, crate::indexed_db::IdbValue)> {
        self.state.borrow().shared.borrow().worker_outbound.take()
    }

    /// Install the host hook for `fetch()` (M8). `Engine` calls
    /// this after creating the runtime; the hook is backed by the
    /// engine's HTTP client. Without a hook, `fetch()` rejects.
    pub fn set_fetch_hook(&mut self, hook: FetchHook) {
        self.state.borrow().shared.borrow_mut().fetch_hook = Some(hook);
    }

    /// Install the user-prompt hook (M245, BiDi dialog).
    pub fn set_prompt_hook(&mut self, hook: PromptHook) {
        self.state.borrow().shared.borrow_mut().prompt_hook = Some(hook);
    }

    /// M245: install the BiDi preload-script channel send
    /// function as `globalThis.__veyra_bidi_channel` for one
    /// preload run. The dispatch-wrapped preload source
    /// captures and deletes the global before page scripts
    /// run; the closure keeps working when the preload stores
    /// the send function. `callback` receives the channel
    /// name and the data as a BiDi RemoteValue JSON shape.
    pub fn install_bidi_channel(
        &mut self,
        channel: String,
        callback: Rc<dyn Fn(String, serde_json::Value)>,
    ) {
        #[cfg(not(feature = "js"))]
        {
            let _ = (channel, callback);
        }
        #[cfg(feature = "js")]
        {
        let func = crate::bindings::native_fn(
            &mut self.context,
            "__veyra_bidi_channel",
            1,
            &self.state,
            move |_this, args, _state, ctx| {
                let data = args
                    .first()
                    .map(|v| remote_value_json(v, ctx, 0))
                    .unwrap_or_else(|| serde_json::json!({"type": "undefined"}));
                callback(channel.clone(), data);
                Ok(BoaValue::undefined())
            },
        );
        let global = self.context.global_object();
        let _ = global.set(
            boa_engine::js_string!("__veyra_bidi_channel"),
            BoaValue::from(func),
            false,
            &mut self.context,
        );
        }
    }

    /// Install the WebSocket cookie hook (M220 A200-M7).
    pub fn set_ws_cookie_hook(&mut self, hook: WsCookieHook) {
        self.state.borrow().shared.borrow_mut().ws_cookie_hook = Some(hook);
    }

    /// Install the `document.cookie` hook (M233).
    pub fn set_document_cookie_hook(&mut self, hook: DocumentCookieHook) {
        self.state.borrow().shared.borrow_mut().document_cookie_hook = Some(hook);
    }

    /// Install the async host hook for `fetch()` / XHR (M208
    /// A200-H11). `Engine` calls this alongside
    /// `set_fetch_hook`; a request the hook declines (`None`)
    /// still runs on the synchronous hook.
    pub fn set_async_fetch_hook(&mut self, hook: AsyncFetchHook) {
        self.state.borrow().shared.borrow_mut().async_fetch_hook = Some(hook);
    }

    /// Install the host hook for `HTMLImageElement.complete` /
    /// `naturalWidth` / `naturalHeight` (M54). `Engine` calls
    /// this after creating the runtime; the hook is backed by
    /// the tab's per-load image-state map (populated by
    /// `load_images`). Without a hook, every `src`d image reads
    /// as never-attempted instead of a guessed `complete`.
    pub fn set_image_hook(&mut self, hook: ImageHook) {
        self.state.borrow().shared.borrow_mut().image_hook = Some(hook);
    }

    /// M240: install the decoded-pixel hook for canvas
    /// `drawImage` / `createPattern` with an `<img>` source.
    pub fn set_image_pixels_hook(&mut self, hook: ImagePixelsHook) {
        self.state.borrow().shared.borrow_mut().image_pixels_hook = Some(hook);
    }

    /// Install the host hook for `Element.getBoundingClientRect()`
    /// (M35). `Engine` calls this after creating the runtime; the
    /// hook is backed by the engine's geometry map (refreshed on
    /// every layout rebuild). Without a hook, the method throws
    /// a `TypeError` instead of returning fake zeros.
    pub fn set_layout_hook(&mut self, hook: LayoutHook) {
        self.state.borrow().shared.borrow_mut().layout_hook = Some(hook);
    }

    /// Install the host hook for scrolling (M88). `Engine` calls
    /// this after creating the runtime; the hook is backed by
    /// the tab's `ScrollMaps` (the closure captures clones of
    /// the maps' `Rc`s, never `HostState` itself). Without a
    /// hook, every scroll member throws a `TypeError` instead
    /// of pretending to scroll.
    pub fn set_scroll_hook(&mut self, hook: ScrollHook) {
        self.state.borrow().shared.borrow_mut().scroll_hook = Some(hook);
    }

    /// Clone the tab's scroll maps out (M88): the Engine uses
    /// this at setup (to build the `ScrollHook` and the
    /// scroll-aware layout/hit-test closures) and at layout
    /// refresh (to populate the maps from the layout tree).
    /// Cloning the `Rc`s is cheap; the maps themselves stay
    /// shared with the runtime.
    pub fn scroll_maps(&self) -> crate::scroll::ScrollMaps {
        self.state.borrow().shared.borrow().scroll_maps.clone()
    }

    /// M232: the shared DOM-mutation generation cell (see
    /// `SharedDocState::mutation_generation`); the engine's
    /// layout/style hook closures capture the clone.
    pub fn mutation_generation(&self) -> Rc<Cell<u64>> {
        self.state.borrow().shared.borrow().mutation_generation.clone()
    }

    /// M260: the shared style-only generation cell (see
    /// `SharedDocState::style_generation`).
    pub fn style_generation(&self) -> Rc<Cell<u64>> {
        self.state.borrow().shared.borrow().style_generation.clone()
    }

    /// Install the host hook for `window.getComputedStyle()` /
    /// `Element.checkVisibility()` (M37). `Engine` calls this
    /// after creating the runtime; the hook is backed by the
    /// engine's flat style snapshot (refreshed whenever the style
    /// map is rebuilt). Without a hook, both methods throw a
    /// `TypeError` instead of returning guessed values.
    pub fn set_style_hook(&mut self, hook: StyleHook) {
        self.state.borrow().shared.borrow_mut().style_hook = Some(hook);
    }

    /// Install the host hook for `window.localStorage` /
    /// `window.sessionStorage` (M49). `Engine` calls this after
    /// creating the runtime; the hook is backed by the engine's
    /// `StorageMaps` (local keyed by browser context + origin,
    /// session by tab + origin). Without a hook, both globals
    /// throw a `TypeError` instead of returning a fake store.
    pub fn set_storage_hook(&mut self, hook: crate::storage::StorageHook) {
        self.state.borrow().shared.borrow_mut().storage_hook = Some(hook);
    }

    /// Install the host hook for `window.indexedDB` (M51).
    /// `Engine` calls this after creating the runtime; the hook
    /// is backed by the engine's `IdbMaps` (per browser context
    /// + origin). Without a hook, the `indexedDB` accessor
    /// throws a `TypeError` instead of returning a fake factory.
    pub fn set_idb_hook(&mut self, hook: crate::indexed_db::IdbHook) {
        self.state.borrow().shared.borrow_mut().idb_hook = Some(hook);
    }

    /// M261: install the Cache Storage hook.
    pub fn set_cache_hook(&mut self, hook: crate::cache_storage::CacheHook) {
        self.state.borrow().shared.borrow_mut().cache_hook = Some(hook);
    }

    /// Install the host hook for `document.elementFromPoint()` /
    /// `document.elementsFromPoint()` (M37). `Engine` calls this
    /// after creating the runtime; the hook is backed by the
    /// engine's geometry map over the current document root.
    /// Without a hook, both methods throw a `TypeError` instead
    /// of returning a guessed element.
    pub fn set_hit_test_hook(&mut self, hook: HitTestHook) {
        self.state.borrow().shared.borrow_mut().hit_test_hook = Some(hook);
    }

    /// Install the host hook for module imports (M10). `Engine`
    /// calls this after creating the runtime; the hook is backed
    /// by the engine's resource loader (same MIME gate and caps
    /// as classic scripts). Without a hook, every import fails
    /// with a recorded error. The hook is read by the module
    /// loader at load time, so it may be installed after the
    /// runtime is created.
    pub fn set_module_fetch_hook(&mut self, hook: crate::loader::ModuleFetchHook) {
        self.state.borrow().shared.borrow_mut().module_fetch_hook = Some(hook);
    }

    /// Install (or clear, with `None`) the document's import map
    /// (M136). Called by the engine from `run_scripts`, after
    /// collecting the document's `<script type="importmap">`
    /// elements and before any module entry runs. The loader
    /// reads the map at load time, so it may be installed after
    /// the runtime is created; `import.meta.resolve` closures
    /// capture a clone of the map at module-evaluation time.
    pub fn set_import_map(&mut self, map: Option<crate::import_map::ImportMap>) {
        self.state.borrow().shared.borrow_mut().import_map = map;
    }

    /// Release everything this runtime holds for its document.
    /// Call BEFORE the runtime is dropped, when its tab navigates
    /// away or closes — the runtime MUST NOT be used afterwards.
    ///
    /// Why a reset is needed, not just a drop (M47 Phase 2):
    /// Boa 0.22's GC heap is THREAD-LOCAL (`boa_gc::BOA_GC`) and
    /// shared by every `Context` on the thread; dropping a
    /// `Context` does NOT free its objects. The ~175 native
    /// functions installed by `install_globals` each capture a
    /// clone of this runtime's `HostState` `Rc`, so the state
    /// survives the drop (measured: 177 strong refs after
    /// `drop(runtime)`, loader fully freed). And the state holds
    /// JS values — listener/observer/timer callbacks, the
    /// `__veyra_refs` root object — which Boa's mark-sweep treats
    /// as ROOTS: they keep the old realm's global object alive,
    /// which keeps the natives alive, which keeps the state alive.
    /// A cross-boundary cycle that `boa_gc::force_collect()` can
    /// NOT break (measured: still 177 refs after a forced
    /// collect, even after a second runtime ran). Resetting the
    /// state to default drops, deterministically and at once: the
    /// style hook (→ the old style snapshot), the layout and
    /// hit-test hooks (→ geometry map + hit root), the fetch and
    /// module hooks (→ the resource loader + network sink), the
    /// listeners/observers/timers/`refs` (→ the old realm's GC
    /// roots), and the document root (→ the old DOM). The emptied
    /// `HostState` shell itself survives until Boa's GC collects
    /// the natives — it is a few hundred bytes of empty maps plus
    /// a fresh empty document root, not the old document.
    pub fn release_document(&mut self) {
        // M111 §2.9: unregister this runtime's mutation-log cursor
        // before the state is replaced, or the dead cursor would
        // pin the shared log forever. The replacement `HostState`
        // gets a fresh `host_id` (it never observes old mutations).
        #[cfg(feature = "js")]
        {
            let host_id = self.state.borrow().host_id;
            self.state
                .borrow()
                .shared
                .borrow_mut()
                .mutation_cursors
                .borrow_mut()
                .remove(&host_id);
        }
        *self.state.borrow_mut() = HostState::default();
        self.console_logs.clear();
        self.script_errors.clear();
    }

    /// Number of distinct modules parsed for this document (entry
    /// + imports, deduped by URL). 0 in the no-`js` stub build.
    pub fn module_count(&self) -> usize {
        #[cfg(feature = "js")]
        {
            self.module_loader.module_count()
        }
        #[cfg(not(feature = "js"))]
        {
            0
        }
    }

    pub fn max_script_bytes(&self) -> usize {
        self.state.borrow().max_script_bytes
    }

    /// True when a binding mutated the DOM since the last call, and
    /// resets the flag. `Engine` polls this after every JS entry
    /// point and calls `Engine::note_dom_mutation()` when it is true.
    pub fn take_mutated(&mut self) -> bool {
        let borrowed = self.state.borrow();
        let mut shared = borrowed.shared.borrow_mut();
        let mutated = shared.mutated;
        shared.mutated = false;
        mutated
    }


    /// Snapshot every dirty canvas surface into a shareable
    /// bitmap map (M85): DOM-node pointer → `DecodedImage`, for
    /// the display builder (`PaintEngine::set_canvas_bitmaps`).
    /// Returns `None` when nothing drew since the last call
    /// (the engine then skips the paint-dirty mark entirely).
    /// Surfaces whose element is no longer in the document are
    /// dropped from the registry (a removed `<canvas>` must not
    /// keep painting, and must not pin its bitmap).
    #[cfg(feature = "js")]
    pub fn take_canvas_bitmaps(
        &mut self,
    ) -> Option<HashMap<usize, std::rc::Rc<veyra_resource::DecodedImage>>> {
        let borrowed = self.state.borrow();
        let mut shared = borrowed.shared.borrow_mut();
        if !shared.canvas_bitmaps_dirty || shared.canvas_surfaces.is_empty() {
            shared.canvas_bitmaps_dirty = false;
            return None;
        }
        shared.canvas_bitmaps_dirty = false;
        Some(Self::snapshot_canvas_bitmaps_locked(&mut shared))
    }

    /// Snapshot ALL live canvas surfaces, dirty or not (M85):
    /// the tab-change path (`Engine::paint` re-syncs the paint
    /// map when the active tab changes, and a tab drawn BEFORE
    /// it became active is not dirty anymore — its bitmaps
    /// must still come back). Does NOT touch the dirty flag.
    #[cfg(feature = "js")]
    pub fn canvas_bitmaps_snapshot(
        &mut self,
    ) -> HashMap<usize, std::rc::Rc<veyra_resource::DecodedImage>> {
        let borrowed = self.state.borrow();
        let mut shared = borrowed.shared.borrow_mut();
        Self::snapshot_canvas_bitmaps_locked(&mut shared)
    }

    /// The shared snapshot core: live-filter (drop surfaces
    /// whose element left the document) + resize-to-live-attrs
    /// + `to_decoded_image` per surface. The resize is what
    /// makes a `setAttribute('width')` / IDL resize visible
    /// even when no draw ran since (a resize blanks the
    /// bitmap, per spec); an oversize resize keeps the old
    /// size (the documented cap). Caller holds `state`
    /// mutably.
    #[cfg(feature = "js")]
    fn snapshot_canvas_bitmaps_locked(
        state: &mut SharedDocState,
    ) -> HashMap<usize, std::rc::Rc<veyra_resource::DecodedImage>> {
        let live: HashMap<usize, NodeRef> =
            veyra_dom::traversal::descendants_inclusive(&state.document_root)
                .into_iter()
                .map(|n| (std::rc::Rc::as_ptr(&n) as *const () as usize, n))
                .collect();
        let mut out = HashMap::new();
        state.canvas_surfaces.retain(|ptr, surface| {
            let Some(node) = live.get(ptr) else {
                return false;
            };
            let (w, h) = crate::canvas_bindings::canvas_attr_size(node);
            let _ = surface.ensure_size(w, h);
            out.insert(*ptr, surface.to_decoded_image());
            true
        });
        out
    }

    /// The document root this runtime is bound to.
    pub fn document_root(&self) -> NodeRef {
        self.state.borrow().shared.borrow().document_root.clone()
    }

    /// The document URL this runtime is bound to (`None` for
    /// `about:blank` / URL-less documents). The executor uses it
    /// to tell inline module entries (whose URL *is* the document
    /// URL) from external ones (any other URL).
    pub fn document_url(&self) -> Option<String> {
        self.state.borrow().shared.borrow().document_url.clone()
    }
}

/// Outcome of starting an awaited evaluation (M111 §2.9):
/// `Settled` is the completion value (or a non-promise value
/// returned as-is); `Pending` holds the `__veyra_refs` id of a
/// promise that is still pending after the fast drain rounds —
/// the engine polls it with `poll_awaited` while ticking ALL
/// runtimes, so a promise that waits on ANOTHER realm's timer
/// can settle (a promise awaited in a sandbox that resolves
/// when a main-realm `setTimeout` fires — the WaitTask shape —
/// would starve forever under the old blocking await, which
/// only pumped the awaiting runtime's own tick).
pub enum AwaitedStart {
    Settled(JsValue),
    Pending(u64),
}

#[cfg(feature = "js")]
impl BoaRuntime {
    /// Create a runtime bound to `document` and install the Veyra
    /// bindings (`window`/`document`/`console`/timers/`location`).
    /// The `Context` is built with the URL-based
    /// `VeyraModuleLoader` (M10) — `Context::default()` would
    /// install Boa's path-based filesystem loader instead.
    pub fn new(document: &Document) -> Result<Self, JsError> {
        #[cfg(feature = "jit")]
        crate::register_jit_hook();
        let shared = Rc::new(RefCell::new(SharedDocState {
            document_root: document.root.clone(),
            document_url: document.url.clone(),
            ..SharedDocState::default()
        }));
        let state = Rc::new(RefCell::new(HostState::new(shared)));
        // M111 §2.9: this is the document realm — inline (`on*`)
        // handlers compile and run here, never in a sandbox.
        state.borrow_mut().is_document_realm = true;
        let module_loader = Rc::new(crate::loader::VeyraModuleLoader::new(state.clone()));
        let timezone = veyra_core::timezone::new_timezone_cell();
        let mut prof_t = std::time::Instant::now();
        let mut context = Context::builder()
            .module_loader(module_loader.clone())
            .host_hooks(Rc::new(crate::timezone::VeyraHostHooks::new(
                timezone.clone(),
                state.borrow().rejection_tracker.clone(),
            )))
            .build()
            .map_err(|e| boa_error_to_js(&e, None))?;
        crate::bindings::prof_install("boa-context-build", &mut prof_t);
        crate::bindings::install_globals(&mut context, &state)?;
        crate::bindings::prof_install("install-globals-total", &mut prof_t);
        Ok(BoaRuntime {
            context,
            module_loader,
            state,
            timezone,
            console_logs: Vec::new(),
            script_errors: Vec::new(),
        })
    }

    /// Create a sandbox runtime over an EXISTING shared document
    /// (M111): a fresh `Context` (its own global object) + its
    /// own module loader + a fresh per-realm `HostState` pointing
    /// at the same `SharedDocState`. The sandbox global is empty
    /// except the installed bindings — no page globals leak in.
    /// The caller installs the same engine hooks as
    /// `setup_js_for` (they are `Rc` closures over engine state,
    /// realm-independent).
    pub fn new_sandbox(shared: &Rc<RefCell<SharedDocState>>) -> Result<Self, JsError> {
        let state = Rc::new(RefCell::new(HostState::new(shared.clone())));
        let module_loader = Rc::new(crate::loader::VeyraModuleLoader::new(state.clone()));
        let timezone = veyra_core::timezone::new_timezone_cell();
        let mut prof_t = std::time::Instant::now();
        let mut context = Context::builder()
            .module_loader(module_loader.clone())
            .host_hooks(Rc::new(crate::timezone::VeyraHostHooks::new(
                timezone.clone(),
                state.borrow().rejection_tracker.clone(),
            )))
            .build()
            .map_err(|e| boa_error_to_js(&e, None))?;
        crate::bindings::prof_install("boa-context-build", &mut prof_t);
        crate::bindings::install_globals(&mut context, &state)?;
        crate::bindings::prof_install("install-globals-total", &mut prof_t);
        Ok(BoaRuntime {
            context,
            module_loader,
            state,
            timezone,
            console_logs: Vec::new(),
            script_errors: Vec::new(),
        })
    }

    /// Create a runtime with an empty document (for `js-eval`).
    pub fn new_empty() -> Result<Self, JsError> {
        Self::new(&Document::new())
    }

    /// Create a dedicated-worker runtime over an EXISTING shared
    /// document (M120): a fresh `Context` (its own global
    /// object) + its own module loader + a fresh per-realm
    /// `HostState` pointing at the same `SharedDocState` — the
    /// `new_sandbox` shape, but with the WORKER global scope
    /// (`install_worker_globals`) instead of the document
    /// globals: no `window` / `document` / `Element` / DOM at
    /// all, only `self` / `postMessage` / `onmessage` /
    /// `addEventListener("message")` / timers / `console` /
    /// `URL` / `Event` / `MessageEvent` / `crypto` /
    /// `navigator` (M172) / `Headers` (M172) / `close()`.
    /// The engine sets the worker id right after creation
    /// (`set_worker_id`) — until then this runtime's
    /// `worker_id` is `None` and its inbound queue is never
    /// polled. The caller installs NO engine hooks: a worker
    /// has no fetch / module / storage hook in Tier 1 (see
    /// `worker_bindings.rs` for the boundary).
    pub fn new_worker(shared: &Rc<RefCell<SharedDocState>>) -> Result<Self, JsError> {
        let state = Rc::new(RefCell::new(HostState::new(shared.clone())));
        // M173: the worker loader never consults the document's
        // import map (HTML §8.1.5.1 step 5 — a worker's import
        // map is empty); URL-like imports still resolve through
        // the shared fetch hook.
        let module_loader = Rc::new(crate::loader::VeyraModuleLoader::new_worker(state.clone()));
        let timezone = veyra_core::timezone::new_timezone_cell();
        let mut context = Context::builder()
            .module_loader(module_loader.clone())
            .host_hooks(Rc::new(crate::timezone::VeyraHostHooks::new(
                timezone.clone(),
                state.borrow().rejection_tracker.clone(),
            )))
            .build()
            .map_err(|e| boa_error_to_js(&e, None))?;
        crate::worker_bindings::install_worker_globals(&mut context, &state)?;
        Ok(BoaRuntime {
            context,
            module_loader,
            state,
            timezone,
            console_logs: Vec::new(),
            script_errors: Vec::new(),
        })
    }

    /// The engine-assigned worker id of this runtime (M120):
    /// `Some(id)` only for worker runtimes, `None` otherwise.
    /// (The getter / setter live in the shared impl above, next
    /// to the other `take_*` drains, so the stub build shares
    /// them; only the Context-touching methods live here.)

    /// Bind a created engine worker back to its page-side
    /// `Worker` object (M120): look up `__worker_<host_ref>`
    /// in this runtime's refs and store the engine worker id
    /// in its state, so `postMessage` / `terminate()` address
    /// the live worker. No-op when the object is gone (the
    /// page dropped its only reference before the drain).
    pub fn bind_worker(&mut self, host_ref: u64, worker_id: u64) {
        crate::worker_bindings::bind_worker(&mut self.context, &self.state, host_ref, worker_id);
        self.drain_staging();
    }

    /// Does this runtime hold the page-side `Worker` object
    /// `__worker_<host_ref>` (M120)? The engine probes each
    /// runtime of a tab with this to find which realm owns a
    /// `Worker` (a `Worker` can be constructed in ANY realm
    /// of the tab, but its `WorkerAction` carries no realm).
    pub fn has_worker_object(&mut self, host_ref: u64) -> bool {
        crate::worker_bindings::has_worker_object(&mut self.context, &self.state, host_ref)
    }

    /// Drop the still-pending `Create` action for a
    /// page-side `Worker` object (M120): a `terminate()`
    /// before the drain ever ran, so the worker never starts
    /// (no realm, no events). Called by the engine when a
    /// `TerminateHost` action names a `host_ref` with no live
    /// worker.
    pub fn drop_pending_worker_create(&self, host_ref: u64) {
        self.state
            .borrow()
            .shared
            .borrow()
            .worker_actions
            .borrow_mut()
            .retain(|a| !matches!(a, WorkerAction::Create { host_ref: r, .. } if *r == host_ref));
    }

    /// Fail a `Worker` object whose script could not be loaded
    /// (M120): look up `__worker_<host_ref>` and dispatch an
    /// `error` event at it (the script-load failure is an
    /// `error` event on the `Worker`, not a page error — the
    /// worker never started, so there is no realm to report
    /// from). No-op when the object is gone.
    pub fn fail_worker(&mut self, host_ref: u64, message: &str) {
        crate::worker_bindings::fail_worker(&mut self.context, &self.state, host_ref, message);
        self.drain_staging();
    }

    /// Dispatch one worker→page `postMessage` payload at the
    /// page's `Worker` object (M120): look up
    /// `__worker_<host_ref>`, parse the JSON payload, and fire
    /// a `message` event carrying it as `event.data`. The
    /// payload was JSON-stringified on the worker side, so the
    /// parse cannot fail for engine-produced payloads; a
    /// malformed payload is dropped rather than throwing into
    /// the page. No-op when the object is gone.
    pub fn dispatch_worker_message(&mut self, host_ref: u64, value: &crate::indexed_db::IdbValue) {
        crate::worker_bindings::dispatch_worker_message(
            &mut self.context,
            &self.state,
            host_ref,
            value,
        );
        self.drain_staging();
    }

    /// Invoke the worker scope's `onerror` handler for one
    /// newly recorded worker error (M120): the engine diffs
    /// this runtime's `script_errors()` after each tick /
    /// evaluate and calls this per new error, with the error
    /// message as the first argument (the remaining `onerror`
    /// arguments are `undefined` in Tier 1 — no source /
    /// line / column is tracked). A throwing handler records
    /// a script error and never stops the others; no handler
    /// installed is a silent no-op.
    /// Dispatch a worker runtime error at the parent realm's
    /// `Worker` object as an `ErrorEvent` (M221).
    pub fn dispatch_worker_error(
        &mut self,
        host_ref: u64,
        message: &str,
        filename: &str,
        lineno: u32,
        colno: u32,
    ) {
        crate::worker_bindings::dispatch_worker_error(
            &mut self.context,
            &self.state,
            host_ref,
            message,
            filename,
            lineno,
            colno,
        );
        self.drain_staging();
    }

    pub fn call_worker_onerror(&mut self, message: &str) {
        crate::worker_bindings::call_worker_onerror(&mut self.context, &self.state, message);
        self.drain_staging();
    }

    /// M128: report an uncaught page-script error as a window
    /// `error` event (WHATWG HTML §8.1.4.6 "report an exception"):
    /// calls `window.onerror(message, source, lineno, colno,
    /// error)` with five arguments and fires `error` listeners.
    /// `thrown` is the thrown JS value when one exists (the
    /// classic arm's `eval_with_thrown`, the module arm's
    /// rejection reason), else `None` → the 5th argument is
    /// `undefined`. A host `Object` id is resolved synchronously
    /// via `host_to_boa` (the `__veyra_refs` handle
    /// `boa_to_host` wrote); a stale id degrades to `undefined`
    /// rather than erroring. The error was already recorded in
    /// `script_errors` by the eval path before this runs, so
    /// automation `pageerror` / `exceptionDetails` (M96) are
    /// unaffected by anything the handler returns. Called ONLY
    /// from the executor's page-script arms — never from driver
    /// evaluates (Chrome does not fire `window.onerror` for
    /// DevTools evaluate errors).
    pub fn report_window_error(&mut self, err: &JsError, thrown: Option<JsValue>) {
        let thrown_boa = thrown
            .as_ref()
            .and_then(|v| self.host_to_boa(v).ok());
        crate::events::call_window_onerror(&mut self.context, &self.state, err, thrown_boa);
        self.drain_staging();
    }

    /// M96: a throw is recorded in `script_errors` as well as
    /// returned — the drivers surface it via the actor's
    /// per-command diff. (Before M96 the throw was
    /// return-only, so `script.evaluate` throws were invisible
    /// to both drivers.) The executor's classic-script arm
    /// relies on this recording and must not record the same
    /// error a second time.
    pub fn eval(&mut self, source: &str, filename: &str) -> Result<JsValue, JsError> {
        self.eval_with_thrown(source, filename).0
    }

    /// M202: automation evaluate (`<devtools>` filename is
    /// only ever passed by engine evaluate entry points)
    /// runs with CSP-eval privilege, mirroring Chrome's
    /// utility world; page scripts keep the stub.
    fn privileged<T>(&mut self, filename: &str, f: impl FnOnce(&mut Self) -> T) -> T {
        let on = filename == "<devtools>";
        if on { self.set_privileged_eval(true); }
        let out = f(self);
        if on { self.set_privileged_eval(false); }
        out
    }

    pub fn eval_with_thrown(
        &mut self,
        source: &str,
        filename: &str,
    ) -> (Result<JsValue, JsError>, Option<JsValue>) {
        self.privileged(filename, |rt| rt.eval_with_thrown_inner(source, filename))
    }

    pub fn eval_awaited(
        &mut self,
        source: &str,
        filename: &str,
        wait: Option<Duration>,
    ) -> Result<JsValue, JsError> {
        self.privileged(filename, |rt| rt.eval_awaited_inner(source, filename, wait))
    }

    pub fn eval_awaited_start(
        &mut self,
        source: &str,
        filename: &str,
    ) -> Result<AwaitedStart, JsError> {
        self.privileged(filename, |rt| rt.eval_awaited_start_inner(source, filename))
    }

    pub fn poll_awaited(
        &mut self,
        ref_id: u64,
        filename: &str,
    ) -> Option<Result<JsValue, JsError>> {
        self.privileged(filename, |rt| rt.poll_awaited_inner(ref_id, filename))
    }

    /// `eval`, also returning the value that was thrown (M128).
    /// Boa's `JsError` wraps the thrown value as Opaque
    /// (`as_opaque()`); a native engine error (`TypeError` from
    /// `null.x`) has no thrown JS object, so the second element
    /// is `None` and the caller reports the 5th `window.onerror`
    /// argument as `undefined` — never a fabricated Error object.
    /// The value travels as a host `JsValue`: an object becomes
    /// an opaque `Object` id via the EXISTING `boa_to_host`
    /// `__veyra_refs` handle mechanism (the same one every driver
    /// evaluate uses — not a new retention mechanism), and
    /// `report_window_error` resolves it synchronously back to
    /// the same Boa object in the same call stack.
    fn eval_with_thrown_inner(
        &mut self,
        source: &str,
        filename: &str,
    ) -> (Result<JsValue, JsError>, Option<JsValue>) {
        let result = self.context.eval(
            Source::from_bytes(source).with_path(std::path::Path::new(filename)),
        );
        let outcome = match result {
            Ok(value) => (Ok(self.boa_to_host(value)), None),
            Err(err) => {
                let thrown = err.as_opaque().cloned().map(|v| self.boa_to_host(v));
                let js_err = boa_error_to_js(&err, Some(filename));
                self.state.borrow_mut().errors_staging.push(js_err.clone());
                (Err(js_err), thrown)
            }
        };
        self.drain_staging();
        outcome
    }

    /// `eval`, plus promise settlement (CDP `Runtime.evaluate`
    /// with `awaitPromise: true`, M21). A non-promise completion
    /// value is returned as-is. A promise is drained (microtask
    /// jobs only) until it settles; fulfillment returns the
    /// settled value, rejection returns the reason as a `JsError`.
    /// A promise that waits on a timer or a fetch cannot settle
    /// during evaluate — no tick runs here — and after a bounded
    /// number of drain rounds it errors honestly instead of
    /// hanging: the engine is synchronous and Boa 0.22 has no
    /// interrupt/fuel.
    fn eval_awaited_inner(
        &mut self,
        source: &str,
        filename: &str,
        wait: Option<Duration>,
    ) -> Result<JsValue, JsError> {
        let result = self.context.eval(
            Source::from_bytes(source).with_path(std::path::Path::new(filename)),
        );
        let outcome = match result {
            Ok(value) => {
                if !value.is_promise() {
                    Ok(self.boa_to_host(value))
                } else {
                    let promise = value
                        .as_promise()
                        .expect("is_promise() checked immediately above");
                    self.await_promise_value(promise, filename, wait)
                }
            }
            Err(err) => {
                // M96: recorded like `eval` (see there).
                let js_err = boa_error_to_js(&err, Some(filename));
                self.state.borrow_mut().errors_staging.push(js_err.clone());
                Err(js_err)
            }
        };
        self.drain_staging();
        outcome
    }

    /// Drain microtask jobs until `promise` settles (at most 10
    /// rounds — one `drain_jobs` runs the whole job queue, so a
    /// microtask-only chain settles in one round; the loop is
    /// belt-and-braces for jobs queued by host hooks during
    /// draining), returning the settled value or the rejection
    /// reason as a `JsError`. Shared by `eval_awaited` and
    /// `call_function_on`. A promise that waits on a timer or a
    /// fetch cannot settle here — no tick runs — and after the
    /// bounded rounds it errors honestly instead of hanging:
    /// the engine is synchronous and Boa 0.22 has no
    /// interrupt/fuel.
    /// Drain microtask jobs until `promise` settles (at most 10
    /// rounds), then return the settled value. Each round ALSO
    /// pumps `tick` (M35) — without it, a promise that waits on
    /// a tick-driven callback can never settle inside one
    /// evaluate, and Playwright's stability await deadlocks:
    ///
    /// - The driver awaits `_checkElementIsStable` inside ONE
    ///   `Runtime.callFunctionOn` (`awaitPromise: true`), and
    ///   the stability promise resolves only when a
    ///   `requestAnimationFrame` callback fires.
    /// - `tick` only runs in the actor loop between commands
    ///   (M32), never during a command — so 10 bare drains
    ///   always errored with "promise did not settle" (proven
    ///   pre-M35 with a `setTimeout` promise probe: the same
    ///   error, while poll-style observation of the timer
    ///   worked).
    /// - Retrying does not help: every retry creates a FRESH
    ///   stability promise, while the callbacks that fire
    ///   during the retry wait fulfill the previous attempt's
    ///   (already dead) promise.
    ///
    /// Pumping `tick` here changes no cadence and adds no
    /// thread: it is the same `tick` the actor loop runs, just
    /// also while blocked waiting for a promise. A callback
    /// with no delay (`requestAnimationFrame`, an already-due
    /// timer) fires within 1–2 rounds; a promise waiting on a
    /// FUTURE timer or a fetch still errors after 10 rounds
    /// (no real-time waiting in this loop), so the documented
    /// "never settles" contract for those is preserved — UNLESS
    /// the caller passes `wait: Some(bound)` (M105, BiDi
    /// only): then, after the 10 fast rounds, the loop sleeps
    /// in ~5 ms slices, re-reading `Instant::now()` every
    /// slice (a single captured `now` would never advance the
    /// timers) and pumping `drain_jobs` + `tick` until the
    /// promise settles or the bound elapses. The actor thread
    /// IS blocked during the wait — inherent (the command is
    /// synchronous on the EngineActor thread; nothing else runs
    /// on it during a command anyway). After the bound the
    /// error is the SAME honest string as the fast path, so
    /// both dispatchers keep mapping it to a host error.
    fn await_promise_value(
        &mut self,
        promise: JsPromise,
        filename: &str,
        wait: Option<Duration>,
    ) -> Result<JsValue, JsError> {
        if let Some(settled) = self.await_promise_fast(&promise, filename) {
            return settled;
        }
        if let Some(bound) = wait {
            let deadline = Instant::now() + bound;
            while matches!(promise.state(), PromiseState::Pending) {
                if Instant::now() >= deadline {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
                let _ = self.drain_jobs();
                let _ = self.tick(Instant::now());
            }
            if let Some(settled) = self.settle_if_done(&promise, filename) {
                return settled;
            }
        }
        Err(JsError::new(
            "promise did not settle after draining jobs",
        )
        .with_filename(filename))
    }

    /// The fast rounds of `await_promise_value`, shared with the
    /// split await API (M111 §2.9): up to 10 rounds of
    /// `drain_jobs` + `tick` (the M35 pump). Returns
    /// `Some(settled)` when the promise settled during the rounds,
    /// `None` while it is still pending.
    fn await_promise_fast(
        &mut self,
        promise: &JsPromise,
        filename: &str,
    ) -> Option<Result<JsValue, JsError>> {
        // M208: while an async fetch/XHR is in flight the
        // promise has real work behind it — keep pumping
        // (1 ms naps, ~10 s bound) instead of fast-erroring.
        // A promise pending with nothing in flight keeps the
        // old 10-round fast path exactly.
        for round in 0..10_000 {
            if !matches!(promise.state(), PromiseState::Pending) {
                break;
            }
            if round >= 10 && self.state.borrow().pending_async.is_empty() {
                break;
            }
            let _ = self.drain_jobs();
            let _ = self.tick(Instant::now());
            if round >= 10 {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        self.settle_if_done(promise, filename)
    }

    /// Read a promise's settlement, if it has one: fulfillment
    /// converts to a host value, rejection becomes a `JsError`
    /// recorded like `eval` (M96). `None` while pending.
    fn settle_if_done(
        &mut self,
        promise: &JsPromise,
        filename: &str,
    ) -> Option<Result<JsValue, JsError>> {
        match promise.state() {
            PromiseState::Fulfilled(v) => Some(Ok(self.boa_to_host(v))),
            PromiseState::Rejected(reason) => {
                let message = match reason.to_string(&mut self.context) {
                    Ok(s) => s.to_std_string_lossy(),
                    Err(_) => format!("{reason:?}"),
                };
                // M139: a rejection is a JS throw — recorded like
                // `eval`. (A promise that never settles is a host
                // error, not recorded.) The reason's `.stack`
                // carries the throw site when the reason is an
                // Error (see `reason_position`) — before M139
                // this site dropped it and always reported (0,0).
                let (line, column) = self.reason_position(&reason);
                let mut js_err = JsError::new(message).with_filename(filename);
                js_err.line = line;
                js_err.column = column;
                self.state.borrow_mut().errors_staging.push(js_err.clone());
                Some(Err(js_err))
            }
            PromiseState::Pending => None,
        }
    }

    /// Store a still-pending promise in `__veyra_refs` (M111 §2.9)
    /// so the engine can poll it across ticks. Returns the ref id
    /// (the `Pending` half of `AwaitedStart`).
    fn store_pending_promise(&mut self, promise: JsPromise) -> u64 {
        let id = crate::bindings::next_ref_id(&self.state);
        crate::bindings::store_in_refs(
            &self.state,
            &format!("__promise_{id}"),
            BoaValue::from(promise),
            &mut self.context,
        );
        id
    }

    /// Start an awaited evaluation (M111 §2.9): evaluate the
    /// source; a non-promise completion value returns as-is, a
    /// promise runs the fast rounds and comes back `Pending(id)`
    /// when still unsettled (the engine polls it while ticking ALL
    /// runtimes). A throw is recorded like `eval` (M96).
    fn eval_awaited_start_inner(
        &mut self,
        source: &str,
        filename: &str,
    ) -> Result<AwaitedStart, JsError> {
        let result = self.context.eval(
            Source::from_bytes(source).with_path(std::path::Path::new(filename)),
        );
        let outcome = match result {
            Ok(value) => {
                if !value.is_promise() {
                    Ok(AwaitedStart::Settled(self.boa_to_host(value)))
                } else {
                    let promise = value
                        .as_promise()
                        .expect("is_promise() checked immediately above");
                    match self.await_promise_fast(&promise, filename) {
                        Some(settled) => settled.map(AwaitedStart::Settled),
                        None => Ok(AwaitedStart::Pending(self.store_pending_promise(promise))),
                    }
                }
            }
            Err(err) => {
                // M96: recorded like `eval` (see there).
                let js_err = boa_error_to_js(&err, Some(filename));
                self.state.borrow_mut().errors_staging.push(js_err.clone());
                Err(js_err)
            }
        };
        self.drain_staging();
        outcome
    }

    /// Poll a pending awaited promise (M111 §2.9): drain microtask
    /// jobs once (the engine's loop already ticked every runtime,
    /// so no `tick` here) and report the settlement, or `None`
    /// while pending. A settled promise is dropped from
    /// `__veyra_refs`. A missing handle (cancelled, or never
    /// stored) reports the honest "did not settle" error instead
    /// of spinning forever.
    fn poll_awaited_inner(
        &mut self,
        ref_id: u64,
        filename: &str,
    ) -> Option<Result<JsValue, JsError>> {
        let _ = self.drain_jobs();
        let gone = || {
            Some(Err(JsError::new("awaited promise handle is gone").with_filename(filename)))
        };
        let Some(value) = crate::bindings::get_from_refs(
            &self.state,
            &format!("__promise_{ref_id}"),
            &mut self.context,
        ) else {
            return gone();
        };
        let Some(promise) = value.as_promise() else {
            return gone();
        };
        if matches!(promise.state(), PromiseState::Pending) {
            return None;
        }
        crate::bindings::delete_from_refs(
            &self.state,
            &format!("__promise_{ref_id}"),
            &mut self.context,
        );
        self.settle_if_done(&promise, filename)
    }

    /// Drop a pending awaited promise without polling it (M111
    /// §2.9): the engine calls this when the wait bound elapses.
    pub fn cancel_awaited(&mut self, ref_id: u64) {
        crate::bindings::delete_from_refs(
            &self.state,
            &format!("__promise_{ref_id}"),
            &mut self.context,
        );
    }

    /// `callFunctionOn`: evaluate `function_source` as an
    /// expression (parenthesized, so a bare `function ...`
    /// declaration parses as a function expression), resolve
    /// `this` and the arguments, and call it. A non-callable
    /// completion value is a host error, not a panic. A stale
    /// object id errors with Chrome's message ("Could not find
    /// object with given id"). With `await_promise` a promise
    /// result is drained like `eval_awaited`. The function
    /// source and any JSON argument are evaluated in the page's
    /// context (filename `"<devtools>"`); a throw inside the
    /// called function surfaces as its `JsError`, exactly like
    /// `eval`.
    pub fn call_function_on(
        &mut self,
        function_source: &str,
        this_object: Option<JsObjectId>,
        args: &[CallArgument],
        await_promise: bool,
        wait: Option<Duration>,
    ) -> Result<JsValue, JsError> {
        self.privileged("<devtools>", |rt| {
            rt.call_function_on_priv_inner(
                function_source, this_object, args, await_promise, wait)
        })
    }

    pub fn call_function_on_start(
        &mut self,
        function_source: &str,
        this_object: Option<JsObjectId>,
        args: &[CallArgument],
        await_promise: bool,
    ) -> Result<AwaitedStart, JsError> {
        self.privileged("<devtools>", |rt| {
            rt.call_function_on_start_inner(
                function_source, this_object, args, await_promise)
        })
    }

    fn call_function_on_priv_inner(
        &mut self,
        function_source: &str,
        this_object: Option<JsObjectId>,
        args: &[CallArgument],
        await_promise: bool,
        wait: Option<Duration>,
    ) -> Result<JsValue, JsError> {
        const FILENAME: &str = "<devtools>";
        let outcome = self.call_function_on_inner(
            function_source,
            this_object,
            args,
            await_promise,
            wait,
            FILENAME,
            false,
        );
        self.drain_staging();
        match outcome {
            Ok(AwaitedStart::Settled(v)) => Ok(v),
            // Unreachable in blocking mode: the inner runs the
            // full wait loop there. Defensive, never silent.
            Ok(AwaitedStart::Pending(_)) => Err(JsError::new(
                "promise did not settle after draining jobs",
            )
            .with_filename(FILENAME)),
            Err(e) => Err(e),
        }
    }

    /// Start an awaited `callFunctionOn` (M111 §2.9): the
    /// `eval_awaited_start` twin — a still-pending promise comes
    /// back as `Pending(id)` for the engine to poll while ticking
    /// ALL runtimes, instead of blocking on this runtime's tick
    /// alone.
    fn call_function_on_start_inner(
        &mut self,
        function_source: &str,
        this_object: Option<JsObjectId>,
        args: &[CallArgument],
        await_promise: bool,
    ) -> Result<AwaitedStart, JsError> {
        const FILENAME: &str = "<devtools>";
        let outcome = self.call_function_on_inner(
            function_source,
            this_object,
            args,
            await_promise,
            None,
            FILENAME,
            true,
        );
        self.drain_staging();
        outcome
    }

    /// M108: call a host value if it is callable, otherwise do
    /// nothing. The BiDi preload-script contract (WD §7.6.2
    /// steps 11-18, "run WebDriver BiDi preload scripts"):
    /// evaluate the declaration as a classic script, and if the
    /// completion value is callable, call it with `this` =
    /// undefined and no arguments. A non-callable completion
    /// value is NOT an error here — unlike the WD's
    /// parenthesized function-body evaluation (step 14 reports a
    /// TypeError), Veyra evaluates the declaration WITHOUT
    /// parens so bare statements keep working (the M96 raw-gate
    /// shape `throw new Error('init-boom')` would be a syntax
    /// error inside parens), and under that model a
    /// non-callable completion value is the normal outcome of a
    /// bare statement (`window.__x = 1;` completes with `1`).
    /// A throw from the call is recorded exactly once, like
    /// `eval` (M96): the caller must not record it again.
    pub fn call_value_if_callable(
        &mut self,
        value: JsValue,
        filename: &str,
    ) -> Result<(), JsError> {
        let boa = match self.host_to_boa(&value) {
            Ok(v) => v,
            Err(err) => {
                // A host value that no longer resolves (the
                // runtime was recreated mid-run) is an error, not
                // a silent skip — recorded like `eval`.
                self.state.borrow_mut().errors_staging.push(err.clone());
                self.drain_staging();
                return Err(err);
            }
        };
        let Some(callable) = boa.as_callable() else {
            return Ok(());
        };
        match callable.call(&BoaValue::undefined(), &[], &mut self.context) {
            Ok(_) => Ok(()),
            Err(err) => {
                // M96: the invocation throw is recorded (see `eval`).
                let js_err = boa_error_to_js(&err, Some(filename));
                self.state.borrow_mut().errors_staging.push(js_err.clone());
                self.drain_staging();
                Err(js_err)
            }
        }
    }

    fn call_function_on_inner(
        &mut self,
        function_source: &str,
        this_object: Option<JsObjectId>,
        args: &[CallArgument],
        await_promise: bool,
        wait: Option<Duration>,
        filename: &str,
        start_only: bool,
    ) -> Result<AwaitedStart, JsError> {
        let wrapped = format!("({function_source})");
        let function = match self.context.eval(
            Source::from_bytes(wrapped.as_str())
                .with_path(std::path::Path::new(filename)),
        ) {
            Ok(f) => f,
            Err(e) => {
                // M96: a syntax error in the driver-supplied
                // declaration is a JS error (the dispatchers map
                // it to `exceptionDetails`, not a host error),
                // so it is recorded like `eval`.
                let js_err = boa_error_to_js(&e, Some(filename));
                self.state.borrow_mut().errors_staging.push(js_err.clone());
                return Err(js_err);
            }
        };
        let callable = match function.as_callable() {
            Some(f) => f,
            None => {
                return Err(JsError::new(
                    "functionDeclaration did not evaluate to a function",
                )
                .with_filename(filename));
            }
        };
        let this = match this_object {
            Some(id) => self.resolve_object(id)?,
            None => BoaValue::undefined(),
        };
        let mut boa_args = Vec::with_capacity(args.len());
        for arg in args {
            let value = match arg {
                CallArgument::Value(v) => self.host_to_boa(v)?,
                CallArgument::ObjectId(id) => self.resolve_object(*id)?,
                CallArgument::NodeSharedId(id) => {
                    return Err(JsError::new(format!(
                        "node sharedId {id:?} must be resolved by the engine before calling into the runtime"
                    )));
                }
                CallArgument::Json(text) => {
                    let wrapped = format!("({text})");
                    match self.context.eval(
                        Source::from_bytes(wrapped.as_str())
                            .with_path(std::path::Path::new(filename)),
                    ) {
                        Ok(v) => v,
                        Err(e) => {
                            // M96: recorded like the
                            // function-source eval above.
                            let js_err = boa_error_to_js(&e, Some(filename));
                            self.state.borrow_mut().errors_staging.push(js_err.clone());
                            return Err(js_err);
                        }
                    }
                }
            };
            boa_args.push(value);
        }
        let result = callable.call(&this, &boa_args, &mut self.context);
        match result {
            Ok(value) => {
                if await_promise && value.is_promise() {
                    let promise = value
                        .as_promise()
                        .expect("is_promise() checked immediately above");
                    if start_only {
                        match self.await_promise_fast(&promise, filename) {
                            Some(settled) => settled.map(AwaitedStart::Settled),
                            None => {
                                Ok(AwaitedStart::Pending(self.store_pending_promise(promise)))
                            }
                        }
                    } else {
                        self.await_promise_value(promise, filename, wait)
                            .map(AwaitedStart::Settled)
                    }
                } else {
                    Ok(AwaitedStart::Settled(self.boa_to_host(value)))
                }
            }
            Err(err) => {
                // M96: the invocation throw is recorded (see `eval`).
                let js_err = boa_error_to_js(&err, Some(filename));
                self.state.borrow_mut().errors_staging.push(js_err.clone());
                Err(js_err)
            }
        }
    }

    /// Serialize a JS object (by its `__veyra_refs` id) to a JSON
    /// value, for BiDi `script.evaluate` / `script.callFunction`
    /// results (M23). Returns `None` when the value is not
    /// JSON-shaped — see `serialize_value` — and the caller falls
    /// back to the handle-only RemoteValue (the M22 behaviour).
    /// `max_depth` is the client's `maxObjectDepth` (`u32::MAX` =
    /// absent = unbounded per the BiDi spec, capped here at
    /// `SERIALIZE_MAX_DEPTH`); 0 serializes nothing, not even the
    /// root object.
    pub fn serialize_object(
        &mut self,
        id: JsObjectId,
        max_depth: u32,
    ) -> Option<SerializedValue> {
        let value = self.resolve_object(id).ok()?;
        let mut budget = SERIALIZE_MAX_NODES;
        self.serialize_value(&value, max_depth.min(SERIALIZE_MAX_DEPTH), &mut budget)
    }

    /// One node of the serialization walk (M214 typed tree).
    /// Primitives map directly (`undefined` and non-finite
    /// numbers become `null`, exactly like `JSON.stringify`;
    /// BigInt keeps its decimal string); symbols, functions,
    /// and any object that is not an array or a plain object
    /// fail the whole walk (`None`).
    fn serialize_value(
        &mut self,
        value: &BoaValue,
        depth: u32,
        budget: &mut usize,
    ) -> Option<SerializedValue> {
        if *budget == 0 {
            return None;
        }
        *budget -= 1;
        if value.is_undefined() || value.is_null() {
            return Some(SerializedValue::Null);
        }
        if let Some(b) = value.as_boolean() {
            return Some(SerializedValue::Bool(b));
        }
        if let Some(n) = value.as_number() {
            return Some(if n.is_finite() {
                SerializedValue::Number(n)
            } else {
                SerializedValue::Null
            });
        }
        if let Some(s) = value.as_string() {
            return Some(SerializedValue::String(s.to_std_string_lossy()));
        }
        if let Some(big) = value.as_bigint() {
            return Some(SerializedValue::BigInt(big.to_string()));
        }
        let obj = value.as_object()?;
        if depth == 0 {
            return None;
        }
        self.serialize_object_value(&obj, depth, budget)
    }

    /// Arrays and plain objects only. A plain object is one whose
    /// prototype is the realm's `Object.prototype` (or null, for
    /// `Object.create(null)`): dates, RegExps, Maps/Sets, Errors,
    /// and Veyra's own DOM wrappers all have other prototypes and
    /// fail the walk instead of serializing as a misleading `{}`.
    /// All own string keys are included (enumerability is NOT
    /// filtered — Boa 0.22 exposes no public descriptor query;
    /// for object literals this matches `JSON.stringify` exactly).
    /// A getter that throws fails the whole walk (`None`).
    fn serialize_object_value(
        &mut self,
        obj: &JsObject,
        depth: u32,
        budget: &mut usize,
    ) -> Option<SerializedValue> {
        if obj.is_callable() {
            return None;
        }
        // M58: a `DOMRect` / `DOMRectReadOnly` instance
        // serializes as its `toJSON()` shape — the eight
        // numbers. Its prototype is `DOMRect.prototype`, not
        // `Object.prototype`, so without this branch the walk
        // below would fail and `Runtime.evaluate` with
        // `returnByValue` would read a rect as `undefined`
        // (which is what broke frozen `cdp-raf-rect.mjs`).
        // Chrome serializes DOMRect by value the same way.
        if let Some(data) = obj.downcast_ref::<crate::domrect::DomRectData>() {
            let state = data.state.clone();
            let num = |v: f64| -> SerializedValue {
                if v.is_finite() {
                    SerializedValue::Number(v)
                } else {
                    SerializedValue::Null
                }
            };
            let x = state.x.get();
            let y = state.y.get();
            let width = state.width.get();
            let height = state.height.get();
            return Some(SerializedValue::Object(vec![
                ("x".to_string(), num(x)),
                ("y".to_string(), num(y)),
                ("width".to_string(), num(width)),
                ("height".to_string(), num(height)),
                ("top".to_string(), num(y)),
                ("right".to_string(), num(x + width)),
                ("bottom".to_string(), num(y + height)),
                ("left".to_string(), num(x)),
            ]));
        }
        if obj.is_array() {
            let array = JsArray::from_object(obj.clone()).ok()?;
            let len = array.length(&mut self.context).ok()?;
            let mut items = Vec::with_capacity(len.min(1024) as usize);
            for i in 0..len {
                // The node budget bounds this loop: a sparse
                // 4-billion-length array aborts at 100k nodes
                // instead of walking holes forever.
                let item = obj.get(i as u32, &mut self.context).ok()?;
                items.push(self.serialize_value(&item, depth - 1, budget)?);
            }
            return Some(SerializedValue::Array(items));
        }
        let object_proto = self
            .context
            .intrinsics()
            .constructors()
            .object()
            .prototype();
        match obj.prototype() {
            Some(p) if p != object_proto => return None,
            _ => {}
        }
        let keys = obj.own_property_keys(&mut self.context).ok()?;
        let mut pairs: Vec<(String, SerializedValue)> = Vec::new();
        for key in keys {
            let name = match &key {
                PropertyKey::String(s) => s.to_std_string_lossy(),
                // Canonical numeric keys ("0", "1") arrive as
                // Index keys; JSON names them by their decimal.
                PropertyKey::Index(i) => i.get().to_string(),
                // Symbol keys: skipped, like `JSON.stringify`.
                PropertyKey::Symbol(_) => continue,
            };
            let item = obj.get(key, &mut self.context).ok()?;
            let value = self.serialize_value(&item, depth - 1, budget)?;
            // Duplicate names cannot occur (own keys are
            // unique); keep insertion order for BiDi pairs.
            pairs.push((name, value));
        }
        Some(SerializedValue::Object(pairs))
    }

    /// Resolve a live-object handle back to its stored Boa value
    /// (`__obj_{id}` in `__veyra_refs`, written by
    /// `boa_to_host`). A missing id — the runtime was recreated
    /// by a navigation, or the id was never issued — is Chrome's
    /// error, not a panic and not a fabricated value.
    fn resolve_object(&mut self, id: JsObjectId) -> Result<BoaValue, JsError> {
        // `get_from_refs` returns `Some(undefined)` for a missing
        // key: Boa's `JsObject::get` yields `Ok(undefined)` instead
        // of an error, so "present" must mean "not undefined".
        // Stored refs are always objects (only `boa_to_host`
        // writes `__obj_*` keys), so this cannot misfire on a
        // real handle.
        match crate::bindings::get_from_refs(
            &self.state,
            &format!("__obj_{id}"),
            &mut self.context,
        ) {
            Some(value) if !value.is_undefined() => Ok(value),
            _ => Err(JsError::new("Could not find object with given id")),
        }
    }

    /// A host value back to a Boa value. Objects pass through
    /// their handle (resolved via `resolve_object`); anything
    /// else maps directly.
    fn host_to_boa(&mut self, value: &JsValue) -> Result<BoaValue, JsError> {
        match value {
            JsValue::Undefined => Ok(BoaValue::undefined()),
            JsValue::Null => Ok(BoaValue::null()),
            JsValue::Bool(b) => Ok(BoaValue::from(*b)),
            JsValue::Number(n) => Ok(BoaValue::from(*n)),
            JsValue::String(s) => Ok(BoaValue::from(JsString::from(s.as_str()))),
            JsValue::BigInt(s) => {
                // Parse through Boa's own BigInt constructor so
                // the decimal round-trips exactly.
                let ctor = self
                    .context
                    .global_object()
                    .get(JsString::from("BigInt"), &mut self.context)
                    .map_err(|e| JsError::new(e.to_string()))?;
                let f = ctor
                    .as_object()
                    .ok_or_else(|| JsError::new("BigInt constructor missing"))?;
                f.call(
                    &BoaValue::undefined(),
                    &[BoaValue::from(JsString::from(s.as_str()))],
                    &mut self.context,
                )
                .map_err(|e| JsError::new(e.to_string()))
            }
            JsValue::Object(id) => self.resolve_object(*id),
        }
    }

    /// Whether the live object behind `id` is a DOM node wrapper
    /// (CDP `subtype: "node"`, M27). A stale id is not a node.
    pub fn is_node_object(&mut self, id: JsObjectId) -> bool {
        self.resolve_object(id)
            .map(|v| Self::value_is_node(&v))
            .unwrap_or(false)
    }

    /// True when a `__veyra_refs` entry exists for `id` (M53:
    /// `script.disown` by handle — a known non-node handle is a
    /// mapping-only no-op, an unknown id is `no such handle`).
    pub fn object_exists(&mut self, id: JsObjectId) -> bool {
        self.resolve_object(id).is_ok()
    }

    /// Resolve a `__obj_*` handle to the DOM node it wraps (CDP
    /// DOM domain, M27). Errors when the id is stale or the
    /// object is not a node wrapper.
    pub fn node_for_object_id(&mut self, id: JsObjectId) -> Result<NodeRef, JsError> {
        let value = self.resolve_object(id)?;
        let Some(obj) = value.as_object() else {
            return Err(JsError::new(format!("object {id} is not a DOM node")));
        };
        let Some(data) = obj.downcast_ref::<crate::bindings::NodeData>() else {
            return Err(JsError::new(format!("object {id} is not a DOM node")));
        };
        Ok(data.node.clone())
    }

    /// Get a CDP object id for a DOM node: `wrap_node` (the
    /// wrapper itself is still identity-stable via the wrapper
    /// cache — ONE wrapper per node), then mint a FRESH id via
    /// `next_ref_id` and store the SAME wrapper under
    /// `__obj_{fresh}` (the `boa_to_host` pattern, M34). Every
    /// resolve gets its OWN id, so releasing one handle never
    /// kills another handle to the same node — Chrome mints
    /// fresh per resolve too. The wrapper cache (`__node_{id}`)
    /// is untouched: wrapper identity must survive a release
    /// (see `release_object`).
    pub fn object_id_for_node(&mut self, node: &NodeRef) -> Result<JsObjectId, JsError> {
        let obj = crate::bindings::wrap_node(node, &mut self.context, &self.state);
        let id = {
            let borrowed = self.state.borrow();
            let mut shared = borrowed.shared.borrow_mut();
            let id = shared.next_ref_id;
            shared.next_ref_id += 1;
            id
        };
        crate::bindings::store_in_refs(
            &self.state,
            &format!("__obj_{id}"),
            BoaValue::from(obj),
            &mut self.context,
        );
        Ok(id)
    }

    /// The enumerable string keys of `obj`, as decided by the JS
    /// engine itself (`Object.keys`, M31). `Object.keys` does NOT
    /// invoke getters and needs no descriptor query — Boa 0.22
    /// exposes none publicly (`__get_own_property__` is
    /// `pub(crate)`). The call goes through the realm's
    /// INTRINSIC `Object` constructor (not `globalThis.Object`,
    /// which page code could shadow) and is a plain native
    /// function call, not an `eval`. A throw (e.g. a Proxy
    /// `ownKeys` trap) fails the whole call — never a silent
    /// fallback to "everything enumerable", which would be a lie.
    fn enumerable_keys(
        &mut self,
        obj: &JsObject,
    ) -> Result<std::collections::HashSet<String>, JsError> {
        let object_ctor = self
            .context
            .intrinsics()
            .constructors()
            .object()
            .constructor();
        let keys_fn = object_ctor
            .get(JsString::from("keys"), &mut self.context)
            .map_err(|e| boa_error_to_js(&e, None))?;
        let Some(keys_obj) = keys_fn.as_object() else {
            return Err(JsError::new("Object.keys is not available"));
        };
        if !keys_obj.is_callable() {
            return Err(JsError::new("Object.keys is not available"));
        }
        let result = keys_obj
            .call(
                &BoaValue::undefined(),
                &[BoaValue::from(obj.clone())],
                &mut self.context,
            )
            .map_err(|e| boa_error_to_js(&e, None))?;
        let Some(array_obj) = result.as_object() else {
            return Err(JsError::new("Object.keys did not return an array"));
        };
        let array = JsArray::from_object(array_obj.clone())
            .map_err(|_| JsError::new("Object.keys did not return an array"))?;
        let len = array
            .length(&mut self.context)
            .map_err(|e| boa_error_to_js(&e, None))?;
        let mut out: std::collections::HashSet<String> = std::collections::HashSet::new();
        for i in 0..len {
            let item = array_obj
                .get(i as u32, &mut self.context)
                .map_err(|e| boa_error_to_js(&e, None))?;
            if let Some(s) = item.as_string() {
                out.insert(s.to_std_string_lossy());
            }
        }
        Ok(out)
    }

    /// Own properties of a live object (CDP
    /// `Runtime.getProperties`, M27). With `own_only` false the
    /// prototype chain is walked too (via `__proto__`, capped at
    /// 32 links; own properties win on name clashes). Symbol keys
    /// are skipped (no CDP representation); a throwing getter
    /// fails the whole call. Every object value is stored in
    /// `__veyra_refs` by `boa_to_host`, exactly like an evaluate
    /// result, so its `objectId` resolves afterwards.
    /// Enumerability is decided per link by `enumerable_keys`
    /// (M31): a key from `own_property_keys` that `Object.keys`
    /// does not list is `enumerable: false` — that is how an
    /// array's `length` and a `defineProperty` non-enumerable
    /// property are honestly reported.
    pub fn object_properties(
        &mut self,
        id: JsObjectId,
        own_only: bool,
    ) -> Result<Vec<ObjectProperty>, JsError> {
        let value = self.resolve_object(id)?;
        let Some(mut obj) = value.as_object() else {
            return Err(JsError::new(format!("object {id} is not an object")));
        };
        let mut out: Vec<ObjectProperty> = Vec::new();
        let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
        for _link in 0..32 {
            let keys = obj
                .own_property_keys(&mut self.context)
                .map_err(|e| boa_error_to_js(&e, None))?;
            let enumerable = self.enumerable_keys(&obj)?;
            for key in keys {
                let name = match &key {
                    PropertyKey::String(s) => s.to_std_string_lossy(),
                    // Canonical numeric keys ("0", "1") arrive as
                    // Index keys; CDP names them by their decimal.
                    PropertyKey::Index(i) => i.get().to_string(),
                    // Symbol keys: skipped, like `JSON.stringify`.
                    PropertyKey::Symbol(_) => continue,
                };
                if !seen.insert(name.clone()) {
                    continue;
                }
                let item = obj
                    .get(key, &mut self.context)
                    .map_err(|e| boa_error_to_js(&e, None))?;
                let is_enumerable = enumerable.contains(&name);
                out.push(ObjectProperty {
                    name,
                    is_node: Self::value_is_node(&item),
                    value: self.boa_to_host(item),
                    enumerable: is_enumerable,
                });
            }
            if own_only {
                break;
            }
            let proto = obj
                .get(
                    PropertyKey::String(JsString::from("__proto__")),
                    &mut self.context,
                )
                .map_err(|e| boa_error_to_js(&e, None))?;
            match proto.as_object() {
                Some(p) => obj = p,
                None => break,
            }
        }
        Ok(out)
    }

    /// Drop a live-object handle (`Runtime.releaseObject`, M27):
    /// the `__obj_{id}` ref entry is removed, so the id no longer
    /// resolves. The DOM wrapper cache (`__node_{id}`) is
    /// untouched — wrapper identity must survive a release.
    /// Releasing an unknown id is a no-op success.
    pub fn release_object(&mut self, id: JsObjectId) {
        crate::bindings::delete_from_refs(
            &self.state,
            &format!("__obj_{id}"),
            &mut self.context,
        );
    }

    /// Whether a Boa value is a DOM node wrapper (its native data
    /// is a `NodeData`).
    fn value_is_node(value: &BoaValue) -> bool {
        value
            .as_object()
            .map(|o| o.downcast_ref::<crate::bindings::NodeData>().is_some())
            .unwrap_or(false)
    }

    /// Parse + load + link + evaluate `source` as a module whose
    /// absolute URL is `url` (M10). The URL is the module's path:
    /// `import.meta.url` reads it back, and relative imports
    /// resolve against it. The module is always parsed fresh —
    /// use this for inline entries (two inline modules share the
    /// document URL but are different modules) and for
    /// `js-eval --module`. Returns the number of distinct modules
    /// newly loaded by this call (the entry itself + its imports,
    /// deduped by URL) when the evaluation promise fulfills after
    /// draining jobs; a parse error, link error or rejection
    /// becomes a `JsError` whose message is the JS-level rejection
    /// string (never a Rust backtrace). On failure the count is
    /// dropped: dependencies that did load stay cached, but are
    /// not counted until an entry that uses them succeeds.
    /// Also returns the rejection reason (M128) — the thrown
    /// value for `window.onerror`'s 5th argument; `None` on
    /// success or when there is no thrown value.
    pub fn eval_module(
        &mut self,
        source: &str,
        url: &str,
    ) -> (Result<usize, JsError>, Option<JsValue>) {
        self.eval_module_with_mode(source, url, None)
    }

    /// Like `eval_module`, but records the entry's credentials
    /// mode (M144 item 5) keyed by the parsed module's IDENTITY,
    /// right after parsing and before evaluation — so the entry's
    /// imports inherit it (§2.2) and two inline modules sharing
    /// the document URL never collide (URL-keying made the last
    /// recording win). `None` records nothing (the default
    /// `same-origin` applies on lookup) — for non-entry uses.
    pub fn eval_module_with_mode(
        &mut self,
        source: &str,
        url: &str,
        mode: Option<crate::CredentialsMode>,
    ) -> (Result<usize, JsError>, Option<JsValue>) {
        let module = match Module::parse(
            Source::from_bytes(source).with_path(std::path::Path::new(url)),
            None,
            &mut self.context,
        ) {
            Ok(module) => module,
            Err(e) => return (Err(boa_error_to_js(&e, Some(url))), None),
        };
        if let Some(mode) = mode {
            self.module_loader.record_mode(&module, mode);
        }
        // Register the entry under its URL BEFORE loading, so a
        // self-import (or an import of the entry from a dependency)
        // resolves to this same module identity instead of a second
        // parse of the same URL — otherwise the module would
        // evaluate twice and TDZ checks on its own bindings would
        // see already-initialized values (Test262
        // `eval-self-once`, `instn-named-bndng-*`). Inline entries
        // are exempt: they share the document URL but are distinct
        // modules, so they must never be cache-deduped.
        if self.document_url().as_deref() != Some(url) {
            self.module_loader.insert(url, module.clone());
        }
        let before = self.module_loader.module_count();
        let (result, thrown) = self.run_module(module, url);
        match result {
            Ok(()) => (Ok(self.module_loader.module_count() - before + 1), thrown),
            Err(err) => (Err(err), thrown),
        }
    }

    /// Like `eval_module`, but for external entries: when a module
    /// for `url` was already parsed (as an import, or as an
    /// earlier `<script type="module" src>` with the same URL),
    /// the cached module is reused — Boa returns its
    /// already-fulfilled evaluation promise, so it does not
    /// re-run, and the count for the entry itself is 0. Otherwise
    /// the source is parsed and cached under `url` for later
    /// entries/imports. Returns the distinct modules newly loaded
    /// (entry included when freshly parsed). Also returns the
    /// rejection reason (M128) — see `eval_module`.
    pub fn eval_module_cached(
        &mut self,
        source: &str,
        url: &str,
    ) -> (Result<usize, JsError>, Option<JsValue>) {
        self.eval_module_cached_with_mode(source, url, None)
    }

    /// Like `eval_module_cached`, but records the entry's
    /// credentials mode (M144 item 5) keyed by the parsed
    /// module's identity when the module is freshly parsed. A
    /// cache hit does NOT re-record: the module's fetch options
    /// are its first fetch's (a duplicate entry with a different
    /// `crossorigin` does not re-fetch). `None` records nothing.
    pub fn eval_module_cached_with_mode(
        &mut self,
        source: &str,
        url: &str,
        mode: Option<crate::CredentialsMode>,
    ) -> (Result<usize, JsError>, Option<JsValue>) {
        let before = self.module_loader.module_count();
        let module = match self.module_loader.cached(url) {
            Some(module) => module,
            None => {
                let module = match Module::parse(
                    Source::from_bytes(source).with_path(std::path::Path::new(url)),
                    None,
                    &mut self.context,
                ) {
                    Ok(module) => module,
                    Err(e) => return (Err(boa_error_to_js(&e, Some(url))), None),
                };
                if let Some(mode) = mode {
                    self.module_loader.record_mode(&module, mode);
                }
                self.module_loader.insert(url, module.clone());
                module
            }
        };
        let (result, thrown) = self.run_module(module, url);
        match result {
            Ok(()) => (Ok(self.module_loader.module_count() - before), thrown),
            Err(err) => (Err(err), thrown),
        }
    }

    /// Evaluate a module as a module (like `eval_module`) and
    /// return its namespace's exported bindings as
    /// `(name, value)` pairs, in namespace order. For
    /// `veyra js-eval --module`. An empty namespace yields an
    /// empty vec (a side-effect-only module still runs).
    pub fn eval_module_exports(
        &mut self,
        source: &str,
        url: &str,
    ) -> Result<Vec<(String, JsValue)>, JsError> {
        let module = Module::parse(
            Source::from_bytes(source).with_path(std::path::Path::new(url)),
            None,
            &mut self.context,
        )
        .map_err(|e| boa_error_to_js(&e, Some(url)))?;
        // Same self-import identity rule as `eval_module`: the
        // entry must be in the loader cache under its URL before
        // loading, unless it is an inline entry (URL == document
        // URL), which must never be cache-deduped.
        if self.document_url().as_deref() != Some(url) {
            self.module_loader.insert(url, module.clone());
        }
        self.run_module(module.clone(), url).0?;
        let namespace = module.namespace(&mut self.context);
        let keys = namespace
            .own_property_keys(&mut self.context)
            .map_err(|e| boa_error_to_js(&e, Some(url)))?;
        let mut out = Vec::new();
        for key in keys {
            let name = key.to_string();
            // The namespace exotic object carries Symbol.toStringTag
            // ("Module") — that is not an export; skip symbol keys.
            if name.starts_with("Symbol(") {
                continue;
            }
            let value = namespace
                .get(key, &mut self.context)
                .map_err(|e| boa_error_to_js(&e, Some(url)))?;
            out.push((name, self.boa_to_host(value)));
        }
        self.drain_staging();
        Ok(out)
    }

    /// Parse a module, load its imports and link it — WITHOUT
    /// evaluating it. For Test262 `$DONOTEVALUATE` tests and for
    /// negative tests whose expected failure phase is `parse` or
    /// `resolution`: those must fail (or succeed, for a
    /// `$DONOTEVALUATE` test) before any module body runs. The
    /// load promise is drained and must fulfill before `link()` is
    /// called (Boa requires that order).
    pub fn parse_link_module(&mut self, source: &str, url: &str) -> Result<(), JsError> {
        let module = Module::parse(
            Source::from_bytes(source).with_path(std::path::Path::new(url)),
            None,
            &mut self.context,
        )
        .map_err(|e| boa_error_to_js(&e, Some(url)))?;
        let promise = module.load(&mut self.context);
        let _ = self.drain_jobs();
        match promise.state() {
            PromiseState::Fulfilled(_) => {}
            PromiseState::Rejected(reason) => {
                let message = match reason.to_string(&mut self.context) {
                    Ok(s) => s.to_std_string_lossy(),
                    Err(_) => format!("{reason:?}"),
                };
                // M139: the reason's `.stack` (see
                // `reason_position`) — same extraction as the
                // other two rejection sites.
                let (line, column) = self.reason_position(&reason);
                self.drain_staging();
                let mut err = JsError::new(message).with_filename(url);
                err.line = line;
                err.column = column;
                return Err(err);
            }
            PromiseState::Pending => {
                self.drain_staging();
                return Err(JsError::new(
                    "module load did not settle after draining jobs",
                )
                .with_filename(url));
            }
        }
        module
            .link(&mut self.context)
            .map_err(|e| boa_error_to_js(&e, Some(url)))?;
        self.drain_staging();
        Ok(())
    }

    /// Best-effort (line, column) from a promise-rejection
    /// reason (M139): an Error object's `.stack` carries the
    /// throw site (first frame, frame-first — see
    /// `parse_boa_error_position`); a primitive reason has no
    /// `.stack` → (None, None), honestly (0,0). Shared by ALL
    /// THREE rejection sites (`settle_if_done`,
    /// `parse_link_module`, `run_module`) — before M139 only
    /// `run_module` extracted it, so a dynamic `import()` of a
    /// module throwing `new Error` reported (0,0) even though
    /// the position was right there in the reason's stack
    /// (audit probe `m131-audit-probe2.log`). `JsValue` has no
    /// property access in Boa 0.22 — go through the object
    /// when the reason is one.
    fn reason_position(&mut self, reason: &BoaValue) -> (Option<u32>, Option<u32>) {
        match reason.as_object() {
            Some(obj) => match obj.get(JsString::from("stack"), &mut self.context) {
                Ok(stack) => match stack.as_string() {
                    Some(s) => parse_boa_error_position(&s.to_std_string_lossy()),
                    None => (None, None),
                },
                Err(_) => (None, None),
            },
            None => (None, None),
        }
    }

    /// Shared tail of the module entry points: load + link +
    /// evaluate, drain jobs, then read the promise state. A
    /// promise still pending after the drain is an error — the
    /// engine is synchronous, so a module that never settles must
    /// not silently pass.
    /// Evaluate a module's promise to settlement. Returns the
    /// outcome AND the rejection reason (M128): the reason is the
    /// thrown value for `window.onerror`'s 5th argument.
    /// `reason.to_string()` carries no position, so the position
    /// is parsed from the reason's `.stack` property (Boa Error
    /// objects expose it; a primitive reason has none → `(0, 0)`)
    /// and stored on the returned `JsError`.
    fn run_module(
        &mut self,
        module: Module,
        url: &str,
    ) -> (Result<(), JsError>, Option<JsValue>) {
        let promise = module.load_link_evaluate(&mut self.context);
        let _ = self.drain_jobs();
        match promise.state() {
            PromiseState::Fulfilled(_) => {
                self.drain_staging();
                (Ok(()), None)
            }
            PromiseState::Rejected(reason) => {
                let message = match reason.to_string(&mut self.context) {
                    Ok(s) => s.to_std_string_lossy(),
                    Err(_) => format!("{reason:?}"),
                };
                // M139: the reason's `.stack` (see
                // `reason_position`) — an Error reason carries
                // the throw site, a primitive reason honestly
                // reports (0,0).
                let (line, column) = self.reason_position(&reason);
                self.drain_staging();
                let mut err = JsError::new(message).with_filename(url);
                err.line = line;
                err.column = column;
                (Err(err), Some(self.boa_to_host(reason.clone())))
            }
            PromiseState::Pending => {
                self.drain_staging();
                (
                    Err(JsError::new(
                        "module evaluation did not settle after draining jobs",
                    )
                    .with_filename(url)),
                    None,
                )
            }
        }
    }

    /// Run all queued microtask jobs (promises, `queueMicrotask`).
    /// Returns the number of HOST jobs run (microtasks queued by
    /// Veyra natives); promise continuations are not counted. A job
    /// that throws is recorded as a script error; `run_jobs` bails
    /// on the first error, so draining stops there — honestly, not
    /// silently.
    pub fn drain_jobs(&mut self) -> usize {
        let before = self.state.borrow().host_jobs_run;
        if let Err(err) = self.context.run_jobs() {
            self.state
                .borrow_mut()
                .errors_staging
                .push(boa_error_to_js(&err, None));
        }
        let drained = self.state.borrow().host_jobs_run - before;
        self.drain_staging();
        drained
    }

    /// M114: set this runtime's timer clock (`HostState.now`) to
    /// wall-clock time WITHOUT firing timers or draining jobs.
    /// A clock set, not a tick: a timer created after the
    /// refresh gets `due = fresh_now + delay`, so a `setTimeout`
    /// created after a blocking command resolves in ~its delay
    /// instead of at the next tick. A timer created BEFORE the
    /// refresh keeps its old `due` — after a refresh it may
    /// already be overdue in wall time, and a later tick fires
    /// it (correct: it IS overdue). Called ONLY from the engine
    /// layer at command start (`Engine::refresh_js_clocks`) —
    /// never from `eval` or any other runtime JS entry point:
    /// the driven-clock contract pinned by the timer unit tests
    /// assumes `now` moves only via `tick()` with an explicit
    /// `Instant`.
    pub fn refresh_now(&mut self) {
        self.state.borrow_mut().now = Instant::now();
    }

    /// Fire due timers (in due order), then drain microtask jobs.
    /// Returns the number of timer callbacks fired. A timer callback
    /// that throws records a script error and never crashes the
    /// engine; one-shot timers are removed before their callback
    /// runs, so a callback that clears itself is a no-op. Timers
    /// created during this tick fire on a later tick.
    pub fn tick(&mut self, now: Instant) -> usize {
        self.state.borrow_mut().now = now;
        // M265: CSS animations/transitions sync at the tick
        // point (creates load-time animations, diffs style
        // changes made since the last tick). No-op when the
        // DOM-change generation has not moved.
        crate::waapi_bindings::sync_css_animations(&mut self.context, &self.state);
        // M111 §2.9: cross-realm `MutationObserver` delivery —
        // drain the shared mutation log into this runtime's
        // observers first, so the delivery jobs scheduled here run
        // at the `drain_jobs()` at the end of this same tick.
        crate::bindings::drain_shared_mutations(&mut self.context, &self.state);
        // M227: dialog close events are queued tasks.
        let pending_close: Vec<_> = std::mem::take(&mut self.state.borrow_mut().pending_dialog_close);
        for node in pending_close {
            crate::events::dispatch_js_event(&mut self.context, &self.state, &node, "close", false, false);
        }
        // M262: popover toggle events are queued tasks.
        let pending_toggle: Vec<_> =
            std::mem::take(&mut self.state.borrow_mut().pending_popover_toggle);
        for (node, old, new) in pending_toggle {
            crate::document_batch::dispatch_toggle_event(
                &node, "toggle", old, new, &self.state, &mut self.context,
            );
        }
        // M263: fullscreenchange/error are queued tasks,
        // bubbling from the element.
        let pending_fs: Vec<_> =
            std::mem::take(&mut self.state.borrow_mut().pending_fullscreen_events);
        for (node, name) in pending_fs {
            crate::events::dispatch_js_event(
                &mut self.context, &self.state, &node, name, true, false,
            );
        }
        // M236: coalesced selectionchange task. A hook moving
        // the selection range (mutation) also queues it via
        // the range's `changed` flag.
        if self.state.borrow().is_document_realm {
            let (pending, root) = {
                let state = self.state.borrow();
                let mut pending = state.selectionchange_pending.replace(false);
                if let Some(range) = state.selection.borrow().as_ref() {
                    if range.borrow().changed {
                        range.borrow_mut().changed = false;
                        pending = true;
                    }
                }
                let root = state.shared.borrow().document_root.clone();
                (pending, root)
            };
            if pending {
                crate::events::dispatch_js_event(
                    &mut self.context, &self.state, &root, "selectionchange", true, false,
                );
            }
        }
        // Snapshot the due timers first: callbacks may add, clear
        // or reschedule timers.
        let mut due: Vec<(u64, Timer)> = self
            .state
            .borrow()
            .timers
            .iter()
            .filter(|(_, t)| t.due <= now)
            .map(|(id, t)| (*id, t.clone()))
            .collect();
        due.sort_by_key(|(_, t)| t.due);
        let mut fired = 0;
        for (id, timer) in due {
            // The timer may have been cleared by an earlier callback.
            let Some(current) = self.state.borrow().timers.get(&id).cloned() else {
                continue;
            };
            // Remove / reschedule BEFORE invoking: the callback may
            // clear or re-set the same timer.
            match current.kind {
                TimerKind::Timeout => {
                    self.state.borrow_mut().timers.remove(&id);
                }
                TimerKind::Interval => {
                    // Clamp a 0 ms interval to 1 ms: a 0 ms interval
                    // rescheduled to `now` would fire again in the
                    // same tick forever.
                    let step = current.interval.max(Duration::from_millis(1));
                    if let Some(t) = self.state.borrow_mut().timers.get_mut(&id) {
                        t.due = now + step;
                    }
                }
            }
            let this = BoaValue::from(self.context.global_object());
            match crate::bindings::call_stored_callback_thrown(
                &mut self.context,
                &self.state,
                timer.ref_id,
                &this,
                &[],
            ) {
                Ok(_) => {}
                Err((err, thrown)) => crate::events::record_and_report_callback_error(
                    &mut self.context,
                    &self.state,
                    err,
                    thrown,
                ),
            }
            fired += 1;
            if current.kind == TimerKind::Timeout {
                crate::bindings::delete_from_refs(
                    &self.state,
                    &format!("__cb_{}", timer.ref_id),
                    &mut self.context,
                );
            }
        }
        // `requestAnimationFrame` callbacks (M35): snapshot the
        // pending map first — a callback that registers a new rAF
        // during this drain fires on the NEXT tick, not this one
        // (spec). Each callback runs with `this` = the global
        // object and one argument, the `performance.now()`
        // timestamp at call time. A throwing callback records a
        // script error and never stops the others. The return
        // value still counts TIMER callbacks only (see the doc
        // comment above); rAF firings are not added to it.
        let mut pending: Vec<(u64, u64)> = {
            let mut state = self.state.borrow_mut();
            let pending: Vec<(u64, u64)> = state
                .raf_callbacks
                .iter()
                .map(|(id, ref_id)| (*id, *ref_id))
                .collect();
            state.raf_callbacks.clear();
            pending
        };
        // Registration order = ascending rAF id (spec).
        pending.sort_by_key(|(id, _)| *id);
        let timestamp = (now - self.state.borrow().shared.borrow().time_origin).as_secs_f64() * 1000.0;
        for (_id, ref_id) in pending {
            let this = BoaValue::from(self.context.global_object());
            match crate::bindings::call_stored_callback_thrown(
                &mut self.context,
                &self.state,
                ref_id,
                &this,
                &[BoaValue::from(timestamp)],
            ) {
                Ok(_) => {}
                Err((err, thrown)) => crate::events::record_and_report_callback_error(
                    &mut self.context,
                    &self.state,
                    err,
                    thrown,
                ),
            }
            crate::bindings::delete_from_refs(
                &self.state,
                &format!("__cb_{ref_id}"),
                &mut self.context,
            );
        }
        // M234: `requestIdleCallback` — the tick is the idle
        // point; callbacks registered before this tick run
        // now (a callback registering another waits a tick).
        crate::navigator_window_bindings::fire_idle_callbacks(
            &mut self.context,
            &self.state,
            now,
        );
        // `ResizeObserver` delivery (M198): after rAF (the
        // update-rendering order), before the task polls. The
        // engine lays out before `tick_js`, so sizes read here
        // are post-mutation. Worker realms have no observers
        // (the global is Window-only), so this is a no-op there.
        crate::resize::deliver_resize_entries(&mut self.context, &self.state);
        // `scroll` events (M210): after rAF/RO, before IO
        // delivery (a scroll handler's mutations defer IO to
        // the next tick via the mutated flag, geometry is
        // stale until the engine relayouts).
        crate::scroll_bindings::dispatch_scroll_events(&mut self.context, &self.state);
        // `IntersectionObserver` delivery (M210): initial
        // entries + threshold/isIntersecting changes.
        crate::intersection::deliver_intersection_entries(&mut self.context, &self.state);
        // `WebSocket` inbound poll (M82): drain each live
        // socket's channel and enqueue delivery jobs; the jobs
        // run on the `drain_jobs()` below, in the same tick —
        // this is the pump point that delivers messages to an
        // idle page (Risk #1, resolved — see `ws_bindings.rs`).
        crate::ws_bindings::poll_ws_inbound(&mut self.context, &self.state);
        // `EventSource` inbound poll (M254): same pump point.
        crate::eventsource_bindings::poll_sse_inbound(&mut self.context, &self.state);
        // M208 (A200-H11): async fetch/XHR completion poll —
        // same pump point as the WS poll; settlements enqueue
        // as jobs / resolve deferreds and run on the
        // `drain_jobs()` below, in this same tick.
        crate::bindings::poll_async_fetch(&mut self.context, &self.state);
        // `Worker` inbound poll (M120): a worker runtime drains
        // its own `worker_inbound` queue and dispatches one
        // `message` event per payload, synchronously in this
        // tick — the same pump point as the WS poll above, so a
        // page sitting idle after `postMessage` delivers to the
        // worker with no new command. Non-worker runtimes have
        // no worker id and skip this entirely.
        // M185: bind first — a `borrow()` temporary in an
        // if-let scrutinee lives for the whole block, and the
        // inbound dispatch below runs JS callbacks whose throw
        // recording needs `borrow_mut` (panic = engine death).
        let worker_id = self.state.borrow().worker_id.get();
        if let Some(worker_id) = worker_id {
            let payloads: Vec<crate::indexed_db::IdbValue> = {
                let shared_rc = self.state.borrow().shared.clone();
                let guard = shared_rc.borrow_mut();
                let mut inbound = guard.worker_inbound.borrow_mut();
                match inbound.get_mut(&worker_id) {
                    Some(queue) => {
                        let drained: Vec<crate::indexed_db::IdbValue> = queue.drain(..).collect();
                        drained
                    }
                    None => Vec::new(),
                }
            };
            for payload in &payloads {
                crate::worker_bindings::dispatch_worker_inbound(
                    &mut self.context,
                    &self.state,
                    payload,
                );
            }
        }
        let _ = self.drain_jobs();
        // M191: `window.postMessage` delivery — after this
        // realm's microtasks (a message is a task, never a
        // microtask), only in the document realm (sandbox
        // realms share the tab's registry and must not steal
        // the delivery). Messages queued by handlers during
        // this drain wait for the target's next tick.
        if self.state.borrow().is_document_realm {
            let own_frame = self
                .state
                .borrow()
                .shared
                .borrow()
                .frame_id
                .unwrap_or(0);
            let messages: Vec<WindowMessage> = {
                let registry = self.state.borrow().shared.borrow().frames.clone();
                match registry {
                    Some(registry) => {
                        let mut registry = registry.borrow_mut();
                        let mut mine = Vec::new();
                        let mut rest = VecDeque::new();
                        while let Some(message) = registry.pending_messages.pop_front() {
                            if message.target_frame == own_frame {
                                mine.push(message);
                            } else {
                                rest.push_back(message);
                            }
                        }
                        registry.pending_messages = rest;
                        mine
                    }
                    None => Vec::new(),
                }
            };
            let had_messages = !messages.is_empty();
            for message in messages {
                crate::frame_bindings::dispatch_window_message(
                    &mut self.context,
                    &self.state,
                    &message,
                );
            }
            if had_messages {
                let _ = self.drain_jobs();
            }
        }
        // M217: cross-tab `postMessage` delivery — same task
        // pump point, only the tab's top document realm (frame
        // realms receive frame messages above; a popup's
        // opener messages address the top window).
        if self.state.borrow().is_document_realm
            && self.state.borrow().shared.borrow().frame_id.is_none()
        {
            let (registry, own_window) = {
                let shared = self.state.borrow().shared.clone();
                let shared = shared.borrow();
                (shared.windows.clone(), shared.window_id)
            };
            if let (Some(registry), Some(own_window)) = (registry, own_window) {
                let messages = registry.borrow_mut().take_messages_for(own_window);
                let had = !messages.is_empty();
                for message in messages {
                    crate::frame_bindings::dispatch_tab_window_message(
                        &mut self.context,
                        &self.state,
                        &message,
                    );
                }
                if had {
                    let _ = self.drain_jobs();
                }
            }
        }
        // M193: `MessagePort` delivery — same task pump
        // point, every realm (document / sandbox / worker)
        // drains only ports it owns (`host_id` match inside).
        // M221: `BroadcastChannel` delivery — same pump point.
        if crate::broadcast_bindings::dispatch_broadcast_messages(
            &mut self.context,
            &self.state,
        ) {
            let _ = self.drain_jobs();
        }
        if crate::message_channel_bindings::dispatch_port_messages(
            &mut self.context,
            &self.state,
        ) {
            let _ = self.drain_jobs();
        }
        // M231: IndexedDB abnormal-close detection — a
        // connection whose database was deleted from another
        // realm/tab fires its `close` event here.
        if crate::indexed_db_bindings::check_idb_forced_close(
            &mut self.context,
            &self.state,
        ) {
            let _ = self.drain_jobs();
        }
        // M194: rejection notify task — after microtasks, so
        // a handler attached before this pump cancels the
        // event (HTML notify-about-rejected-promises).
        if crate::rejection_bindings::dispatch_rejection_events(
            &mut self.context,
            &self.state,
        ) {
            let _ = self.drain_jobs();
        }
        self.drain_staging();
        fired
    }

    /// Point this sandbox realm at its document (main) runtime
    /// (M121): the merged walk runs the main realm's listeners
    /// for the same (node, type, phase) inside the sandbox walk.
    /// Called by the engine right after `new_sandbox`. Calling
    /// it on a document/worker runtime is a caller bug (their
    /// peer stays `None` — a main walk never merges); the engine
    /// only ever calls it on a fresh sandbox runtime.
    pub fn set_merged_peer(&mut self, peer: Rc<RefCell<BoaRuntime>>) {
        self.state.borrow_mut().merged_peer = Some(peer);
    }

    /// M229: dispatch into THIS realm only (no merged main
    /// listeners), and only when `target` lives in this
    /// realm's document. The engine replays file-input
    /// `input`/`change`/`cancel` into sandbox (utility)
    /// realms after the document-realm dispatch, because
    /// automation registers its wait listener there
    /// (Playwright directory upload) while the selection is
    /// set from the document realm.
    pub fn dispatch_event_isolated(
        &mut self,
        target: &NodeRef,
        event_type: &str,
        bubbles: bool,
        cancelable: bool,
    ) -> bool {
        let root = self.state.borrow().shared.borrow().document_root.clone();
        let mut cur = Some(target.clone());
        let mut in_doc = false;
        while let Some(node) = cur {
            if Rc::ptr_eq(&node, &root) {
                in_doc = true;
                break;
            }
            cur = veyra_dom::parent_node(&node);
        }
        // A detached picker input is not in the document,
        // but automation's wait listener may still be
        // registered on it in this realm — that registration
        // is exactly the signal to dispatch here.
        let ptr = Rc::as_ptr(target) as *const () as usize;
        let has_listener = self
            .state
            .borrow()
            .listeners
            .get(&(ptr, event_type.to_string()))
            .map(|list| !list.is_empty())
            .unwrap_or(false);
        if !in_doc && !has_listener {
            return true;
        }
        self.state.borrow_mut().suppress_merged_peer = true;
        let result = self.dispatch_event(target, event_type, bubbles, cancelable);
        self.state.borrow_mut().suppress_merged_peer = false;
        result
    }

    /// Run `f` with this runtime's live context + host state
    /// (M121): the merged walk borrows the MAIN runtime per
    /// phase through this — the borrow never spans a whole
    /// walk, so a nested dispatch from a listener can borrow
    /// the peer again instead of hitting an already-borrowed
    /// `RefCell` (a main listener's nested dispatch runs in
    /// the main realm, which has no peer; a sandbox listener's
    /// nested dispatch runs while the peer is unborrowed,
    /// between phases — see `events::run_phase_merged_main`).
    pub(crate) fn with_live<R>(
        &mut self,
        f: impl FnOnce(&mut Context, &Rc<RefCell<HostState>>) -> R,
    ) -> R {
        f(&mut self.context, &self.state)
    }

    /// Dispatch `event_type` at `target` through the unified walk:
    /// JS listeners (from `HostState`) and Rust listeners (from
    /// `veyra-dom`), capture → target → bubble. Returns `false`
    /// when the event was cancelable and its default was prevented.
    pub fn dispatch_event(
        &mut self,
        target: &NodeRef,
        event_type: &str,
        bubbles: bool,
        cancelable: bool,
    ) -> bool {
        let pre = if event_type == "click" {
            crate::form::begin_click_activation(&self.state, target)
        } else {
            None
        };
        let result = crate::events::dispatch_js_event(
            &mut self.context,
            &self.state,
            target,
            event_type,
            bubbles,
            cancelable,
        );
        self.drain_staging();
        // M66: a `click` whose default was NOT prevented runs
        // the click default action (toggle / submit / reset).
        // This is the choke point for `dispatch_click` and the
        // engine's generic `dispatch_event(node, "click")` —
        // the mouse path has its own hook in
        // `dispatch_mouse_event`, and JS `click()` /
        // `dispatchEvent` hook theirs in `bindings.rs`.
        if event_type == "click" {
            crate::form::finish_click_activation(
                &mut self.context, &self.state, target, result, pre, true,
            );
        }
        // M268: implicit pointer-capture release after
        // pointerup / pointercancel.
        if matches!(event_type, "pointerup" | "pointercancel") {
            let released = self.state.borrow().shared.borrow_mut()
                .pointer_captures.remove(&1);
            if let Some(node) = released {
                crate::events::dispatch_js_event(
                    &mut self.context, &self.state, &node,
                    "lostpointercapture", true, false,
                );
            }
        }
        result
    }

    /// Dispatch a `click` event (bubbles, cancelable) at `target`.
    pub fn dispatch_click(&mut self, target: &NodeRef) -> bool {
        self.dispatch_event(target, "click", true, true)
    }

    /// Set the selected files of an `<input type=file>` (M195
    /// — the automation seam behind CDP
    /// `DOM.setFileInputFiles` and BiDi `input.setFiles`):
    /// replaces the selection, then fires `input` (bubbles)
    /// and `change` (bubbles) in the file-picker order.
    /// Errors honestly when the node is not a file input.
    /// Runs in THIS runtime — the engine resolves the node's
    /// owner realm first (M190 discipline).
    pub fn set_input_files(
        &mut self,
        target: &NodeRef,
        files: Vec<SelectedFile>,
    ) -> Result<(), String> {
        if target.borrow().tag_name_lower().as_deref() != Some("input")
            || crate::bindings::input_type_of(target) != "file"
        {
            return Err("node is not a file input element".to_string());
        }
        let empty = files.is_empty();
        let mut s = crate::bindings::ensure_input_state(target, &self.state);
        s.files = files;
        crate::bindings::set_input_state(target, &self.state, s);
        if empty {
            // M226: chooser dismissed — `cancel` fires at the
            // input (bubbles), no input/change.
            self.dispatch_event(target, "cancel", true, false);
        } else {
            self.dispatch_event(target, "input", true, false);
            self.dispatch_event(target, "change", true, false);
        }
        Ok(())
    }

    /// Focus `target` through the shared `focus_element`
    /// (`bindings.rs` — the `element.focus()` path, M66
    /// selection preservation included). M126: the seam the
    /// engine's mouse-press path uses to focus the hit target
    /// after an unprevented `mousedown`. `pub` (not
    /// `pub(crate)`): the engine crate calls it, and
    /// `pub(crate)` does not cross crates. No-op for a
    /// non-focusable / disconnected node (checked inside
    /// `focus_element`); no-op when already focused.
    pub fn focus_node(&mut self, target: &NodeRef) {
        crate::bindings::focus_element(&self.state, target, &mut self.context);
    }

    /// The currently focused element, if any (M153: the
    /// accessibility tree's `focused` property reads the same
    /// `active_element` `document.activeElement` reads — one
    /// clone, no new state; `None` when nothing is focused).
    /// `pub` (not `pub(crate)`): the engine crate calls it,
    /// same reason as `focus_node` above.
    pub fn active_element_node(&self) -> Option<NodeRef> {
        self.state.borrow().shared.borrow().active_element.clone()
    }

    /// Dispatch a `MouseEvent` at `target` through the unified
    /// walk (M37): the event object is built directly from
    /// `MouseEventInit` — same shape `new MouseEvent(...)`
    /// produces, same `MouseEvent.prototype` — so JS listeners
    /// see `clientX` / `button` / `detail` / `relatedTarget`
    /// exactly as a page-constructed event. Returns `false`
    /// when the event was cancelable and its default was
    /// prevented, or when the runtime has no `MouseEvent`
    /// prototype installed (never in practice: `install_globals`
    /// always installs it).
    pub fn dispatch_mouse_event(
        &mut self,
        target: &NodeRef,
        event_type: &str,
        init: MouseEventInit,
    ) -> bool {
        // M234: trusted activation-triggering input.
        if matches!(event_type, "mousedown" | "click" | "pointerdown") {
            mark_user_activation(&self.state);
        }
        // M262: light-dismiss on trusted press (spec
        // pointerdown; the engine press event is mousedown).
        if event_type == "mousedown" {
            crate::document_batch::popover_light_dismiss(
                &self.state, &mut self.context, target,
            );
        }
        // M268: pointer capture retargeting — while a capture
        // is held (mouse pointerId 1), pointer + compat mouse
        // events target the capture node, not the hit node.
        let capture_target = if event_type.starts_with("pointer")
            || event_type.starts_with("mouse")
            || matches!(event_type, "click" | "dblclick" | "contextmenu" | "auxclick")
        {
            self.state.borrow().shared.borrow()
                .pointer_captures.get(&1).cloned()
        } else {
            None
        };
        let target_owned;
        let target = match &capture_target {
            Some(node) => { target_owned = node.clone(); &target_owned }
            None => target,
        };
        use crate::bindings::{get_from_refs, wrap_event_with_proto, EventState};
        let Some(proto) = get_from_refs(&self.state, "__mouse_event_proto", &mut self.context)
            .and_then(|v| v.as_object())
        else {
            return false;
        };
        let mut state = EventState::new(
            event_type.to_string(),
            init.bubbles,
            init.cancelable,
            init.composed,
        );
        state.is_trusted = true;
        state.mouse_client_x = init.client_x;
        state.mouse_client_y = init.client_y;
        state.mouse_screen_x = init.screen_x;
        state.mouse_screen_y = init.screen_y;
        state.mouse_button = init.button;
        state.mouse_buttons = init.buttons;
        state.mouse_detail = init.detail as f64;
        state.mouse_alt = init.modifiers & 1 != 0;
        state.mouse_ctrl = init.modifiers & 2 != 0;
        state.mouse_meta = init.modifiers & 4 != 0;
        state.mouse_shift = init.modifiers & 8 != 0;
        state.mouse_movement_x = init.movement_x;
        state.mouse_movement_y = init.movement_y;
        let event_state = Rc::new(RefCell::new(state));
        let event_obj = wrap_event_with_proto(
            event_state.clone(),
            &proto,
            &mut self.context,
        );
        let pre = if event_type == "click" {
            crate::form::begin_click_activation(&self.state, target)
        } else {
            None
        };
        let result = crate::events::dispatch_event_at_node(
            &mut self.context,
            &self.state,
            target,
            &event_state,
            &event_obj,
        );
        self.drain_staging();
        // M66: the click default action (toggle / submit / reset)
        // runs only for a `click` whose default was NOT
        // prevented — the CDP mouse path's choke point (the
        // engine calls this for every mouse event kind).
        if event_type == "click" {
            crate::form::finish_click_activation(
                &mut self.context, &self.state, target, result, pre, true,
            );
        }
        result
    }

    /// Dispatch a `popstate` event at the window (M57) with
    /// `event.state` = the target entry's history state (`None` =
    /// no state → `null`). `popstate` never bubbles and is not
    /// cancelable; the `state` own-property follows the M24
    /// `CustomEvent` `detail` pattern. Returns `false` when the
    /// event prototype is missing (never in practice:
    /// `install_globals` always installs it) or the state cannot
    /// be converted back (never in practice: it was cloned from
    /// JS in the first place).
    pub fn dispatch_popstate(&mut self, state_value: Option<&IdbValue>) -> bool {
        use crate::bindings::{wrap_event, EventState};
        let event_state = Rc::new(RefCell::new(EventState::new(
            "popstate".to_string(),
            false,
            false,
            false,
        )));
        event_state.borrow_mut().is_trusted = true;
        let event_obj = wrap_event(event_state.clone(), &mut self.context, &self.state);
        let boa_state = match state_value {
            Some(value) => {
                match crate::indexed_db_bindings::idb_value_to_boa(value, &mut self.context) {
                    Ok(v) => v,
                    Err(_) => return false,
                }
            }
            None => BoaValue::null(),
        };
        if event_obj
            .set(JsString::from("__state"), boa_state, false, &mut self.context)
            .is_err()
        {
            return false;
        }
        let result = crate::events::dispatch_event_at_window(
            &mut self.context,
            &self.state,
            &event_state,
            &event_obj,
        );
        self.drain_staging();
        result
    }

    /// Dispatch a `hashchange` event at the window (M102) with
    /// `event.oldURL` / `event.newURL` = the full href forms
    /// (fragment included). Plain `Event`, not cancelable, does
    /// not bubble — the `popstate` pattern (M57): no
    /// `HashChangeEvent` constructor exists, so the payload
    /// travels as own-properties, exactly like `state` above.
    /// Returns `false` when the event prototype is missing
    /// (never in practice: `install_globals` always installs
    /// it). Callers fire only when the fragment actually
    /// changed; this method itself does not compare URLs.
    pub fn dispatch_hashchange(&mut self, old_url: &str, new_url: &str) -> bool {
        use crate::bindings::{wrap_event, EventState};
        let event_state = Rc::new(RefCell::new(EventState::new(
            "hashchange".to_string(),
            false,
            false,
            false,
        )));
        event_state.borrow_mut().is_trusted = true;
        let event_obj = wrap_event(event_state.clone(), &mut self.context, &self.state);
        if event_obj
            .set(
                JsString::from("__oldURL"),
                BoaValue::from(JsString::from(old_url)),
                false,
                &mut self.context,
            )
            .is_err()
        {
            return false;
        }
        if event_obj
            .set(
                JsString::from("__newURL"),
                BoaValue::from(JsString::from(new_url)),
                false,
                &mut self.context,
            )
            .is_err()
        {
            return false;
        }
        let result = crate::events::dispatch_event_at_window(
            &mut self.context,
            &self.state,
            &event_state,
            &event_obj,
        );
        self.drain_staging();
        result
    }

/// Dispatch a `pagehide` / `pageshow` event at the window
    /// (M181, HTML §7.4.6): a real `PageTransitionEvent` with
    /// `persisted` set by the engine — `true` when the document
    /// enters / leaves the bfcache, `false` on a fresh load or
    /// a non-parked departure. Neither bubbles nor is
    /// cancelable. `onpagehide` / `onpageshow` fire through the
    /// window handler table like every window event.
    pub fn dispatch_page_transition(&mut self, kind: &str, persisted: bool) -> bool {
        use crate::bindings::{wrap_page_transition_event, EventState};
        let event_state = Rc::new(RefCell::new(EventState::new(
            kind.to_string(),
            false,
            false,
            false,
        )));
        event_state.borrow_mut().is_trusted = true;
        let event_obj = wrap_page_transition_event(
            event_state.clone(),
            persisted,
            &mut self.context,
            &self.state,
        );
        let result = crate::events::dispatch_event_at_window(
            &mut self.context,
            &self.state,
            &event_state,
            &event_obj,
        );
        self.drain_staging();
        result
    }

    /// Dispatch a `DOMContentLoaded` event at the document
    /// (M110): bubbles to the window (spec §1), so a document
    /// listener runs at the target phase and a window listener
    /// runs in the bubble phase of the same walk. Callers fire
    /// this AFTER `run_scripts()` (the deferred dispatch — a
    /// step-3 dispatch would fire into an empty room, since page
    /// scripts register their listeners at step 5). `readyState`
    /// is `"interactive"` while it runs.
    pub fn dispatch_dom_content_loaded(&mut self) -> bool {
        use crate::bindings::{wrap_event, EventState};
        let event_state = Rc::new(RefCell::new(EventState::new(
            "DOMContentLoaded".to_string(),
            true,
            false,
            false,
        )));
        event_state.borrow_mut().is_trusted = true;
        let event_obj = wrap_event(event_state.clone(), &mut self.context, &self.state);
        let root = self.state.borrow().shared.borrow().document_root.clone();
        let result = crate::events::dispatch_event_at_node(
            &mut self.context,
            &self.state,
            &root,
            &event_state,
            &event_obj,
        );
        self.drain_staging();
        result
    }

    /// Dispatch a `load` event at the window (M110): does not
    /// bubble (spec §1). `readyState` is `"complete"` while it
    /// runs. M119: there is ONE shared `load` slot — the
    /// `<body>` element's `onload` (attribute or IDL) IS
    /// `window.onload`, compiled into the window slot by the
    /// sync at the top of `dispatch_event_at_window`, and the
    /// handler runs with `this` = the window (WHATWG HTML
    /// §8.1.8.1 example: `<body onload="alert(this)">` →
    /// "[object Window]"). The M110 §2.3 body-onload bridge —
    /// which ran the body's entry separately, with `this` = the
    /// body wrapper, so both handlers fired when both were set
    /// — is DELETED; that was the named §3.4 deviation, now
    /// closed. ONLY the on* entry runs: a body's
    /// `addEventListener("load")` listeners do NOT fire on window
    /// load (the event targets the window and does not bubble).
    pub fn dispatch_load(&mut self) -> bool {
        use crate::bindings::{wrap_event, EventState};
        let event_state = Rc::new(RefCell::new(EventState::new(
            "load".to_string(),
            false,
            false,
            false,
        )));
        event_state.borrow_mut().is_trusted = true;
        let event_obj = wrap_event(event_state.clone(), &mut self.context, &self.state);
        let result = crate::events::dispatch_event_at_window(
            &mut self.context,
            &self.state,
            &event_state,
            &event_obj,
        );
        self.drain_staging();
        result
    }

    /// Engine-driven `load` delivery into THIS (sandbox)
    /// runtime (M119): mirrors `dispatch_load`'s window walk —
    /// the sandbox realm's own `addEventListener("load")` and
    /// `window.onload` entries fire against the sandbox global
    /// — WITHOUT queueing a drain entry (the drain would replay
    /// `load` in main, where it already ran) and WITHOUT any
    /// body-attribute sync (the body's attribute belongs to the
    /// document realm; it lives in main's window slot, not in
    /// any sandbox's). Called by the engine AFTER the main
    /// `dispatch_load`, once per live sandbox runtime, in
    /// `HashMap` order — the realms are independent, so no
    /// cross-realm order is observable. A sandbox `onload` set
    /// AFTER the load never retro-fires: nothing here re-runs
    /// on a later evaluate.
    pub fn dispatch_load_in_sandbox(&mut self) -> bool {
        use crate::bindings::{wrap_event, EventState};
        let event_state = Rc::new(RefCell::new(EventState::new(
            "load".to_string(),
            false,
            false,
            false,
        )));
        event_state.borrow_mut().is_trusted = true;
        let event_obj = wrap_event(event_state.clone(), &mut self.context, &self.state);
        let result = crate::events::dispatch_event_at_window_local(
            &mut self.context,
            &self.state,
            &event_state,
            &event_obj,
        );
        self.drain_staging();
        result
    }

    /// Dispatch a `readystatechange` event at the document
    /// (M110 Tier 2): does not bubble; the target is the
    /// document, so the walk is just the document target phase.
    /// Callers fire this on every readyState change — the
    /// `set_ready_state_for_active_tab` flip points — so the
    /// handler reads the NEW value. `document.onreadystatechange`
    /// (the IDL, installed on the document proto only) runs
    /// through the same `listeners` vec as any other on* handler.
    pub fn dispatch_readystatechange(&mut self) -> bool {
        use crate::bindings::{wrap_event, EventState};
        let event_state = Rc::new(RefCell::new(EventState::new(
            "readystatechange".to_string(),
            false,
            false,
            false,
        )));
        event_state.borrow_mut().is_trusted = true;
        let event_obj = wrap_event(event_state.clone(), &mut self.context, &self.state);
        let root = self.state.borrow().shared.borrow().document_root.clone();
        let result = crate::events::dispatch_event_at_node(
            &mut self.context,
            &self.state,
            &root,
            &event_state,
            &event_obj,
        );
        self.drain_staging();
        result
    }

    /// Dispatch a `TouchEvent` built from `init` through the
    /// unified walk (M40 — the `dispatch_mouse_event` shape, with
    /// the `__touch_event_proto` prototype). The three touch
    /// lists are stored as plain `TouchPoint` data in the shared
    /// `EventState`; the `TouchEvent.prototype` accessors build
    /// fresh `Touch` objects from them on every read, so a
    /// listener sees the touches of the event being dispatched.
    /// Returns `false` when the event was cancelable and its
    /// default was prevented, or when the prototype is missing
    /// (never in practice: `install_globals` always installs it).
    pub fn dispatch_touch_event(
        &mut self,
        target: &NodeRef,
        event_type: &str,
        init: TouchEventInit,
    ) -> bool {
        // M234: trusted activation-triggering input.
        if matches!(event_type, "touchstart" | "touchend") {
            mark_user_activation(&self.state);
        }
        use crate::bindings::{get_from_refs, wrap_event_with_proto, EventState};
        let Some(proto) = get_from_refs(&self.state, "__touch_event_proto", &mut self.context)
            .and_then(|v| v.as_object())
        else {
            return false;
        };
        let mut state = EventState::new(
            event_type.to_string(),
            init.bubbles,
            init.cancelable,
            init.composed,
        );
        state.is_trusted = true;
        state.touch_touches = init.touches;
        state.touch_target_touches = init.target_touches;
        state.touch_changed_touches = init.changed_touches;
        state.touch_alt_key = init.alt_key;
        state.touch_ctrl_key = init.ctrl_key;
        state.touch_meta_key = init.meta_key;
        state.touch_shift_key = init.shift_key;
        let event_state = Rc::new(RefCell::new(state));
        let event_obj = wrap_event_with_proto(
            event_state.clone(),
            &proto,
            &mut self.context,
        );
        let result = crate::events::dispatch_event_at_node(
            &mut self.context,
            &self.state,
            target,
            &event_state,
            &event_obj,
        );
        self.drain_staging();
        result
    }

    /// Dispatch a `KeyboardEvent` built from `init` through the
    /// unified walk (M38 — the `dispatch_mouse_event` shape, with
    /// the `__keyboard_event_proto` prototype). Returns `false`
    /// when the event was cancelable and its default was
    /// prevented, or when the prototype is missing (never in
    /// practice: `install_globals` always installs it).
    fn dispatch_keyboard_event(
        &mut self,
        target: &NodeRef,
        event_type: &str,
        init: KeyboardEventInit,
    ) -> bool {
        use crate::bindings::{get_from_refs, wrap_event_with_proto, EventState};
        let Some(proto) = get_from_refs(&self.state, "__keyboard_event_proto", &mut self.context)
            .and_then(|v| v.as_object())
        else {
            return false;
        };
        let mut state = EventState::new(
            event_type.to_string(),
            init.bubbles,
            init.cancelable,
            init.composed,
        );
        state.is_trusted = true;
        state.keyboard_key = init.key;
        state.keyboard_code = init.code;
        state.keyboard_key_code = init.key_code;
        state.keyboard_char_code = init.char_code;
        state.keyboard_location = init.location;
        state.keyboard_repeat = init.repeat;
        state.keyboard_ctrl = init.ctrl;
        state.keyboard_shift = init.shift;
        state.keyboard_alt = init.alt;
        state.keyboard_meta = init.meta;
        let event_state = Rc::new(RefCell::new(state));
        let event_obj = wrap_event_with_proto(event_state.clone(), &proto, &mut self.context);
        let result = crate::events::dispatch_event_at_node(
            &mut self.context,
            &self.state,
            target,
            &event_state,
            &event_obj,
        );
        self.drain_staging();
        result
    }

    /// Dispatch an `InputEvent` built from `init` through the
    /// unified walk (M38 — same shape as
    /// `dispatch_keyboard_event`, with the
    /// `__input_event_proto` prototype).
    fn dispatch_input_event(
        &mut self,
        target: &NodeRef,
        event_type: &str,
        init: InputEventInit,
    ) -> bool {
        use crate::bindings::{get_from_refs, wrap_event_with_proto, EventState};
        let Some(proto) = get_from_refs(&self.state, "__input_event_proto", &mut self.context)
            .and_then(|v| v.as_object())
        else {
            return false;
        };
        let mut state = EventState::new(
            event_type.to_string(),
            init.bubbles,
            init.cancelable,
            init.composed,
        );
        state.is_trusted = true;
        state.input_data = init.data;
        state.input_type = init.input_type;
        state.input_composing = init.is_composing;
        let event_state = Rc::new(RefCell::new(state));
        let event_obj = wrap_event_with_proto(event_state.clone(), &proto, &mut self.context);
        let result = crate::events::dispatch_event_at_node(
            &mut self.context,
            &self.state,
            target,
            &event_state,
            &event_obj,
        );
        self.drain_staging();
        result
    }

    /// The editable target for text insertion: the focused
    /// element when it is an `<input>` / `<textarea>` still in
    /// the document, else `None` (typing with the body focused
    /// inserts nothing — Chrome).
    fn editable_target(&self) -> Option<NodeRef> {
        let target = self.state.borrow().shared.borrow().active_element.clone()?;
        if crate::bindings::is_input_or_textarea(&target)
            && crate::bindings::is_connected_node(&target)
        {
            Some(target)
        } else {
            None
        }
    }


    /// M236: contenteditable host of the focused element
    /// (nearest ancestor-or-self with contenteditable !=
    /// "false"; a "false" island stops the walk).
    fn contenteditable_host(&self) -> Option<NodeRef> {
        let mut current = self.state.borrow().shared.borrow().active_element.clone()?;
        loop {
            let value = current
                .borrow()
                .get_attribute("contenteditable")
                .map(|v| v.to_string());
            if let Some(value) = value {
                if value.eq_ignore_ascii_case("false") {
                    return None;
                }
                return Some(current);
            }
            current = veyra_dom::parent_node(&current)?;
        }
    }

    /// M236 select-all (Ctrl/Cmd+A): selectstart (cancelable,
    /// bubbles) on the target, then select the input value /
    /// contenteditable host children / body children.
    fn select_all(&mut self, target: &NodeRef) {
        use crate::bindings::{ensure_input_state, set_input_state};
        let not_prevented = crate::events::dispatch_js_event(
            &mut self.context, &self.state, target, "selectstart", true, true,
        );
        if !not_prevented {
            return;
        }
        if let Some(editable) = self.editable_target() {
            let mut state = ensure_input_state(&editable, &self.state);
            state.selection_start = 0;
            state.selection_end = state.value.chars().count();
            state.anchor = 0;
            state.selection_direction = "forward".to_string();
            set_input_state(&editable, &self.state, state);
            crate::selection::queue_selectionchange(&self.state);
            return;
        }
        let host = self.contenteditable_host().unwrap_or_else(|| target.clone());
        let len = veyra_dom::live_range::boundary_length(&host);
        crate::selection::set_selection(
            &self.state,
            Some(veyra_dom::live_range::new_live_range(host.clone(), 0, host, len)),
            false,
        );
    }

    /// M236 contenteditable caret positions: (text node,
    /// UTF-16 offset) at every char boundary in the host, in
    /// document order. Empty host: one (host, 0) position.
    fn caret_positions(host: &NodeRef) -> Vec<(NodeRef, usize)> {
        let mut positions = Vec::new();
        for node in veyra_dom::descendants_inclusive(host) {
            if let veyra_dom::NodeKind::Text(data) = &node.borrow().kind {
                let mut offset = 0;
                positions.push((node.clone(), 0));
                for c in data.chars() {
                    offset += c.len_utf16();
                    positions.push((node.clone(), offset));
                }
            }
        }
        if positions.is_empty() {
            positions.push((host.clone(), 0));
        }
        positions
    }

    /// M236: move/extend the contenteditable caret by one
    /// char position (ArrowLeft/Right/Home/End basics).
    fn contenteditable_caret(&mut self, host: &NodeRef, key: &str, shift: bool) {
        let positions = Self::caret_positions(host);
        let current = crate::selection::current_range(&self.state);
        let backward = self.state.borrow().selection_backward.get();
        let (anchor, focus) = match &current {
            Some(range) => {
                let r = range.borrow();
                if backward {
                    ((r.end.clone(), r.end_offset), (r.start.clone(), r.start_offset))
                } else {
                    ((r.start.clone(), r.start_offset), (r.end.clone(), r.end_offset))
                }
            }
            None => (positions[0].clone(), positions[0].clone()),
        };
        let focus_index = positions
            .iter()
            .position(|(n, o)| Rc::ptr_eq(n, &focus.0) && *o == focus.1)
            .unwrap_or(0);
        let collapsed = anchor.1 == focus.1 && Rc::ptr_eq(&anchor.0, &focus.0);
        let new_focus = match key {
            "ArrowLeft" => {
                if shift {
                    positions[focus_index.saturating_sub(1)].clone()
                } else if !collapsed {
                    // Collapse to the selection start.
                    let r = current.as_ref().unwrap().borrow();
                    (r.start.clone(), r.start_offset)
                } else {
                    positions[focus_index.saturating_sub(1)].clone()
                }
            }
            "ArrowRight" => {
                if shift {
                    positions[(focus_index + 1).min(positions.len() - 1)].clone()
                } else if !collapsed {
                    let r = current.as_ref().unwrap().borrow();
                    (r.end.clone(), r.end_offset)
                } else {
                    positions[(focus_index + 1).min(positions.len() - 1)].clone()
                }
            }
            "Home" => positions[0].clone(),
            "End" => positions[positions.len() - 1].clone(),
            _ => return,
        };
        if shift {
            let new_backward = crate::range::compare_points(
                &anchor.0, anchor.1, &new_focus.0, new_focus.1,
            ) > 0;
            let range = if new_backward {
                veyra_dom::live_range::new_live_range(
                    new_focus.0, new_focus.1, anchor.0, anchor.1,
                )
            } else {
                veyra_dom::live_range::new_live_range(
                    anchor.0, anchor.1, new_focus.0, new_focus.1,
                )
            };
            crate::selection::set_selection(&self.state, Some(range), new_backward);
        } else {
            crate::selection::set_selection(
                &self.state,
                Some(veyra_dom::live_range::new_live_range(
                    new_focus.0.clone(), new_focus.1, new_focus.0, new_focus.1,
                )),
                false,
            );
        }
    }

    /// M236: insert text at the contenteditable caret
    /// (replacing the selection), beforeinput/input on host.
    fn contenteditable_insert(&mut self, host: &NodeRef, text: &str, input_type: &str) {
        let prevented = !self.dispatch_input_event(
            host,
            "beforeinput",
            InputEventInit {
                cancelable: true,
                data: if input_type == "insertText" {
                    Some(text.to_string())
                } else {
                    None
                },
                input_type: input_type.to_string(),
                ..InputEventInit::default()
            },
        );
        if prevented {
            return;
        }
        // Delete the current selection contents first.
        if let Some(range) = crate::selection::current_range(&self.state) {
            let collapsed = {
                let r = range.borrow();
                Rc::ptr_eq(&r.start, &r.end) && r.start_offset == r.end_offset
            };
            if !collapsed {
                crate::selection::delete_range_contents(&mut self.context, &self.state, &range);
            }
        }
        let caret = crate::selection::current_range(&self.state)
            .map(|range| {
                let r = range.borrow();
                (r.start.clone(), r.start_offset)
            })
            .unwrap_or_else(|| (host.clone(), 0));
        let (node, offset) = caret;
        let new_offset = offset + veyra_dom::live_range::utf16_len(text);
        if matches!(node.borrow().kind, veyra_dom::NodeKind::Text(_)) {
            veyra_dom::live_range::on_replace_data(
                &node,
                offset,
                0,
                veyra_dom::live_range::utf16_len(text),
            );
            if let veyra_dom::NodeKind::Text(data) = &mut node.borrow_mut().kind {
                let head = veyra_dom::live_range::slice_utf16(data, 0, offset);
                let tail = veyra_dom::live_range::slice_utf16(data, offset, usize::MAX);
                *data = format!("{head}{text}{tail}");
            }
            crate::selection::set_selection(
                &self.state,
                Some(veyra_dom::live_range::new_live_range(
                    node.clone(), new_offset, node, new_offset,
                )),
                false,
            );
        } else {
            // Caret on an element boundary: insert a text node.
            let text_node = veyra_dom::Node::text(text);
            let reference = node.borrow().children.get(offset).cloned();
            let _ = veyra_dom::insert_before(&node, text_node.clone(), reference.as_ref());
            let len = veyra_dom::live_range::utf16_len(text);
            crate::selection::set_selection(
                &self.state,
                Some(veyra_dom::live_range::new_live_range(
                    text_node.clone(), len, text_node, len,
                )),
                false,
            );
        }
        crate::bindings::mark_mutated(&self.state);
        self.dispatch_input_event(
            host,
            "input",
            InputEventInit {
                data: if input_type == "insertText" {
                    Some(text.to_string())
                } else {
                    None
                },
                input_type: input_type.to_string(),
                ..InputEventInit::default()
            },
        );
    }

    /// M236: Backspace/Delete in contenteditable.
    fn contenteditable_delete(&mut self, host: &NodeRef, backward: bool) {
        let input_type = if backward {
            "deleteContentBackward"
        } else {
            "deleteContentForward"
        };
        let prevented = !self.dispatch_input_event(
            host,
            "beforeinput",
            InputEventInit {
                cancelable: true,
                input_type: input_type.to_string(),
                ..InputEventInit::default()
            },
        );
        if prevented {
            return;
        }
        if let Some(range) = crate::selection::current_range(&self.state) {
            let collapsed = {
                let r = range.borrow();
                Rc::ptr_eq(&r.start, &r.end) && r.start_offset == r.end_offset
            };
            if collapsed {
                // Extend one char in the delete direction.
                self.contenteditable_caret(
                    host,
                    if backward { "ArrowLeft" } else { "ArrowRight" },
                    true,
                );
            }
            if let Some(range) = crate::selection::current_range(&self.state) {
                let still_collapsed = {
                    let r = range.borrow();
                    Rc::ptr_eq(&r.start, &r.end) && r.start_offset == r.end_offset
                };
                if !still_collapsed {
                    crate::selection::delete_range_contents(
                        &mut self.context,
                        &self.state,
                        &range,
                    );
                    crate::bindings::mark_mutated(&self.state);
                    self.dispatch_input_event(
                        host,
                        "input",
                        InputEventInit {
                            input_type: input_type.to_string(),
                            ..InputEventInit::default()
                        },
                    );
                }
            }
        }
    }

    /// The key-event target: the focused element (any kind), or
    /// `<body>` when nothing is focused (the document root when
    /// there is no body).
    fn key_target(&self) -> Option<NodeRef> {
        if let Some(target) = self.state.borrow().shared.borrow().active_element.clone() {
            if crate::bindings::is_connected_node(&target) {
                return Some(target);
            }
        }
        let root = self.state.borrow().shared.borrow().document_root.clone();
        let body = get_elements_by_tag_name(&root, "body").into_iter().next();
        Some(body.unwrap_or(root))
    }

    /// Insert `text` at the caret of the focused editable
    /// element (CDP `Input.insertText`): `beforeinput`
    /// (`inputType: "insertText"`, cancelable) → replace the
    /// selection → `input`. Returns `false` (and inserts
    /// nothing) when there is no editable target or
    /// `beforeinput` was prevented.
    pub fn insert_text(&mut self, text: &str) -> bool {
        use crate::bindings::{ensure_input_state, set_input_state};
        let Some(target) = self.editable_target() else {
            return false;
        };
        let prevented = !self.dispatch_input_event(
            &target,
            "beforeinput",
            InputEventInit {
                cancelable: true,
                data: Some(text.to_string()),
                input_type: "insertText".to_string(),
                ..InputEventInit::default()
            },
        );
        if prevented {
            return false;
        }
        let mut state = ensure_input_state(&target, &self.state);
        replace_selection(&mut state, text);
        set_input_state(&target, &self.state, state);
        self.dispatch_input_event(
            &target,
            "input",
            InputEventInit {
                data: Some(text.to_string()),
                input_type: "insertText".to_string(),
                ..InputEventInit::default()
            },
        );
        true
    }

    /// Dispatch a CDP key event (M38): `keyDown` / `rawKeyDown`
    /// / `keyUp` / `char`. The CDP `modifiers` mask decodes as
    /// 1=Alt, 2=Ctrl, 4=Meta, 8=Shift. The sequence mirrors
    /// Chrome: `keydown` → (modifier keys stop here) →
    /// `keypress` for printable chars and Enter → `beforeinput`
    /// → edit → `input`; Backspace/Delete edit through
    /// `beforeinput` (`deleteContentBackward` /
    /// `deleteContentForward`); arrows/Home/End move the caret
    /// (Shift extends the selection); `Enter` in a
    /// single-line input, `Escape`, F-keys and friends dispatch
    /// `keydown` only — M227 Tab traverses focus, no form submit
    /// (plan §8). `char` inserts text without a key event.
    /// `keyCode` comes from the driver's
    /// `windowsVirtualKeyCode` — Veyra has no keyboard layout
    /// table of its own.
    pub fn dispatch_key_event(
        &mut self,
        kind: KeyEventKind,
        key: &str,
        code: &str,
        text: &str,
        vk_code: i32,
        location: i32,
        modifiers: u32,
    ) {
        use crate::bindings::{ensure_input_state, set_input_state};
        // M234: trusted activation-triggering input.
        if kind == KeyEventKind::KeyDown {
            mark_user_activation(&self.state);
        }
        if kind == KeyEventKind::Char {
            self.insert_text(text);
            return;
        }
        let Some(target) = self.key_target() else {
            return;
        };
        // M67: Shift applies to a single lowercase ASCII letter
        // the way Chrome does — `Shift` + `a` reports key "A"
        // and inserts "A" (the BiDi Gate 1 step 10 pin; the
        // same gap existed on the CDP path, ungated since
        // M38). The condition `text == key` keeps it to a
        // printable letter the caller did not already shift;
        // digits/punctuation shift mapping is a follow-up.
        let mut key_buf: Option<String> = None;
        let mut text_buf: Option<String> = None;
        if modifiers & 8 != 0 && text == key {
            if let Some(c) = key
                .chars()
                .next()
                .filter(|_| key.chars().count() == 1)
            {
                if c.is_ascii_lowercase() {
                    let up = c.to_ascii_uppercase().to_string();
                    key_buf = Some(up.clone());
                    text_buf = Some(up);
                }
            }
        }
        let key = key_buf.as_deref().unwrap_or(key);
        let text = text_buf.as_deref().unwrap_or(text);
        let base = KeyboardEventInit {
            key: key.to_string(),
            code: code.to_string(),
            key_code: vk_code,
            location,
            ctrl: modifiers & 2 != 0,
            shift: modifiers & 8 != 0,
            alt: modifiers & 1 != 0,
            meta: modifiers & 4 != 0,
            ..KeyboardEventInit::default()
        };
        if kind == KeyEventKind::KeyUp {
            self.dispatch_keyboard_event(&target, "keyup", base);
            return;
        }
        // keyDown / rawKeyDown.
        let prevented = !self.dispatch_keyboard_event(&target, "keydown", base.clone());
        if prevented {
            // A prevented `keydown` suppresses the keypress and
            // the default action (no insertion / deletion).
            return;
        }
        if matches!(key, "Shift" | "Control" | "Alt" | "Meta") {
            return;
        }
        // M227: Tab sequential focus navigation, trapped inside
        // the topmost modal when one is open (inert background).
        if key == "Tab" {
            let root = match crate::dialog_bindings::topmost_modal(&self.state) {
                Some(modal) => modal,
                None => self.state.borrow().shared.borrow().document_root.clone(),
            };
            let list = crate::dialog_bindings::sequential_focusables(&root);
            if !list.is_empty() {
                let current = self.state.borrow().shared.borrow().active_element.clone();
                let pos = current.and_then(|c| list.iter().position(|n| std::rc::Rc::ptr_eq(n, &c)));
                let next = match (pos, base.shift) {
                    (Some(i), false) => (i + 1) % list.len(),
                    (Some(i), true) => (i + list.len() - 1) % list.len(),
                    (None, false) => 0,
                    (None, true) => list.len() - 1,
                };
                crate::bindings::focus_element_visible(
                    &self.state,
                    &list[next].clone(),
                    &mut self.context,
                    Some(true),
                );
            }
            return;
        }
        // M222/M262: Escape closes the topmost top-layer
        // element: an auto/hint popover above the topmost
        // modal closes first; else the modal dialog through
        // the cancelable `cancel` event (spec close watcher).
        if key == "Escape" {
            // M263: fullscreen exits on Esc when it is the
            // topmost top-layer element.
            if let Some(fs) = crate::document_batch::topmost_fullscreen(&self.state) {
                let fs_seq = fs.borrow().fullscreen_top_seq;
                let pop_seq = crate::document_batch::topmost_popover(&self.state)
                    .map(|p| p.borrow().popover_top_seq).unwrap_or(0);
                let modal_seq2 = crate::dialog_bindings::topmost_modal(&self.state)
                    .map(|d| d.borrow().dialog_top_seq).unwrap_or(0);
                if fs_seq >= pop_seq && fs_seq >= modal_seq2 {
                    crate::document_batch::fullscreen_exit(&self.state);
                    return;
                }
            }
            let pop = crate::document_batch::topmost_popover(&self.state)
                .filter(|p| crate::document_batch::popover_kind(p) != Some("manual"));
            let modal_seq = crate::dialog_bindings::topmost_modal(&self.state)
                .map(|d| d.borrow().dialog_top_seq)
                .unwrap_or(0);
            if let Some(pop) = pop.filter(|p| p.borrow().popover_top_seq > modal_seq) {
                crate::document_batch::popover_hide(&pop, &self.state, &mut self.context);
            } else if let Some(dialog) = crate::dialog_bindings::topmost_modal(&self.state) {
                let not_prevented = crate::events::dispatch_js_event(
                    &mut self.context, &self.state, &dialog, "cancel", false, true,
                );
                if not_prevented {
                    crate::dialog_bindings::close_dialog(
                        &mut self.context, &self.state, &dialog, None,
                    );
                }
            }
            return;
        }
        // M236: Ctrl/Cmd+A select-all (input value,
        // contenteditable host, or body) with selectstart.
        if (base.ctrl || base.meta) && !base.alt && key.eq_ignore_ascii_case("a") {
            self.select_all(&target);
            return;
        }
        let editable = self.editable_target();
        let is_textarea = editable
            .as_ref()
            .map(|n| n.borrow().tag_name_lower().as_deref() == Some("textarea"))
            .unwrap_or(false);
        if key == "Enter" {
            // `keypress` (charCode 13) fires for Enter; the edit
            // is `insertLineBreak` in a textarea. In a
            // single-line input the M38 no-submit branch is
            // closed by M66: a prevented keypress submits
            // nothing, otherwise the implicit-submission rule
            // runs (the M38 "(plan §8)" follow-up).
            let mut press = base.clone();
            press.char_code = 13;
            let press_prevented = !self.dispatch_keyboard_event(&target, "keypress", press);
            let Some(editable) = editable else {
                if let Some(host) = self.contenteditable_host() {
                    self.contenteditable_insert(&host, "\n", "insertLineBreak");
                }
                return;
            };
            if !is_textarea {
                if !press_prevented {
                    crate::form::implicit_submit(&mut self.context, &self.state, &editable);
                }
                return;
            }
            let prevented = !self.dispatch_input_event(
                &editable,
                "beforeinput",
                InputEventInit {
                    cancelable: true,
                    input_type: "insertLineBreak".to_string(),
                    ..InputEventInit::default()
                },
            );
            if prevented {
                return;
            }
            veyra_dom::validity::mark_user_interacted(&editable);
            let mut state = ensure_input_state(&editable, &self.state);
            replace_selection(&mut state, "\n");
            set_input_state(&editable, &self.state, state);
            self.dispatch_input_event(
                &editable,
                "input",
                InputEventInit {
                    input_type: "insertLineBreak".to_string(),
                    ..InputEventInit::default()
                },
            );
            return;
        }
        if key == "Backspace" || key == "Delete" {
            let Some(editable) = editable else {
                if let Some(host) = self.contenteditable_host() {
                    self.contenteditable_delete(&host, key == "Backspace");
                }
                return;
            };
            let input_type = if key == "Backspace" {
                "deleteContentBackward"
            } else {
                "deleteContentForward"
            };
            let prevented = !self.dispatch_input_event(
                &editable,
                "beforeinput",
                InputEventInit {
                    cancelable: true,
                    input_type: input_type.to_string(),
                    ..InputEventInit::default()
                },
            );
            if prevented {
                return;
            }
            veyra_dom::validity::mark_user_interacted(&editable);
            let mut state = ensure_input_state(&editable, &self.state);
            let deleted = delete_selection_or_char(&mut state, key == "Backspace");
            if !deleted {
                return;
            }
            set_input_state(&editable, &self.state, state);
            self.dispatch_input_event(
                &editable,
                "input",
                InputEventInit {
                    input_type: input_type.to_string(),
                    ..InputEventInit::default()
                },
            );
            return;
        }
        if matches!(
            key,
            "ArrowLeft" | "ArrowRight" | "ArrowUp" | "ArrowDown" | "Home" | "End"
        ) {
            let Some(editable) = editable else {
                if let Some(host) = self.contenteditable_host() {
                    self.contenteditable_caret(&host, key, base.shift);
                }
                return;
            };
            let mut state = ensure_input_state(&editable, &self.state);
            move_caret(&mut state, key, base.shift, is_textarea);
            set_input_state(&editable, &self.state, state);
            crate::selection::queue_selectionchange(&self.state);
            return;
        }
        if !text.is_empty() {
            // One printable char: `keypress` (charCode = the
            // code point), then `beforeinput` → insert → `input`
            // on an editable target; on a non-editable target
            // the keypress is the whole story.
            let mut press = base.clone();
            press.char_code = text.chars().next().map(|c| c as i32).unwrap_or(0);
            self.dispatch_keyboard_event(&target, "keypress", press);
            let Some(editable) = editable else {
                if let Some(host) = self.contenteditable_host() {
                    if !base.ctrl && !base.meta {
                        self.contenteditable_insert(&host, text, "insertText");
                    }
                }
                return;
            };
            let prevented = !self.dispatch_input_event(
                &editable,
                "beforeinput",
                InputEventInit {
                    cancelable: true,
                    data: Some(text.to_string()),
                    input_type: "insertText".to_string(),
                    ..InputEventInit::default()
                },
            );
            if prevented {
                return;
            }
            veyra_dom::validity::mark_user_interacted(&editable);
            let mut state = ensure_input_state(&editable, &self.state);
            replace_selection(&mut state, text);
            set_input_state(&editable, &self.state, state);
            self.dispatch_input_event(
                &editable,
                "input",
                InputEventInit {
                    data: Some(text.to_string()),
                    input_type: "insertText".to_string(),
                    ..InputEventInit::default()
                },
            );
            return;
        }
        // Escape handled above; F-keys etc: keydown only.
    }

    /// Convert a Boa value to the host `JsValue`. Objects (including
    /// functions) get a fresh opaque id and are rooted in
    /// `__veyra_refs` so the id stays valid; M214 BigInt keeps
    /// its decimal string; Symbol is stringified.
    fn boa_to_host(&mut self, value: BoaValue) -> JsValue {
        if value.is_undefined() {
            return JsValue::Undefined;
        }
        if value.is_null() {
            return JsValue::Null;
        }
        if let Some(b) = value.as_boolean() {
            return JsValue::Bool(b);
        }
        if let Some(n) = value.as_number() {
            return JsValue::Number(n);
        }
        if let Some(s) = value.as_string() {
            return JsValue::String(s.to_std_string_lossy());
        }
        if let Some(big) = value.as_bigint() {
            return JsValue::BigInt(big.to_string());
        }
        if let Some(obj) = value.as_object() {
            let id = {
                let borrowed = self.state.borrow();
                let mut shared = borrowed.shared.borrow_mut();
                let id = shared.next_ref_id;
                shared.next_ref_id += 1;
                id
            };
            crate::bindings::store_in_refs(
                &self.state,
                &format!("__obj_{id}"),
                BoaValue::from(obj.clone()),
                &mut self.context,
            );
            return JsValue::Object(id);
        }
        // Symbol and anything else: stringify.
        match value.to_string(&mut self.context) {
            Ok(s) => JsValue::String(s.to_std_string_lossy()),
            Err(_) => JsValue::Undefined,
        }
    }
}

#[cfg(not(feature = "js"))]
impl BoaRuntime {
    /// Stub constructor: builds the (empty) host state only. No
    /// `Context` exists in this build, so no bindings are installed
    /// and no script can ever run.
    pub fn new(document: &Document) -> Result<Self, JsError> {
        let shared = Rc::new(RefCell::new(SharedDocState {
            document_root: document.root.clone(),
            document_url: document.url.clone(),
            ..SharedDocState::default()
        }));
        let state = Rc::new(RefCell::new(HostState::new(shared)));
        Ok(BoaRuntime {
            state,
            timezone: veyra_core::timezone::new_timezone_cell(),
            console_logs: Vec::new(),
            script_errors: Vec::new(),
        })
    }

    /// Stub constructor with an empty document (for `js-eval`).
    pub fn new_empty() -> Result<Self, JsError> {
        Self::new(&Document::new())
    }

    /// Stub sandbox constructor (M111): a fresh per-realm
    /// `HostState` over the same shared document. No `Context`
    /// exists in this build, so it can never run scripts.
    pub fn new_sandbox(shared: &Rc<RefCell<SharedDocState>>) -> Result<Self, JsError> {
        let state = Rc::new(RefCell::new(HostState::new(shared.clone())));
        Ok(BoaRuntime {
            state,
            timezone: veyra_core::timezone::new_timezone_cell(),
            console_logs: Vec::new(),
            script_errors: Vec::new(),
        })
    }

    /// Stub worker constructor (M120): same shape as the stub
    /// `new_sandbox` — a fresh per-realm `HostState` over the
    /// same shared document. No `Context` exists in this build,
    /// so it can never run scripts.
    pub fn new_worker(shared: &Rc<RefCell<SharedDocState>>) -> Result<Self, JsError> {
        let state = Rc::new(RefCell::new(HostState::new(shared.clone())));
        Ok(BoaRuntime {
            state,
            timezone: veyra_core::timezone::new_timezone_cell(),
            console_logs: Vec::new(),
            script_errors: Vec::new(),
        })
    }

    /// Always errors: JavaScript is disabled in this build.
    pub fn eval(&mut self, _source: &str, filename: &str) -> Result<JsValue, JsError> {
        Err(JsError::new(
            "JavaScript is disabled in this build (feature `js` off)",
        )
        .with_filename(filename))
    }

    /// M128 stub: no JS runs in this build, so there is never a
    /// thrown value — kept only so the executor compiles without
    /// the `js` feature.
    pub fn eval_with_thrown(
        &mut self,
        source: &str,
        filename: &str,
    ) -> (Result<JsValue, JsError>, Option<JsValue>) {
        (self.eval(source, filename), None)
    }

    /// M128 stub: no JS runs in this build, so there is nothing
    /// to report — kept only so the executor compiles without the
    /// `js` feature.
    pub fn report_window_error(&mut self, _err: &JsError, _thrown: Option<JsValue>) {}

    /// M108 stub: never callable in this build (no `eval` can
    /// have produced a value), so this is unreachable in
    /// practice — kept only so the executor compiles without
    /// the `js` feature.
    pub fn call_value_if_callable(
        &mut self,
        _value: JsValue,
        _filename: &str,
    ) -> Result<(), JsError> {
        Ok(())
    }

    /// Always errors: JavaScript is disabled in this build.
    pub fn eval_module(
        &mut self,
        _source: &str,
        url: &str,
    ) -> (Result<usize, JsError>, Option<JsValue>) {
        (
            Err(JsError::new(
                "JavaScript is disabled in this build (feature `js` off)",
            )
            .with_filename(url)),
            None,
        )
    }

    /// Always errors: JavaScript is disabled in this build.
    /// (M144 item 5 stub: the executor's `with_mode` call site
    /// compiles without the `js` feature.)
    pub fn eval_module_with_mode(
        &mut self,
        _source: &str,
        url: &str,
        _mode: Option<crate::CredentialsMode>,
    ) -> (Result<usize, JsError>, Option<JsValue>) {
        (
            Err(JsError::new(
                "JavaScript is disabled in this build (feature `js` off)",
            )
            .with_filename(url)),
            None,
        )
    }

    /// Always errors: JavaScript is disabled in this build.
    pub fn eval_module_cached(
        &mut self,
        _source: &str,
        url: &str,
    ) -> (Result<usize, JsError>, Option<JsValue>) {
        (
            Err(JsError::new(
                "JavaScript is disabled in this build (feature `js` off)",
            )
            .with_filename(url)),
            None,
        )
    }

    /// Always errors: JavaScript is disabled in this build.
    /// (M144 item 5 stub: the executor's `with_mode` call site
    /// compiles without the `js` feature.)
    pub fn eval_module_cached_with_mode(
        &mut self,
        _source: &str,
        url: &str,
        _mode: Option<crate::CredentialsMode>,
    ) -> (Result<usize, JsError>, Option<JsValue>) {
        (
            Err(JsError::new(
                "JavaScript is disabled in this build (feature `js` off)",
            )
            .with_filename(url)),
            None,
        )
    }

    /// Always errors: JavaScript is disabled in this build.
    pub fn parse_link_module(&mut self, _source: &str, url: &str) -> Result<(), JsError> {
        Err(JsError::new(
            "JavaScript is disabled in this build (feature `js` off)",
        )
        .with_filename(url))
    }

    /// Always errors: JavaScript is disabled in this build.
    pub fn eval_module_exports(
        &mut self,
        _source: &str,
        url: &str,
    ) -> Result<Vec<(String, JsValue)>, JsError> {
        Err(JsError::new(
            "JavaScript is disabled in this build (feature `js` off)",
        )
        .with_filename(url))
    }

    /// No jobs exist without a runtime.
    pub fn drain_jobs(&mut self) -> usize {
        0
    }

    /// No timers exist without a runtime.
    pub fn tick(&mut self, _now: Instant) -> usize {
        0
    }

    /// No clock exists without a runtime (M114 stub).
    pub fn refresh_now(&mut self) {}

    /// Rust-only dispatch: no JS listeners can exist in this build.
    pub fn dispatch_event(
        &mut self,
        target: &NodeRef,
        event_type: &str,
        bubbles: bool,
        cancelable: bool,
    ) -> bool {
        let mut event = veyra_dom::Event::new(event_type);
        event.bubbles = bubbles;
        event.cancelable = cancelable;
        veyra_dom::dispatch_event(target, event)
    }

    /// Dispatch a `click` event (bubbles, cancelable) at `target`.
    pub fn dispatch_click(&mut self, target: &NodeRef) -> bool {
        self.dispatch_event(target, "click", true, true)
    }

    /// Stub (M229): no JS listeners in any realm.
    pub fn dispatch_event_isolated(
        &mut self,
        _target: &NodeRef,
        _event_type: &str,
        _bubbles: bool,
        _cancelable: bool,
    ) -> bool {
        true
    }

    /// Stub (M195): no JS, no file selection — honest error,
    /// same message as the real path's validation. Kept so
    /// the engine compiles without the `js` feature.
    pub fn set_input_files(
        &mut self,
        _target: &NodeRef,
        _files: Vec<SelectedFile>,
    ) -> Result<(), String> {
        Err("node is not a file input element".to_string())
    }

    /// Stub (M126): no-op — focus state is only observable
    /// through JS (`document.activeElement`, `focus` events),
    /// and no JS can run in this build. Kept so the engine
    /// compiles without the `js` feature.
    pub fn focus_node(&mut self, _target: &NodeRef) {}

    /// Stub (M153): no active element can exist without JS —
    /// the real accessor lives in the `js` impl block next to
    /// `focus_node`. Kept so the AX builder compiles without
    /// the `js` feature (the `focused` property is then
    /// always false, as the plan §5 already allowed).
    pub fn active_element_node(&self) -> Option<NodeRef> {
        None
    }

    /// Rust-only dispatch (M37): no JS listeners can exist in
    /// this build, so the mouse coordinates / button / detail
    /// have no observer — the plain Rust event still runs, like
    /// `dispatch_event` above.
    pub fn dispatch_mouse_event(
        &mut self,
        target: &NodeRef,
        event_type: &str,
        init: MouseEventInit,
    ) -> bool {
        let _ = init;
        self.dispatch_event(target, event_type, true, true)
    }

    /// Rust-only dispatch (M40): no JS listeners can exist in
    /// this build, so the touch lists have no observer — the
    /// plain Rust event still runs, like `dispatch_event` above.
    pub fn dispatch_touch_event(
        &mut self,
        target: &NodeRef,
        event_type: &str,
        init: TouchEventInit,
    ) -> bool {
        let _ = init;
        self.dispatch_event(target, event_type, true, true)
    }

    /// Stub (M57): no JS listeners exist in this build, and
    /// `popstate` targets the window (no node to dispatch at),
    /// so there is nothing to run.
    pub fn dispatch_popstate(&mut self, _state_value: Option<&IdbValue>) -> bool {
        false
    }

    /// Stub (M102): same shape as `dispatch_popstate` — no JS
    /// listeners exist in this build, so there is nothing to
    /// run.
    pub fn dispatch_hashchange(&mut self, _old_url: &str, _new_url: &str) -> bool {
        false
    }

/// Stub (M181): same shape as `dispatch_popstate`.
    pub fn dispatch_page_transition(&mut self, _kind: &str, _persisted: bool) -> bool {
        false
    }

    /// Stub (M110): same shape as `dispatch_hashchange` — no JS
    /// listeners exist in this build, so there is nothing to
    /// run.
    pub fn dispatch_dom_content_loaded(&mut self) -> bool {
        false
    }

    /// Stub (M110): same shape as `dispatch_hashchange`.
    pub fn dispatch_load(&mut self) -> bool {
        false
    }

    /// Stub (M119): same shape as `dispatch_load`.
    pub fn dispatch_load_in_sandbox(&mut self) -> bool {
        false
    }

    /// Stub (M110): same shape as `dispatch_hashchange`.
    pub fn dispatch_readystatechange(&mut self) -> bool {
        false
    }

    /// Stub (M38): no JS listeners exist in this build, so there
    /// is no editable target and no text to insert.
    pub fn insert_text(&mut self, _text: &str) -> bool {
        false
    }

    /// Stub (M38): no JS listeners exist in this build.
    pub fn dispatch_key_event(
        &mut self,
        _kind: KeyEventKind,
        _key: &str,
        _code: &str,
        _text: &str,
        _vk_code: i32,
        _location: i32,
        _modifiers: u32,
    ) {
    }

    /// No objects exist without a runtime.
    pub fn is_node_object(&mut self, _id: JsObjectId) -> bool {
        false
    }

    /// No objects exist without a runtime.
    pub fn object_exists(&mut self, _id: JsObjectId) -> bool {
        false
    }

    /// Always errors: JavaScript is disabled in this build.
    pub fn node_for_object_id(&mut self, _id: JsObjectId) -> Result<NodeRef, JsError> {
        Err(JsError::new(
            "JavaScript is disabled in this build (feature `js` off)",
        ))
    }

    /// Always errors: JavaScript is disabled in this build.
    pub fn object_id_for_node(&mut self, _node: &NodeRef) -> Result<JsObjectId, JsError> {
        Err(JsError::new(
            "JavaScript is disabled in this build (feature `js` off)",
        ))
    }

    /// Always errors: JavaScript is disabled in this build.
    pub fn object_properties(
        &mut self,
        _id: JsObjectId,
        _own_only: bool,
    ) -> Result<Vec<ObjectProperty>, JsError> {
        Err(JsError::new(
            "JavaScript is disabled in this build (feature `js` off)",
        ))
    }

    /// No refs exist without a runtime.
    pub fn release_object(&mut self, _id: JsObjectId) {}
}

impl JsRuntime for BoaRuntime {
    fn eval(&mut self, source: &str, filename: &str) -> Result<JsValue, JsError> {
        BoaRuntime::eval(self, source, filename)
    }

    // Gated like `serialize_object` below: in the stub build there
    // is no inherent `eval_awaited` / `call_function_on`, so an
    // unconditional delegation here would resolve to this very
    // trait method and recurse forever (stack overflow). Without
    // the override the trait defaults apply instead: `eval_awaited`
    // falls back to plain `eval`, `call_function_on` returns the
    // disabled error.
    #[cfg(feature = "js")]
    fn eval_awaited(
        &mut self,
        source: &str,
        filename: &str,
        wait: Option<Duration>,
    ) -> Result<JsValue, JsError> {
        BoaRuntime::eval_awaited(self, source, filename, wait)
    }

    #[cfg(feature = "js")]
    fn call_function_on(
        &mut self,
        function_source: &str,
        this_object: Option<JsObjectId>,
        args: &[CallArgument],
        await_promise: bool,
        wait: Option<Duration>,
    ) -> Result<JsValue, JsError> {
        BoaRuntime::call_function_on(self, function_source, this_object, args, await_promise, wait)
    }

    // Gated: in the stub build there is no inherent
    // `serialize_object`, so the trait default (`None`) applies
    // there. (An unconditional delegation like the one above for
    // `call_function_on` would resolve to this very trait method
    // in the stub build and recurse forever.)
    #[cfg(feature = "js")]
    fn serialize_object(
        &mut self,
        id: JsObjectId,
        max_depth: u32,
    ) -> Option<SerializedValue> {
        BoaRuntime::serialize_object(self, id, max_depth)
    }

    fn drain_jobs(&mut self) -> usize {
        BoaRuntime::drain_jobs(self)
    }

    fn console_logs(&self) -> &[ConsoleEntry] {
        BoaRuntime::console_logs(self)
    }

    fn clear_console(&mut self) {
        BoaRuntime::clear_console(self)
    }
}

#[cfg(all(test, feature = "js"))]
mod tests {
    use super::*;
    use veyra_core::VEYRA_USER_AGENT;
    use veyra_dom::get_element_by_id;
    use veyra_html::parse_document;

    fn runtime_for(html: &str) -> BoaRuntime {
        BoaRuntime::new(&parse_document(html).document).expect("runtime creation")
    }

    fn eval(rt: &mut BoaRuntime, src: &str) -> JsValue {
        rt.eval(src, "test").expect("eval succeeds")
    }

    fn eval_str(rt: &mut BoaRuntime, src: &str) -> String {
        match eval(rt, src) {
            JsValue::String(s) => s,
            other => panic!("expected a string from {src:?}, got {other:?}"),
        }
    }

    fn eval_num(rt: &mut BoaRuntime, src: &str) -> f64 {
        match eval(rt, src) {
            JsValue::Number(n) => n,
            other => panic!("expected a number from {src:?}, got {other:?}"),
        }
    }

    fn eval_bool(rt: &mut BoaRuntime, src: &str) -> bool {
        match eval(rt, src) {
            JsValue::Bool(b) => b,
            other => panic!("expected a bool from {src:?}, got {other:?}"),
        }
    }

    // M222: dialog showModal/close/returnValue + InvalidStateError.
    #[test]
    fn m222_dialog_show_modal_close() {
        let mut rt = runtime_for(
            "<html><body><dialog id=d><button id=b>ok</button></dialog></body></html>",
        );
        assert_eq!(
            eval_str(&mut rt, "var d=document.getElementById('d'); d.showModal(); d.open+':'+document.activeElement.id"),
            "true:b"
        );
        assert_eq!(
            eval_str(&mut rt, "try{document.getElementById('d').showModal();'no'}catch(e){e.name}"),
            "InvalidStateError"
        );
        assert_eq!(
            eval_str(&mut rt, "d.close('yes'); d.open+':'+d.returnValue"),
            "false:yes"
        );
    }

    // M202: CSP without 'unsafe-eval' blocks page eval /
    // Function / string timers with EvalError, while the
    // automation path (rt.eval itself) keeps working; with
    // 'unsafe-eval' all three work, incl. direct-eval scope.
    #[test]
    fn m202_csp_eval_blocked_and_allowed() {
        let policy = |v: &str| {
            veyra_core::DocumentPolicy::from_headers(&[(
                "content-security-policy".to_string(),
                v.to_string(),
            )])
        };
        let mut rt = BoaRuntime::new_empty().unwrap();
        rt.set_document_policy(policy("script-src 'self'"), None);
        // Automation evaluate is not page eval.
        assert_eq!(eval_num(&mut rt, "1 + 1"), 2.0);
        for src in [
            "eval('1 + 1')",
            "(0, eval)('1 + 1')",
            "new Function('return 1')()",
            "Function('return 1')()",
            "(() => {}).constructor('return 1')()",
            "(async () => {}).constructor('return 1')",
            "setTimeout('1 + 1', 0)",
            "setInterval('1 + 1', 0)",
        ] {
            let out = eval_str(
                &mut rt,
                &format!(
                    "try {{ {src}; 'no-throw' }} catch (e) {{ e.name }}"
                ),
            );
            assert_eq!(out, "EvalError", "{src}");
        }
        // Violation reports queued (eval stub + string timers).
        assert!(!rt.take_csp_reports().is_empty());

        let mut rt = BoaRuntime::new_empty().unwrap();
        rt.set_document_policy(
            policy("script-src 'self' 'unsafe-eval'"),
            None,
        );
        assert_eq!(eval_num(&mut rt, "eval('1 + 1')"), 2.0);
        // Direct eval sees local scope (intrinsic untouched).
        assert_eq!(
            eval_num(&mut rt, "(() => { const x = 41; return eval('x + 1'); })()"),
            42.0
        );
        assert_eq!(
            eval_num(&mut rt, "new Function('return 7')()"),
            7.0
        );
        // String timer compiles and fires.
        eval(&mut rt, "window.__st = 0; setTimeout('window.__st = 5', 10);");
        let t0 = Instant::now();
        assert_eq!(rt.tick(t0 + Duration::from_millis(20)), 1);
        assert_eq!(eval_num(&mut rt, "window.__st"), 5.0);

        // No CSP at all: string timer works too.
        let mut rt = BoaRuntime::new_empty().unwrap();
        eval(&mut rt, "window.__st = 0; setTimeout('window.__st = 3', 10);");
        assert_eq!(rt.tick(Instant::now() + Duration::from_millis(20)), 1);
        assert_eq!(eval_num(&mut rt, "window.__st"), 3.0);
    }

    #[test]
    fn eval_arithmetic_and_closures() {
        let mut rt = BoaRuntime::new_empty().unwrap();
        assert_eq!(eval(&mut rt, "1 + 2"), JsValue::Number(3.0));
        assert_eq!(
            eval(&mut rt, "const add = (a, b) => a + b; add(20, 22)"),
            JsValue::Number(42.0)
        );
        assert_eq!(
            eval(&mut rt, "class A { constructor() { this.x = 9; } } new A().x"),
            JsValue::Number(9.0)
        );
        assert_eq!(
            eval(&mut rt, "`hello ${1 + 1}`"),
            JsValue::String("hello 2".to_string())
        );
    }

    #[test]
    fn eval_exception_becomes_js_error() {
        let mut rt = BoaRuntime::new_empty().unwrap();
        let err = rt.eval("throw new Error('boom')", "test").unwrap_err();
        assert!(err.message.contains("boom"), "message: {}", err.message);
        assert_eq!(err.filename.as_deref(), Some("test"));
        // The engine is still alive after a throwing eval.
        assert_eq!(eval(&mut rt, "40 + 2"), JsValue::Number(42.0));
    }

    #[test]
    fn eval_syntax_error() {
        let mut rt = BoaRuntime::new_empty().unwrap();
        let err = rt.eval("const x = ;", "test").unwrap_err();
        assert!(!err.message.is_empty());
    }

    /// M139: a direct parse error reports its REAL position —
    /// Boa's message carries `at line 1, col 11 (native)` and
    /// `boa_error_to_js` extracts it via shape (3). The page
    /// path (`run_scripts` → `eval_with_thrown`) uses the same
    /// function, so the CDP `Runtime.exceptionThrown` event for
    /// a page `<script>` syntax error carries (2, 10) 0-based
    /// (audit probe `m131-audit-probe-cdp.log`).
    #[test]
    fn eval_syntax_error_reports_real_position() {
        let mut rt = BoaRuntime::new_empty().unwrap();
        let err = rt.eval("const x = ;", "test").unwrap_err();
        assert_eq!(err.line, Some(1), "message: {}", err.message);
        assert_eq!(err.column, Some(11), "message: {}", err.message);
    }

    /// M139: a promise rejection whose reason is an Error
    /// object reports the throw site — `settle_if_done` used
    /// to drop the reason's `.stack` and always report (0,0).
    /// The `new Error` call site is the `new` keyword (col 16
    /// in this source); the stack's first frame is that site.
    #[test]
    fn awaited_rejection_with_error_reason_reports_position() {
        let mut rt = BoaRuntime::new_empty().unwrap();
        let err = rt
            .eval_awaited("Promise.reject(new Error('boom'))", "test", None)
            .unwrap_err();
        assert_eq!(err.line, Some(1), "message: {}", err.message);
        assert!(err.column.is_some(), "message: {}", err.message);
    }

    /// M139: a module that throws a PRIMITIVE reason reports
    /// (None, None) — honestly (0,0). No `.stack` exists to
    /// extract from (audit probe `m131-audit-probe.log` C).
    /// This pins the (0,0) in the battery, not just the raw
    /// gates (M131 check 5).
    #[test]
    fn module_primitive_reason_reports_no_position() {
        let mut rt = BoaRuntime::new_empty().unwrap();
        let (result, _thrown) =
            rt.eval_module("throw 'prim-reason';", "http://example.com/mod.mjs");
        let err = result.unwrap_err();
        assert_eq!(err.line, None, "message: {}", err.message);
        assert_eq!(err.column, None, "message: {}", err.message);
    }

    #[test]
    fn async_await_and_queue_microtask_drain() {
        let mut rt = BoaRuntime::new_empty().unwrap();
        eval(&mut rt, "let r = 0;");
        eval(
            &mut rt,
            "async function f() { return 42; } f().then(v => { r = v; });",
        );
        rt.drain_jobs();
        assert_eq!(eval_num(&mut rt, "r"), 42.0);

        eval(&mut rt, "let m = 0; queueMicrotask(() => { m = 7; });");
        let drained = rt.drain_jobs();
        assert!(drained >= 1, "drained: {drained}");
        assert_eq!(eval_num(&mut rt, "m"), 7.0);
    }

    #[test]
    fn console_captures_all_levels_in_order() {
        let mut rt = BoaRuntime::new_empty().unwrap();
        eval(
            &mut rt,
            "console.log('a', 1); console.info('b'); console.warn('c'); console.error('d');",
        );
        let logs = rt.console_logs();
        assert_eq!(logs.len(), 4);
        assert_eq!(logs[0].level, ConsoleLevel::Log);
        assert_eq!(logs[0].message, "a 1");
        assert_eq!(logs[1].level, ConsoleLevel::Info);
        assert_eq!(logs[1].message, "b");
        assert_eq!(logs[2].level, ConsoleLevel::Warn);
        assert_eq!(logs[3].level, ConsoleLevel::Error);
        rt.clear_console();
        assert!(rt.console_logs().is_empty());
    }

    #[test]
    fn timers_timeout_fires_once() {
        let mut rt = BoaRuntime::new_empty().unwrap();
        let t0 = Instant::now();
        // Anchor the runtime's timer clock explicitly: `setTimeout`
        // schedules against `HostState.now`, which is set when the
        // runtime is created — and creation can take >50 ms under
        // parallel load (a full `boa_gc` sweep), which made the
        // first `tick(t0 + 50ms)` below fire the 100 ms timer and
        // fail the test ~20% of runs. `tick` sets `state.now`,
        // so this tick makes `due == t0 + 100ms` exact instead of
        // approximate. No timer is scheduled yet, so it fires 0.
        assert_eq!(rt.tick(t0), 0);
        eval(&mut rt, "let n = 0; setTimeout(() => { n += 1; }, 100);");
        assert_eq!(rt.tick(t0 + Duration::from_millis(50)), 0);
        assert_eq!(eval_num(&mut rt, "n"), 0.0);
        assert_eq!(rt.tick(t0 + Duration::from_millis(150)), 1);
        assert_eq!(eval_num(&mut rt, "n"), 1.0);
        assert_eq!(rt.tick(t0 + Duration::from_millis(500)), 0);
        assert_eq!(eval_num(&mut rt, "n"), 1.0);
    }

    #[test]
    fn timers_interval_repeats_and_clear_cancels() {
        let mut rt = BoaRuntime::new_empty().unwrap();
        let t0 = Instant::now();
        eval(&mut rt, "let n = 0; const id = setInterval(() => { n += 1; }, 100);");
        assert_eq!(rt.tick(t0 + Duration::from_millis(100)), 1);
        assert_eq!(rt.tick(t0 + Duration::from_millis(200)), 1);
        assert_eq!(eval_num(&mut rt, "n"), 2.0);
        eval(&mut rt, "clearInterval(id);");
        assert_eq!(rt.tick(t0 + Duration::from_millis(300)), 0);
        assert_eq!(eval_num(&mut rt, "n"), 2.0);
    }

    #[test]
    fn timers_zero_interval_does_not_spin() {
        let mut rt = BoaRuntime::new_empty().unwrap();
        let t0 = Instant::now();
        eval(&mut rt, "let n = 0; setInterval(() => { n += 1; }, 0);");
        assert_eq!(rt.tick(t0), 1);
        assert_eq!(rt.tick(t0 + Duration::from_millis(1)), 1);
        assert_eq!(rt.tick(t0 + Duration::from_millis(2)), 1);
        assert_eq!(eval_num(&mut rt, "n"), 3.0);
    }

    // M114 §4.3(a): `refresh_now` is a clock set, not a tick —
    // it fires NO timers by itself.
    #[test]
    fn refresh_now_fires_no_timers() {
        let mut rt = BoaRuntime::new_empty().unwrap();
        eval(&mut rt, "let n = 0; setTimeout(() => { n += 1; }, 100);");
        rt.refresh_now();
        assert_eq!(eval_num(&mut rt, "n"), 0.0);
    }

    // M114 §4.3(b): a timer created AFTER the refresh has
    // `due == fresh_now + delay`, where `fresh_now` is read back
    // from `performance.now()` right after the refresh.
    #[test]
    fn refresh_now_anchors_post_refresh_timer_due() {
        let mut rt = BoaRuntime::new_empty().unwrap();
        rt.refresh_now();
        let perf_ms = eval_num(&mut rt, "performance.now()");
        let origin = rt.state.borrow().shared.borrow().time_origin;
        let fresh_now = origin + Duration::from_secs_f64(perf_ms / 1000.0);
        eval(&mut rt, "let n = 0; setTimeout(() => { n += 1; }, 100);");
        assert_eq!(rt.tick(fresh_now + Duration::from_millis(99)), 0);
        assert_eq!(eval_num(&mut rt, "n"), 0.0);
        assert_eq!(rt.tick(fresh_now + Duration::from_millis(100)), 1);
        assert_eq!(eval_num(&mut rt, "n"), 1.0);
    }

    #[test]
    fn timers_throwing_callback_records_error_and_engine_lives() {
        let mut rt = BoaRuntime::new_empty().unwrap();
        let t0 = Instant::now();
        eval(&mut rt, "setTimeout(() => { throw new Error('timer boom'); }, 10);");
        assert_eq!(rt.tick(t0 + Duration::from_millis(20)), 1);
        assert_eq!(rt.script_errors().len(), 1);
        assert!(rt.script_errors()[0].message.contains("timer boom"));
        assert_eq!(eval(&mut rt, "1 + 1"), JsValue::Number(2.0));
    }

    #[test]
    fn timer_throw_reports_window_error_event_once() {
        // M176 (chain item 20): a timer throw fires the window
        // `error` event (real `ErrorEvent`, bare message,
        // identical thrown object, cancelable) AND the
        // 5-argument `onerror` call — while the script error is
        // still recorded exactly once.
        let mut rt = runtime_for("<html><body></body></html>");
        let t0 = Instant::now();
        eval(
            &mut rt,
            "window.__errs = []; window.__args = null; \
             window.addEventListener('error', (e) => window.__errs.push(e)); \
             window.onerror = function(m, s, l, c, e) { window.__args = [m, typeof s, typeof l, typeof c, e === window.__thrown]; }; \
             window.__thrown = new Error('timer boom'); \
             setTimeout(() => { throw window.__thrown; }, 10);",
        );
        assert_eq!(rt.tick(t0 + Duration::from_millis(20)), 1);
        assert_eq!(rt.script_errors().len(), 1);
        assert_eq!(
            eval_str(
                &mut rt,
                "(() => { const e = window.__errs[0]; return [window.__errs.length, e instanceof ErrorEvent, e.message, e.error === window.__thrown, e.cancelable].join(','); })()"
            ),
            "1,true,timer boom,true,true"
        );
        assert_eq!(
            eval_str(&mut rt, "window.__args.join(',')"),
            "timer boom,string,number,number,true"
        );
    }

    #[test]
    fn listener_and_inline_throws_report_and_dispatch_continues() {
        // M176: an `addEventListener` throw reports at the
        // window and sibling listeners still run; an inline
        // handler throw reports the same way.
        let mut rt = runtime_for(
            "<html><body><button id=\"b\" onclick=\"throw new Error('inline boom')\">x</button></body></html>",
        );
        eval(
            &mut rt,
            "window.__msgs = []; window.__sibling = 0; \
             window.addEventListener('error', (e) => window.__msgs.push(e.message)); \
             const b = document.getElementById('b'); \
             b.addEventListener('click', () => { throw new Error('listener boom'); }); \
             b.addEventListener('click', () => { window.__sibling += 1; }); \
             b.click();",
        );
        assert_eq!(eval_str(&mut rt, "window.__msgs.join(',')"), "listener boom,inline boom");
        assert_eq!(eval_num(&mut rt, "window.__sibling"), 1.0);
        assert_eq!(rt.script_errors().len(), 2);
    }

    #[test]
    fn microtask_throw_reports_and_throwing_onerror_does_not_redispatch() {
        // M176: `queueMicrotask` throws report; a throwing
        // `onerror` handler records a script error and never
        // re-dispatches (the M175 re-entrancy guard).
        let mut rt = runtime_for("<html><body></body></html>");
        eval(
            &mut rt,
            "window.__n = 0; \
             window.addEventListener('error', () => { window.__n += 1; }); \
             window.onerror = () => { throw new Error('onerror boom'); }; \
             queueMicrotask(() => { throw new Error('micro boom'); });",
        );
        rt.drain_jobs();
        assert_eq!(eval_num(&mut rt, "window.__n"), 1.0);
        // micro boom + onerror boom, each recorded once.
        assert_eq!(rt.script_errors().len(), 2);
        assert_eq!(eval(&mut rt, "1 + 1"), JsValue::Number(2.0));
    }

    #[test]
    fn timers_non_function_argument_is_type_error() {
        let mut rt = BoaRuntime::new_empty().unwrap();
        assert!(rt.eval("setTimeout(42, 10);", "test").is_err());
        assert!(rt.eval("queueMicrotask('x');", "test").is_err());
    }

    #[test]
    fn document_basics_and_wrapper_identity() {
        let mut rt = runtime_for(
            "<html><head><title>Hi</title></head><body><p id=\"a\">hello</p></body></html>",
        );
        assert_eq!(eval_str(&mut rt, "document.title"), "Hi");
        assert_eq!(
            eval_str(&mut rt, "document.getElementById('a').textContent"),
            "hello"
        );
        assert!(eval_bool(
            &mut rt,
            "document.getElementById('a') === document.getElementById('a')"
        ));
        assert!(eval_bool(&mut rt, "window === globalThis"));
        assert!(eval_bool(&mut rt, "window.document === document"));
        assert_eq!(
            eval_str(&mut rt, "document.documentElement.tagName"),
            "HTML"
        );
        assert_eq!(eval_str(&mut rt, "document.body.tagName"), "BODY");
        assert_eq!(eval_num(&mut rt, "document.body.nodeType"), 1.0);
        assert_eq!(eval_str(&mut rt, "document.body.nodeName"), "BODY");
    }

    #[test]
    fn query_selector_uses_full_selectors() {
        let mut rt = runtime_for(
            "<html><body><div class=\"wrap\"><p class=\"a\">one</p><p class=\"b\">two</p></div></body></html>",
        );
        assert_eq!(
            eval_str(&mut rt, "document.querySelector('div > p.b').textContent"),
            "two"
        );
        assert_eq!(
            eval_num(&mut rt, "document.querySelectorAll('div p').length"),
            2.0
        );
        assert_eq!(
            eval_str(&mut rt, "document.querySelector('p:first-child').textContent"),
            "one"
        );
        assert_eq!(
            eval_str(&mut rt, "document.querySelector('.wrap p:nth-child(2)').textContent"),
            "two"
        );
        assert!(matches!(
            eval(&mut rt, "document.querySelector('span.nope')"),
            JsValue::Null
        ));
        assert!(rt.eval("document.querySelector('div | span');", "test").is_err());
    }

    #[test]
    fn dom_mutation_sets_mutated_flag() {
        let mut rt = runtime_for("<html><body><p id=\"a\">old</p></body></html>");
        assert!(!rt.take_mutated());
        eval(&mut rt, "document.getElementById('a').textContent = 'new';");
        assert!(rt.take_mutated());
        assert!(!rt.take_mutated());
        assert_eq!(
            eval_str(&mut rt, "document.getElementById('a').textContent"),
            "new"
        );
    }

    #[test]
    fn inner_html_round_trip_and_create_append() {
        let mut rt = runtime_for("<html><body><div id=\"a\"></div></body></html>");
        eval(
            &mut rt,
            "document.getElementById('a').innerHTML = '<b>bold</b> text';",
        );
        assert_eq!(
            eval_str(&mut rt, "document.getElementById('a').innerHTML"),
            "<b>bold</b> text"
        );
        eval(
            &mut rt,
            "const el = document.createElement('span'); el.textContent = 'x'; document.body.appendChild(el);",
        );
        assert_eq!(
            eval_num(&mut rt, "document.body.children.length"),
            2.0
        );
        assert_eq!(
            eval_str(&mut rt, "document.body.children[1].tagName"),
            "SPAN"
        );
        eval(
            &mut rt,
            "const t = document.createTextNode('!'); document.body.appendChild(t);",
        );
        assert_eq!(eval_str(&mut rt, "document.body.textContent"), "bold textx!");
    }

    /// M139: the `outerHTML` setter replaces the node with the
    /// parsed fragment's children (fragment context = the
    /// parent element).
    #[test]
    fn outer_html_setter_replaces_node() {
        let mut rt = runtime_for(
            "<html><body><div id=\"a\">old</div><span id=\"b\">keep</span></body></html>",
        );
        eval(
            &mut rt,
            "document.getElementById('a').outerHTML = '<p id=\"y\">hi</p>';",
        );
        assert!(eval_bool(
            &mut rt,
            "document.getElementById('a') === null"
        ));
        assert_eq!(
            eval_str(&mut rt, "document.getElementById('y').tagName"),
            "P"
        );
        assert_eq!(
            eval_str(&mut rt, "document.body.innerHTML"),
            "<p id=\"y\">hi</p><span id=\"b\">keep</span>"
        );
    }

    /// M139: setting `outerHTML` on a node with no parent is a
    /// no-op (spec) — no throw, no change.
    #[test]
    fn outer_html_setter_on_parentless_node_is_noop() {
        let mut rt = runtime_for("<html><body></body></html>");
        assert_eq!(
            eval_str(
                &mut rt,
                "const d = document.createElement('div'); d.textContent = 'x'; d.outerHTML = '<p>y</p>'; d.outerHTML;"
            ),
            "<div>x</div>"
        );
    }

    /// M139: setting `outerHTML` on a node whose parent is a
    /// Document throws `NoModificationAllowedError` (spec).
    #[test]
    fn outer_html_setter_on_document_child_throws() {
        let mut rt = runtime_for("<html><body></body></html>");
        assert_eq!(
            eval_str(
                &mut rt,
                "(() => { try { document.documentElement.outerHTML = '<p>x</p>'; return 'no-throw'; } catch (e) { return e.name; } })()"
            ),
            "NoModificationAllowedError"
        );
    }

    /// M175: `DOMException` constructor shape — defaults, a
    /// legacy name with its code, an unknown name (code 0),
    /// the `*_ERR` constants, and NOT-an-`Error`
    /// (`instanceof Error === false`).
    #[test]
    fn dom_exception_constructor_shape() {
        let mut rt = runtime_for("<html><body></body></html>");
        assert_eq!(
            eval_str(
                &mut rt,
                "(() => { const d = new DOMException(); return [d.name, d.message, d.code, d instanceof DOMException, d instanceof Error].join(','); })()"
            ),
            "Error,,0,true,false"
        );
        assert_eq!(
            eval_str(
                &mut rt,
                "(() => { const d = new DOMException('m', 'IndexSizeError'); return [d.name, d.message, d.code, d instanceof DOMException, d instanceof Error].join(','); })()"
            ),
            "IndexSizeError,m,1,true,false"
        );
        assert_eq!(
            eval_str(
                &mut rt,
                "(() => { const d = new DOMException('m', 'NoSuchError'); return [d.name, d.message, d.code].join(','); })()"
            ),
            "NoSuchError,m,0"
        );
        assert_eq!(
            eval_str(
                &mut rt,
                "DOMException.INDEX_SIZE_ERR + ',' + DOMException.DATA_CLONE_ERR + ',' + DOMException.SYNTAX_ERR"
            ),
            "1,25,12"
        );
        // The full legacy table through the public surface.
        assert_eq!(
            eval_str(
                &mut rt,
                "(() => { const names = ['IndexSizeError','DOMStringSizeError','HierarchyRequestError','WrongDocumentError','InvalidCharacterError','NoDataAllowedError','NoModificationAllowedError','NotFoundError','NotSupportedError','InUseAttributeError','InvalidStateError','SyntaxError','InvalidModificationError','NamespaceError','InvalidAccessError','ValidationError','TypeMismatchError','SecurityError','NetworkError','AbortError','URLMismatchError','QuotaExceededError','TimeoutError','InvalidNodeTypeError','DataCloneError']; return names.map((n, i) => new DOMException('', n).code === i + 1 ? '1' : '0').join(''); })()"
            ),
            "1111111111111111111111111"
        );
    }

    /// M175: `ErrorEvent` constructor shape — defaults, init
    /// round-trip, `instanceof Event` + `ErrorEvent`, and
    /// `EventInit` flags.
    #[test]
    fn error_event_constructor_shape() {
        let mut rt = runtime_for("<html><body></body></html>");
        assert_eq!(
            eval_str(
                &mut rt,
                "(() => { const e = new ErrorEvent('error'); return [e.message, e.filename, e.lineno, e.colno, e.error, e instanceof Event, e instanceof ErrorEvent, e.cancelable].join(','); })()"
            ),
            ",,0,0,,true,true,false"
        );
        assert_eq!(
            eval_str(
                &mut rt,
                "(() => { const err = new Error('x'); const e = new ErrorEvent('error', {message: 'm', filename: 'f.js', lineno: 3, colno: 7, error: err, bubbles: true, cancelable: true}); return [e.message, e.filename, e.lineno, e.colno, e.error === err, e.bubbles, e.cancelable].join(','); })()"
            ),
            "m,f.js,3,7,true,true,true"
        );
    }

    /// M175: a converted throw site throws a real
    /// `DOMException` — `classList.add("a b")` is
    /// `InvalidCharacterError`, `instanceof DOMException`
    /// true, `instanceof Error` false, message verbatim.
    /// (The empty token is a pure-JS `SyntaxError` by spec —
    /// see `validate_token` — and stays one.)
    #[test]
    fn class_list_add_whitespace_throws_dom_exception() {
        let mut rt = runtime_for("<html><body><div id=\"a\"></div></body></html>");
        assert_eq!(
            eval_str(
                &mut rt,
                "(() => { try { document.getElementById('a').classList.add('a b'); return 'no-throw'; } catch (e) { return [e.name, e.message, e.code, e instanceof DOMException, e instanceof Error].join(','); } })()"
            ),
            "InvalidCharacterError,The token provided contains ASCII whitespace.,5,true,false"
        );
    }

    /// M175: `AbortController.abort()`'s default reason is a
    /// real `AbortError` `DOMException`.
    #[test]
    fn abort_default_reason_is_dom_exception() {
        let mut rt = runtime_for("<html><body></body></html>");
        assert_eq!(
            eval_str(
                &mut rt,
                "(() => { const c = new AbortController(); c.abort(); const r = c.signal.reason; return [r.name, r.message, r instanceof DOMException, r instanceof Error].join(','); })()"
            ),
            "AbortError,The operation was aborted,true,false"
        );
    }

    #[test]
    fn attributes_and_class_name() {
        let mut rt = runtime_for("<html><body><div id=\"a\" class=\"x\"></div></body></html>");
        assert_eq!(eval_str(&mut rt, "document.getElementById('a').id"), "a");
        assert_eq!(
            eval_str(&mut rt, "document.getElementById('a').className"),
            "x"
        );
        eval(&mut rt, "document.getElementById('a').setAttribute('data-n', '5');");
        assert_eq!(
            eval_str(&mut rt, "document.getElementById('a').getAttribute('data-n')"),
            "5"
        );
        assert!(eval_bool(
            &mut rt,
            "document.getElementById('a').hasAttribute('data-n')"
        ));
        eval(&mut rt, "document.getElementById('a').className = 'y z';");
        assert_eq!(
            eval_num(&mut rt, "document.getElementsByClassName('y z').length"),
            1.0
        );
        assert_eq!(
            eval_num(&mut rt, "document.getElementsByClassName('y').length"),
            1.0
        );
        assert_eq!(
            eval_num(&mut rt, "document.getElementsByClassName('q').length"),
            0.0
        );
        assert!(matches!(
            eval(&mut rt, "document.getElementById('a').getAttribute('nope')"),
            JsValue::Null
        ));
    }

    #[test]
    fn title_setter_creates_title_element() {
        let doc = parse_document("<html><head></head><body></body></html>").document;
        let mut rt = BoaRuntime::new(&doc).unwrap();
        eval(&mut rt, "document.title = 'New Title';");
        assert_eq!(eval_str(&mut rt, "document.title"), "New Title");
        assert_eq!(doc.title(), "New Title");
    }

    #[test]
    fn unimplemented_web_apis_are_reference_errors() {
        let mut rt = BoaRuntime::new_empty().unwrap();
        // `fetch` and `URL` arrived in M8; `navigator` arrived
        // in M40 (minimal: only `maxTouchPoints` — see the
        // assertions below); `history` arrived in M52 (minimal:
        // only the `length` getter) and grew into the full JS
        // history API in M57 (see the assertions below);
        // everything else here is still unimplemented and must
        // stay a ReferenceError.
        // M234: `alert` arrived (auto-dismissed dialog);
        // `Notification` is still absent.
        for name in ["Notification"] {
            assert_eq!(
                eval_str(&mut rt, &format!("typeof {name}")),
                "undefined",
                "{name} must not exist"
            );
            let err = rt.eval(&format!("{name}('x');"), "test").unwrap_err();
            assert!(
                err.message.contains("ReferenceError") || err.message.contains("not defined"),
                "{name}: {}",
                err.message
            );
        }
        // No host-OS access either.
        for name in ["fs", "process", "require", "Buffer"] {
            assert_eq!(
                eval_str(&mut rt, &format!("typeof {name}")),
                "undefined",
                "{name} must not exist"
            );
        }
        // `navigator` exists since M40; since M134 it has three
        // getters — `maxTouchPoints`, `userAgent` (the ONE shared
        // identity), and `platform` — nothing else. Never fake the rest.
        assert_eq!(
            eval_str(&mut rt, "typeof navigator"),
            "object",
            "navigator exists"
        );
        // `history` exists since M52; since M57 it is the full
        // JS history API — `length`, `state` (null here: the
        // empty runtime has no engine tab behind it),
        // `scrollRestoration` (`"auto"`), and the five methods.
        // Calling a method in the empty runtime only queues a
        // deferred action (no engine drains it), so it is a
        // no-op, never a throw.
        assert_eq!(
            eval_str(&mut rt, "typeof history"),
            "object",
            "history exists"
        );
        assert_eq!(
            eval_str(&mut rt, "typeof history.length"),
            "number",
            "history.length is a number"
        );
        assert_eq!(
            eval_str(&mut rt, "String(history.length)"),
            "0",
            "history.length is 0 in the empty runtime"
        );
        assert_eq!(
            eval_str(&mut rt, "String(history.state)"),
            "null",
            "history.state is null in the empty runtime"
        );
        assert_eq!(
            eval_str(&mut rt, "history.scrollRestoration"),
            "auto",
            "history.scrollRestoration is auto in the empty runtime"
        );
        for name in ["back", "forward", "go", "pushState", "replaceState"] {
            assert_eq!(
                eval_str(&mut rt, &format!("typeof history.{name}")),
                "function",
                "history.{name} exists since M57"
            );
        }
        assert_eq!(
            eval_str(&mut rt, "typeof navigator.maxTouchPoints"),
            "number",
            "navigator.maxTouchPoints exists"
        );
        // M134: `userAgent` exists — the ONE shared identity,
        // byte-identical to the wire UA; `platform` exists too.
        assert_eq!(
            eval_str(&mut rt, "navigator.userAgent"),
            VEYRA_USER_AGENT,
            "navigator.userAgent is the wire string"
        );
        assert_eq!(
            eval_str(&mut rt, "typeof navigator.platform"),
            "string",
            "navigator.platform exists since M134"
        );
    }

    #[test]
    fn location_is_read_only() {
        let mut rt = BoaRuntime::new_empty().unwrap();
        assert_eq!(eval_str(&mut rt, "location.href"), "about:blank");
        // Sloppy-mode assignment is silently ignored.
        eval(&mut rt, "location.href = 'https://example.com';");
        assert_eq!(eval_str(&mut rt, "location.href"), "about:blank");
    }

    /// A runtime bound to a document at `http://example.com/page.html`.
    fn runtime_at_example(html: &str) -> BoaRuntime {
        let mut doc = parse_document(html).document;
        doc.url = Some("http://example.com/page.html".to_string());
        BoaRuntime::new(&doc).unwrap()
    }

    /// Install a canned fetch hook: `/api/data` → 200 JSON-ish,
    /// `/gone` → 404, anything else → error. Records the calls it
    /// receives (url, method, headers, credentials mode) in `seen`.
    /// M140: the recorded tuple gains the mode (4th element).
    fn canned_hook(
        seen: Rc<RefCell<Vec<(String, String, Vec<(String, String)>, CredentialsMode)>>> ,
    ) -> FetchHook {
        Rc::new(
            move |url: &str,
                  method: &str,
                  headers: &[(String, String)],
                  _body: Option<&[u8]>,
                  credentials: CredentialsMode| {
                seen.borrow_mut().push((
                    url.to_string(),
                    method.to_string(),
                    headers.to_vec(),
                    credentials,
                ));
            match url {
                "http://example.com/api/data" => Ok(FetchResult {
                    status: 200,
                    headers: vec![("Content-Type".to_string(), "application/json".to_string())],
                    body: b"{\"a\":1}".to_vec(),
                    final_url: url.to_string(),
                    redirected: false,
                }),
                "http://example.com/gone" => Ok(FetchResult {
                    status: 404,
                    headers: vec![],
                    body: b"nope".to_vec(),
                    final_url: url.to_string(),
                    redirected: false,
                }),
                _ => Err("network down".to_string()),
            }
        })
    }


    /// Install a canned CORS fetch hook for `http://other.com/*`
    /// (cross-origin from the `example.com` document) plus the
    /// same-origin `/api/data`. Records every call (url, method,
    /// headers, credentials mode) in `seen`. M140: the recorded
    /// tuple gains the mode (4th element). The canned responses
    /// are the gate fixture in miniature: `/allow` (ACAO `*`, an
    /// exposed and a hidden header), `/deny` (no ACAO),
    /// `/origin-allow` / `/origin-other` (specific origins),
    /// `/put` + `/put-deny` (preflight allow/deny), `/headers` +
    /// `/headers-deny` (Allow-Headers allow/deny), `/cred-wild` +
    /// `/cred` (credentials matrix), `/notmodified` (304, no ACAO).
    fn cors_canned_hook(
        seen: Rc<RefCell<Vec<(String, String, Vec<(String, String)>, CredentialsMode)>>> ,
    ) -> FetchHook {
        Rc::new(
            move |url: &str,
                  method: &str,
                  headers: &[(String, String)],
                  _body: Option<&[u8]>,
                  credentials: CredentialsMode| {
                seen.borrow_mut().push((
                    url.to_string(),
                    method.to_string(),
                    headers.to_vec(),
                    credentials,
                ));
                let ok = |status: u16, headers: Vec<(String, String)>, body: &[u8]| {
                    Ok(FetchResult {
                        status,
                        headers,
                        body: body.to_vec(),
                        final_url: url.to_string(),
                        redirected: false,
                    })
                };
                let acao_star = ("Access-Control-Allow-Origin".to_string(), "*".to_string());
                match (url, method) {
                    ("http://example.com/api/data", _) => ok(
                        200,
                        vec![("Content-Type".to_string(), "application/json".to_string())],
                        b"{\"a\":1}",
                    ),
                    ("http://other.com/allow", "GET") => ok(
                        200,
                        vec![
                            acao_star,
                            ("Content-Type".to_string(), "text/plain".to_string()),
                            ("X-Secret".to_string(), "1".to_string()),
                            ("X-Exposed".to_string(), "1".to_string()),
                            (
                                "Access-Control-Expose-Headers".to_string(),
                                "X-Exposed".to_string(),
                            ),
                        ],
                        b"ok",
                    ),
                    ("http://other.com/deny", "GET") => {
                        ok(200, vec![], b"nope")
                    }
                    ("http://other.com/origin-allow", "GET") => ok(
                        200,
                        vec![(
                            "Access-Control-Allow-Origin".to_string(),
                            "http://example.com".to_string(),
                        )],
                        b"ok",
                    ),
                    ("http://other.com/origin-other", "GET") => ok(
                        200,
                        vec![(
                            "Access-Control-Allow-Origin".to_string(),
                            "http://third.example".to_string(),
                        )],
                        b"nope",
                    ),
                    ("http://other.com/put", "OPTIONS") => ok(
                        204,
                        vec![
                            acao_star.clone(),
                            ("Access-Control-Allow-Methods".to_string(), "PUT".to_string()),
                            ("Access-Control-Allow-Headers".to_string(), "X-Custom".to_string()),
                        ],
                        b"",
                    ),
                    ("http://other.com/put", "PUT") => ok(200, vec![acao_star], b"put-ok"),
                    ("http://other.com/put-deny", "OPTIONS") => ok(
                        204,
                        vec![
                            acao_star.clone(),
                            ("Access-Control-Allow-Methods".to_string(), "GET".to_string()),
                        ],
                        b"",
                    ),
                    ("http://other.com/put-deny", "PUT") => ok(200, vec![acao_star], b"put-ok"),
                    ("http://other.com/headers", "OPTIONS") => ok(
                        204,
                        vec![
                            acao_star.clone(),
                            ("Access-Control-Allow-Methods".to_string(), "POST".to_string()),
                            ("Access-Control-Allow-Headers".to_string(), "X-Custom".to_string()),
                        ],
                        b"",
                    ),
                    ("http://other.com/headers", "POST") => ok(200, vec![acao_star], b"post-ok"),
                    ("http://other.com/headers-deny", "OPTIONS") => ok(
                        204,
                        vec![
                            acao_star.clone(),
                            ("Access-Control-Allow-Methods".to_string(), "POST".to_string()),
                        ],
                        b"",
                    ),
                    ("http://other.com/headers-deny", "POST") => {
                        ok(200, vec![acao_star], b"post-ok")
                    }
                    ("http://other.com/cred-wild", "GET") => ok(200, vec![acao_star], b"ok"),
                    ("http://other.com/cred", "GET") => ok(
                        200,
                        vec![
                            (
                                "Access-Control-Allow-Origin".to_string(),
                                "http://example.com".to_string(),
                            ),
                            (
                                "Access-Control-Allow-Credentials".to_string(),
                                "true".to_string(),
                            ),
                        ],
                        b"ok",
                    ),
                    // M140: the credentialed preflight pair — the
                    // OPTIONS + PUT both carry the SPECIFIC origin
                    // + Allow-Credentials, so a `credentials:
                    // 'include'` PUT resolves (unlike `/put`,
                    // whose `*` ACAO rejects credentialed
                    // requests per the M139 preflight rule).
                    ("http://other.com/put-cred", "OPTIONS") => ok(
                        204,
                        vec![
                            (
                                "Access-Control-Allow-Origin".to_string(),
                                "http://example.com".to_string(),
                            ),
                            (
                                "Access-Control-Allow-Credentials".to_string(),
                                "true".to_string(),
                            ),
                            ("Access-Control-Allow-Methods".to_string(), "PUT".to_string()),
                            ("Access-Control-Allow-Headers".to_string(), "X-Custom".to_string()),
                        ],
                        b"",
                    ),
                    ("http://other.com/put-cred", "PUT") => ok(
                        200,
                        vec![
                            (
                                "Access-Control-Allow-Origin".to_string(),
                                "http://example.com".to_string(),
                            ),
                            (
                                "Access-Control-Allow-Credentials".to_string(),
                                "true".to_string(),
                            ),
                        ],
                        b"put-ok",
                    ),
                    ("http://other.com/notmodified", "GET") => ok(304, vec![], b""),
                    _ => Err("network down".to_string()),
                }
            },
        )
    }

    #[test]
    fn url_constructor_fields_and_relative_resolution() {
        let mut rt = BoaRuntime::new_empty().unwrap();
        assert_eq!(
            eval_str(
                &mut rt,
                "new URL('https://example.com:8080/a/b?x=1').href"
            ),
            "https://example.com:8080/a/b?x=1"
        );
        assert_eq!(
            eval_str(&mut rt, "new URL('https://example.com:8080/a/b?x=1').protocol"),
            "https:"
        );
        assert_eq!(
            eval_str(&mut rt, "new URL('https://example.com:8080/a/b?x=1').host"),
            "example.com:8080"
        );
        assert_eq!(
            eval_str(&mut rt, "new URL('https://example.com:8080/a/b?x=1').hostname"),
            "example.com"
        );
        assert_eq!(
            eval_str(&mut rt, "new URL('https://example.com:8080/a/b?x=1').port"),
            "8080"
        );
        assert_eq!(
            eval_str(&mut rt, "new URL('https://example.com:8080/a/b?x=1').pathname"),
            "/a/b"
        );
        assert_eq!(
            eval_str(&mut rt, "new URL('https://example.com:8080/a/b?x=1').search"),
            "?x=1"
        );
        assert_eq!(
            eval_str(&mut rt, "new URL('https://example.com:8080/a/b?x=1').hash"),
            ""
        );
        assert_eq!(
            eval_str(&mut rt, "new URL('https://example.com:443/a').port"),
            "",
            "default port is not shown"
        );
        assert_eq!(
            eval_str(&mut rt, "new URL('https://example.com').pathname"),
            "/"
        );
        assert_eq!(
            eval_str(&mut rt, "new URL('https://example.com').toString()"),
            "https://example.com/"
        );
        // Relative against the document URL.
        let mut rt2 = runtime_at_example("<html><body></body></html>");
        assert_eq!(
            eval_str(&mut rt2, "new URL('/p?q=2', 'http://example.com/base/').href"),
            "http://example.com/p?q=2"
        );
        assert_eq!(
            eval_str(&mut rt2, "new URL('other', 'http://example.com/base/').href"),
            "http://example.com/base/other"
        );
        // No base and no document URL: a relative input throws.
        assert!(rt.eval("new URL('/relative');", "test").is_err());
        assert!(rt.eval("new URL('not a url');", "test").is_err());
    }

    #[test]
    fn fetch_same_origin_resolves_and_text_json_work() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let mut rt = runtime_at_example("<html><body></body></html>");
        rt.set_fetch_hook(canned_hook(seen.clone()));
        eval(
            &mut rt,
            r#"
            window.__out = '';
            (async () => {
                const r = await fetch('/api/data');
                const t = await r.text();
                const j = await (await fetch('/api/data')).json();
                window.__out = r.status + ':' + r.ok + ':' + r.url + ':' + t + ':' + j.a + ':' + r.headers.get('content-type') + ':' + r.headers.has('X-Nope');
            })();
            "#,
        );
        rt.drain_jobs();
        assert_eq!(
            eval_str(&mut rt, "window.__out"),
            "200:true:http://example.com/api/data:{\"a\":1}:1:application/json:false"
        );
        // The hook saw the resolved absolute URL, GET, no headers.
        assert_eq!(seen.borrow().len(), 2);
        assert_eq!(seen.borrow()[0].0, "http://example.com/api/data");
        assert_eq!(seen.borrow()[0].1, "GET");
        assert!(seen.borrow()[0].2.is_empty());
    }

    #[test]
    fn fetch_url_object_input_and_init_headers() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let mut rt = runtime_at_example("<html><body></body></html>");
        rt.set_fetch_hook(canned_hook(seen.clone()));
        eval(
            &mut rt,
            r#"
            window.__out = '';
            (async () => {
                const r = await fetch(new URL('/api/data'), { headers: { 'X-Test': 'yes' } });
                window.__out = r.status;
            })();
            "#,
        );
        rt.drain_jobs();
        assert_eq!(eval_num(&mut rt, "window.__out"), 200.0);
        assert_eq!(seen.borrow().len(), 1);
        assert_eq!(
            seen.borrow()[0].2,
            vec![("X-Test".to_string(), "yes".to_string())]
        );
    }

    #[test]
    fn fetch_404_is_a_response_not_an_error() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let mut rt = runtime_at_example("<html><body></body></html>");
        rt.set_fetch_hook(canned_hook(seen.clone()));
        eval(
            &mut rt,
            r#"
            window.__out = '';
            (async () => {
                const r = await fetch('/gone');
                window.__out = r.ok + ':' + r.status + ':' + r.statusText + ':' + (await r.text());
            })();
            "#,
        );
        rt.drain_jobs();
        assert_eq!(eval_str(&mut rt, "window.__out"), "false:404:Not Found:nope");
    }

    /// M138 (rework of `fetch_cross_origin_rejects_with_type_error`,
    /// M137 §3.2 precedent — rework, never weaken): the old
    /// rejection survives ONLY under `mode: 'same-origin'`. In
    /// the default `mode: 'cors'` a cross-origin GET resolves
    /// when the response allows it (`*` or the serialized
    /// origin) and rejects with the CORS-check message — never
    /// "not supported" — when it does not.
    #[test]
    fn fetch_cross_origin_cors_allow_resolves_and_deny_rejects() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let mut rt = runtime_at_example("<html><body></body></html>");
        rt.set_fetch_hook(cors_canned_hook(seen.clone()));
        eval(
            &mut rt,
            r#"
            window.__out = '';
            window.__err = '';
            (async () => {
                const a = await fetch('http://other.com/allow');
                window.__out = (await a.text()) + ':' + a.type;
                const b = await fetch('http://other.com/origin-allow');
                window.__out += '|' + (await b.text()) + ':' + b.type;
                const s = await fetch('/api/data');
                window.__out += '|' + s.type;
                try { await fetch('http://other.com/deny'); }
                catch (e) { window.__err = e.name + ':' + e.message; }
                try { await fetch('http://other.com/origin-other'); }
                catch (e) { window.__err += '|' + e.name + ':' + e.message; }
            })();
            "#,
        );
        rt.drain_jobs();
        assert_eq!(eval_str(&mut rt, "window.__out"), "ok:cors|ok:cors|basic");
        assert_eq!(
            eval_str(&mut rt, "window.__err"),
            "TypeError:CORS check failed: response has no Access-Control-Allow-Origin header\
             |TypeError:CORS check failed: Access-Control-Allow-Origin \"http://third.example\" \
             does not match origin \"http://example.com\""
        );
        // All five GETs reached the hook (simple requests need
        // no preflight); the four cross-origin ones carried the
        // serialized Origin, the same-origin one did not (Tier 1
        // sends no Origin same-origin).
        let seen = seen.borrow();
        assert_eq!(seen.len(), 5);
        for (url, method, headers, _mode) in seen.iter() {
            assert_eq!(method, "GET");
            let has_origin = headers
                .iter()
                .any(|(k, v)| k == "Origin" && v == "http://example.com");
            if url.starts_with("http://other.com") {
                assert!(has_origin, "Origin sent for {url}: {headers:?}");
            } else {
                assert!(!has_origin, "no Origin same-origin: {headers:?}");
            }
        }
    }

    /// M138: the old rejection survives ONLY here — `mode:
    /// 'same-origin'` keeps the OLD behavior byte-identically,
    /// including the old message, and the hook is never called.
    #[test]
    fn fetch_cross_origin_same_origin_mode_keeps_old_rejection() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let mut rt = runtime_at_example("<html><body></body></html>");
        rt.set_fetch_hook(cors_canned_hook(seen.clone()));
        eval(
            &mut rt,
            r#"
            window.__err = '';
            (async () => {
                try { await fetch('http://other.com/allow', { mode: 'same-origin' }); }
                catch (e) { window.__err = e.name + ':' + e.message; }
            })();
            "#,
        );
        rt.drain_jobs();
        assert_eq!(
            eval_str(&mut rt, "window.__err"),
            "TypeError:cross-origin fetch not supported"
        );
        assert!(seen.borrow().is_empty(), "the hook was never called");
    }

    /// M138 (rework of `fetch_other_methods_reject_and_hook_error_
    /// rejects`): the GET/POST-only restriction is LIFTED — a
    /// same-origin PUT resolves through the hook. The hook-error
    /// half is unchanged.
    #[test]
    fn fetch_put_resolves_through_hook_and_hook_error_rejects() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let mut rt = runtime_at_example("<html><body></body></html>");
        rt.set_fetch_hook(canned_hook(seen.clone()));
        eval(
            &mut rt,
            r#"
            window.__err = '';
            (async () => {
                const r = await fetch('/api/data', { method: 'PUT' });
                window.__err = r.status + ':' + (await r.text());
                try { await fetch('/boom'); }
                catch (e) { window.__err += '|' + e.name + ':' + e.message; }
            })();
            "#,
        );
        rt.drain_jobs();
        assert_eq!(
            eval_str(&mut rt, "window.__err"),
            "200:{\"a\":1}|TypeError:network down"
        );
        // The PUT reached the hook; so did the failing URL.
        assert_eq!(seen.borrow().len(), 2);
        assert_eq!(seen.borrow()[0].1, "PUT");
        assert_eq!(seen.borrow()[1].0, "http://example.com/boom");
    }

    /// M138: a cross-origin PUT preflights (OPTIONS with the
    /// serialized Origin + `Access-Control-Request-Method`), and
    /// resolves when the preflight allows it; a PUT whose
    /// preflight does NOT list the method rejects with the
    /// preflight message (distinct from the CORS-check message),
    /// and the PUT itself never reaches the hook.
    #[test]
    fn fetch_cors_preflight_put_resolves_and_denied_put_rejects() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let mut rt = runtime_at_example("<html><body></body></html>");
        rt.set_fetch_hook(cors_canned_hook(seen.clone()));
        eval(
            &mut rt,
            r#"
            window.__out = '';
            window.__err = '';
            (async () => {
                const r = await fetch('http://other.com/put', { method: 'PUT' });
                window.__out = (await r.text()) + ':' + r.type;
                try { await fetch('http://other.com/put-deny', { method: 'PUT' }); }
                catch (e) { window.__err = e.name + ':' + e.message; }
            })();
            "#,
        );
        rt.drain_jobs();
        assert_eq!(eval_str(&mut rt, "window.__out"), "put-ok:cors");
        assert_eq!(
            eval_str(&mut rt, "window.__err"),
            "TypeError:CORS preflight failed: method PUT is not in Access-Control-Allow-Methods"
        );
        let seen = seen.borrow();
        assert_eq!(seen.len(), 3);
        assert_eq!(seen[0].1, "OPTIONS");
        assert_eq!(seen[0].0, "http://other.com/put");
        assert!(
            seen[0]
                .2
                .iter()
                .any(|(k, v)| k == "Origin" && v == "http://example.com"),
            "preflight carries Origin: {:?}",
            seen[0].2
        );
        assert!(
            seen[0]
                .2
                .iter()
                .any(|(k, v)| k == "Access-Control-Request-Method" && v == "PUT"),
            "preflight carries ACRM: {:?}",
            seen[0].2
        );
        assert_eq!(seen[1].1, "PUT");
        assert_eq!(seen[2].1, "OPTIONS");
        assert_eq!(seen[2].0, "http://other.com/put-deny");
    }

    /// M138: the second identical preflightable PUT skips the
    /// OPTIONS call entirely — the cache holds, one OPTIONS
    /// total for two PUTs.
    #[test]
    fn fetch_cors_preflight_cache_skips_second_options() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let mut rt = runtime_at_example("<html><body></body></html>");
        rt.set_fetch_hook(cors_canned_hook(seen.clone()));
        eval(
            &mut rt,
            r#"
            window.__out = '';
            (async () => {
                await fetch('http://other.com/put', { method: 'PUT' });
                const r = await fetch('http://other.com/put', { method: 'PUT' });
                window.__out = await r.text();
            })();
            "#,
        );
        rt.drain_jobs();
        assert_eq!(eval_str(&mut rt, "window.__out"), "put-ok");
        let seen = seen.borrow();
        assert_eq!(
            seen.iter().filter(|(_, m, _, _)| m == "OPTIONS").count(),
            1,
            "one OPTIONS total: {:?}",
            *seen
        );
        assert_eq!(seen.iter().filter(|(_, m, _, _)| m == "PUT").count(), 2);
    }

    /// M138: a POST with a CORS-unsafe header preflights, and
    /// resolves when the preflight lists the header; without the
    /// listing it rejects at preflight and the POST never
    /// reaches the hook.
    #[test]
    fn fetch_cors_preflight_unsafe_header_needs_allow_headers() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let mut rt = runtime_at_example("<html><body></body></html>");
        rt.set_fetch_hook(cors_canned_hook(seen.clone()));
        eval(
            &mut rt,
            r#"
            window.__out = '';
            window.__err = '';
            (async () => {
                const r = await fetch('http://other.com/headers', { method: 'POST', headers: { 'X-Custom': '1' } });
                window.__out = await r.text();
                try { await fetch('http://other.com/headers-deny', { method: 'POST', headers: { 'X-Custom': '1' } }); }
                catch (e) { window.__err = e.name + ':' + e.message; }
            })();
            "#,
        );
        rt.drain_jobs();
        assert_eq!(eval_str(&mut rt, "window.__out"), "post-ok");
        assert_eq!(
            eval_str(&mut rt, "window.__err"),
            "TypeError:CORS preflight failed: header x-custom is not in Access-Control-Allow-Headers"
        );
        let seen = seen.borrow();
        assert_eq!(
            seen.iter().filter(|(_, m, _, _)| m == "POST").count(),
            1,
            "only the allowed POST reached the hook: {:?}",
            *seen
        );
    }

    /// M138: `credentials: 'include'` + `Allow-Origin: *`
    /// rejects (the wildcard does not apply with credentials);
    /// `include` + a specific origin + `Allow-Credentials: true`
    /// resolves.
    #[test]
    fn fetch_cors_credentials_include_wildcard_rejects_and_specific_resolves() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let mut rt = runtime_at_example("<html><body></body></html>");
        rt.set_fetch_hook(cors_canned_hook(seen.clone()));
        eval(
            &mut rt,
            r#"
            window.__out = '';
            window.__err = '';
            (async () => {
                try { await fetch('http://other.com/cred-wild', { credentials: 'include' }); }
                catch (e) { window.__err = e.name + ':' + e.message; }
                const r = await fetch('http://other.com/cred', { credentials: 'include' });
                window.__out = await r.text();
            })();
            "#,
        );
        rt.drain_jobs();
        assert_eq!(
            eval_str(&mut rt, "window.__err"),
            "TypeError:CORS check failed: Access-Control-Allow-Origin \"*\" does not match origin \"http://example.com\""
        );
        assert_eq!(eval_str(&mut rt, "window.__out"), "ok");
    }

    /// M138: a cross-origin response's projected `Headers`
    /// expose ONLY the CORS-safelisted response headers plus
    /// the `Access-Control-Expose-Headers` names — `X-Secret`
    /// is invisible, `X-Exposed` reads back.
    #[test]
    fn fetch_cors_response_headers_filtered() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let mut rt = runtime_at_example("<html><body></body></html>");
        rt.set_fetch_hook(cors_canned_hook(seen.clone()));
        eval(
            &mut rt,
            r#"
            window.__out = '';
            (async () => {
                const r = await fetch('http://other.com/allow');
                window.__out = r.headers.get('X-Secret') + ':' + r.headers.get('X-Exposed') + ':' + r.headers.get('content-type');
            })();
            "#,
        );
        rt.drain_jobs();
        assert_eq!(eval_str(&mut rt, "window.__out"), "null:1:text/plain");
    }

    /// M138: a 304 response is EXEMPT from the CORS check (spec
    /// §4.4) — it resolves with no `Access-Control-Allow-Origin`
    /// at all.
    #[test]
    fn fetch_cors_304_exempt_from_check() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let mut rt = runtime_at_example("<html><body></body></html>");
        rt.set_fetch_hook(cors_canned_hook(seen.clone()));
        eval(
            &mut rt,
            r#"
            window.__out = '';
            (async () => {
                const r = await fetch('http://other.com/notmodified');
                window.__out = r.status;
            })();
            "#,
        );
        rt.drain_jobs();
        assert_eq!(eval_num(&mut rt, "window.__out"), 304.0);
    }

    /// M138: `navigate` rejects honestly (no navigation
    /// fetch), an unknown mode string rejects (WebIDL enum),
    /// and an unknown credentials value rejects — all before
    /// the hook runs. M151: `no-cors` no longer rejects —
    /// same-origin it resolves `basic` (Fetch §4.1 step 12
    /// rule 1), and the hook IS called for it.
    #[test]
    fn fetch_mode_and_credentials_rejections() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let mut rt = runtime_at_example("<html><body></body></html>");
        rt.set_fetch_hook(cors_canned_hook(seen.clone()));
        eval(
            &mut rt,
            r#"
            window.__out = '';
            window.__err = '';
            (async () => {
                const r = await fetch('/api/data', { mode: 'no-cors' });
                window.__out = r.type + ':' + r.status + ':' + (await r.text());
                try { await fetch('/api/data', { mode: 'navigate' }); }
                catch (e) { window.__err = e.name + ':' + e.message; }
                try { await fetch('/api/data', { mode: 'bogus' }); }
                catch (e) { window.__err += '|' + e.name + ':' + e.message; }
                try { await fetch('/api/data', { credentials: 'bogus' }); }
                catch (e) { window.__err += '|' + e.name + ':' + e.message; }
            })();
            "#,
        );
        rt.drain_jobs();
        assert_eq!(eval_str(&mut rt, "window.__out"), "basic:200:{\"a\":1}");
        assert_eq!(
            eval_str(&mut rt, "window.__err"),
            "TypeError:fetch() mode 'navigate' is not supported yet\
             |TypeError:fetch() mode 'bogus' is not supported\
             |TypeError:fetch() credentials 'bogus' is not supported"
        );
        // The no-cors same-origin fetch called the hook once;
        // the three rejections never did.
        assert_eq!(seen.borrow().len(), 1);
        assert_eq!(seen.borrow()[0].0, "http://example.com/api/data");
    }

    /// M151: cross-origin `mode: 'no-cors'` resolves an opaque
    /// filtered response (Fetch §2.2.6) — type `opaque`, status
    /// 0, `ok` false, url `""`, empty headers, `text()` `""`,
    /// `json()` throws — with NO CORS check at all, so even
    /// the no-ACAO `/deny` path resolves opaque. A
    /// non-safelisted method rejects at construction, and
    /// no-cors + redirect `manual` rejects (Fetch §4.1 step 12
    /// rule 5). No preflight OPTIONS is ever sent.
    #[test]
    fn fetch_no_cors_cross_origin_opaque() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let mut rt = runtime_at_example("<html><body></body></html>");
        rt.set_fetch_hook(cors_canned_hook(seen.clone()));
        eval(
            &mut rt,
            r#"
            window.__out = '';
            window.__err = '';
            (async () => {
                const r = await fetch('http://other.com/allow', { mode: 'no-cors' });
                const t = await r.text();
                let j = '';
                try { await r.json(); } catch (e) { j = e.name; }
                window.__out = r.type + ':' + r.status + ':' + r.ok + ':' + r.url + ':' + r.statusText + ':' + t + ':' + j + ':' + r.headers.get('Content-Type');
                const r2 = await fetch('http://other.com/deny', { mode: 'no-cors' });
                window.__out += '|' + r2.type + ':' + r2.status;
                try { await fetch('http://other.com/allow', { method: 'PUT', mode: 'no-cors' }); }
                catch (e) { window.__err = e.name + ':' + e.message; }
                try { await fetch('http://other.com/allow', { mode: 'no-cors', redirect: 'manual' }); }
                catch (e) { window.__err += '|' + e.name + ':' + e.message; }
            })();
            "#,
        );
        rt.drain_jobs();
        assert_eq!(
            eval_str(&mut rt, "window.__out"),
            "opaque:0:false::::SyntaxError:null|opaque:0"
        );
        assert_eq!(
            eval_str(&mut rt, "window.__err"),
            "TypeError:fetch() mode 'no-cors' only allows CORS-safelisted methods\
             |TypeError:fetch() mode 'no-cors' requires redirect mode 'follow'"
        );
        // Two GETs reached the hook, no OPTIONS anywhere.
        let seen = seen.borrow();
        assert_eq!(seen.len(), 2, "two no-cors GETs: {seen:?}");
        assert!(seen.iter().all(|(_, m, _, _)| m == "GET"));
    }

    /// M151: cross-origin XHR goes through real CORS (XHR
    /// §3.5.6 `send()` step 6 — mode `"cors"`). A passing
    /// ACAO resolves `load` with the body and CORS-filtered
    /// headers (`X-Secret` hidden, `X-Exposed` visible); no
    /// ACAO fails exactly like today's rejection (`error`,
    /// status 0); a PUT preflights (one OPTIONS) and resolves;
    /// `withCredentials` + specific ACAO + ACAC resolves,
    /// M208 (A200-H11): an async hook that delays its
    /// channel keeps the fetch promise pending across ticks
    /// (other JS still runs), and the tick poll settles it
    /// when the result arrives. The sync hook must NOT run.
    #[test]
    fn fetch_async_delayed_channel_settles_on_tick() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let mut rt = runtime_at_example("<html><body></body></html>");
        rt.set_fetch_hook(canned_hook(seen.clone()));
        let sender: Rc<
            RefCell<Option<std::sync::mpsc::Sender<Result<FetchResult, String>>>>,
        > = Rc::new(RefCell::new(None));
        let sender2 = sender.clone();
        rt.set_async_fetch_hook(Rc::new(move |req: AsyncFetchRequest| {
            assert_eq!(req.url, "http://example.com/api/data");
            assert_eq!(req.method, "GET");
            let (tx, rx) = std::sync::mpsc::channel();
            *sender2.borrow_mut() = Some(tx);
            Some(rx)
        }));
        eval(
            &mut rt,
            r#"
            window.__out = 'pending';
            (async () => {
                const r = await fetch('/api/data');
                window.__out = r.status + ':' + (await r.text());
            })();
            "#,
        );
        rt.drain_jobs();
        assert_eq!(eval_str(&mut rt, "window.__out"), "pending");
        // A tick with nothing on the channel settles nothing,
        // and unrelated JS evaluates fine meanwhile.
        rt.tick(Instant::now());
        assert_eq!(eval_str(&mut rt, "window.__out"), "pending");
        assert_eq!(eval_str(&mut rt, "'alive'"), "alive");
        sender
            .borrow()
            .as_ref()
            .unwrap()
            .send(Ok(FetchResult {
                status: 200,
                headers: vec![("Content-Type".to_string(), "application/json".to_string())],
                body: b"{\"a\":1}".to_vec(),
                final_url: "http://example.com/api/data".to_string(),
                redirected: false,
            }))
            .unwrap();
        rt.tick(Instant::now());
        rt.drain_jobs();
        assert_eq!(
            eval_str(&mut rt, "window.__out"),
            "200:{\"a\":1}"
        );
        assert!(seen.borrow().is_empty(), "sync hook must not run");
    }

    /// M208: aborting before the async result arrives
    /// rejects at the next tick poll with the signal reason;
    /// the late result is dropped, never resolves.
    #[test]
    fn fetch_async_abort_before_settle_rejects() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let mut rt = runtime_at_example("<html><body></body></html>");
        rt.set_fetch_hook(canned_hook(seen.clone()));
        let sender: Rc<
            RefCell<Option<std::sync::mpsc::Sender<Result<FetchResult, String>>>>,
        > = Rc::new(RefCell::new(None));
        let sender2 = sender.clone();
        rt.set_async_fetch_hook(Rc::new(move |_req: AsyncFetchRequest| {
            let (tx, rx) = std::sync::mpsc::channel();
            *sender2.borrow_mut() = Some(tx);
            Some(rx)
        }));
        eval(
            &mut rt,
            r#"
            window.__out = 'pending';
            window.__ctl = new AbortController();
            (async () => {
                try {
                    const r = await fetch('/api/data', { signal: window.__ctl.signal });
                    window.__out = 'resolved:' + r.status;
                } catch (e) {
                    window.__out = 'rejected:' + e.name;
                }
            })();
            "#,
        );
        rt.drain_jobs();
        assert_eq!(eval_str(&mut rt, "window.__out"), "pending");
        eval(&mut rt, "window.__ctl.abort();");
        rt.tick(Instant::now());
        rt.drain_jobs();
        assert_eq!(eval_str(&mut rt, "window.__out"), "rejected:AbortError");
        // Late arrival into the dropped receiver: no change.
        let _ = sender.borrow().as_ref().unwrap().send(Ok(FetchResult {
            status: 200,
            headers: vec![],
            body: b"late".to_vec(),
            final_url: "http://example.com/api/data".to_string(),
            redirected: false,
        }));
        rt.tick(Instant::now());
        rt.drain_jobs();
        assert_eq!(eval_str(&mut rt, "window.__out"), "rejected:AbortError");
    }

    /// M208: an async hook returning `None` (host cannot
    /// fork) falls back to the synchronous hook exactly as
    /// before — same resolution, sync hook saw the call.
    #[test]
    fn fetch_async_none_falls_back_to_sync_hook() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let mut rt = runtime_at_example("<html><body></body></html>");
        rt.set_fetch_hook(canned_hook(seen.clone()));
        rt.set_async_fetch_hook(Rc::new(|_req: AsyncFetchRequest| None));
        eval(
            &mut rt,
            r#"
            window.__out = '';
            (async () => {
                const r = await fetch('/api/data');
                window.__out = r.status + ':' + (await r.text());
            })();
            "#,
        );
        rt.drain_jobs();
        assert_eq!(eval_str(&mut rt, "window.__out"), "200:{\"a\":1}");
        assert_eq!(seen.borrow().len(), 1, "sync hook ran once");
    }

    /// M208: XHR over the async hook — `send()` returns with
    /// readyState 1, delivery fires from the tick poll; an
    /// `abort()` before arrival bumps the generation and the
    /// late result never fires `load`.
    #[test]
    fn xhr_async_delayed_delivery_and_abort_drops() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let mut rt = runtime_at_example("<html><body></body></html>");
        rt.set_fetch_hook(canned_hook(seen.clone()));
        let senders: Rc<
            RefCell<Vec<std::sync::mpsc::Sender<Result<FetchResult, String>>>>,
        > = Rc::new(RefCell::new(Vec::new()));
        let senders2 = senders.clone();
        rt.set_async_fetch_hook(Rc::new(move |_req: AsyncFetchRequest| {
            let (tx, rx) = std::sync::mpsc::channel();
            senders2.borrow_mut().push(tx);
            Some(rx)
        }));
        eval(
            &mut rt,
            r#"
            window.__out = 'pending';
            var x = new XMLHttpRequest();
            x.onload = () => { window.__out = 'load:' + x.status + ':' + x.responseText; };
            x.onerror = () => { window.__out = 'error:' + x.status; };
            x.open('GET', '/api/data');
            x.send();
            window.__rs = x.readyState;
            "#,
        );
        rt.drain_jobs();
        assert_eq!(eval_num(&mut rt, "window.__rs"), 1.0);
        rt.tick(Instant::now());
        assert_eq!(eval_str(&mut rt, "window.__out"), "pending");
        senders.borrow()[0]
            .send(Ok(FetchResult {
                status: 200,
                headers: vec![],
                body: b"xhr-ok".to_vec(),
                final_url: "http://example.com/api/data".to_string(),
                redirected: false,
            }))
            .unwrap();
        rt.tick(Instant::now());
        rt.drain_jobs();
        assert_eq!(eval_str(&mut rt, "window.__out"), "load:200:xhr-ok");
        // Abort arm: generation bump drops the pending entry.
        eval(
            &mut rt,
            r#"
            window.__out2 = 'pending';
            var y = new XMLHttpRequest();
            y.onload = () => { window.__out2 = 'load'; };
            y.onabort = () => { window.__out2 = 'abort'; };
            y.open('GET', '/api/data');
            y.send();
            y.abort();
            "#,
        );
        rt.drain_jobs();
        assert_eq!(eval_str(&mut rt, "window.__out2"), "abort");
        let _ = senders.borrow()[1].send(Ok(FetchResult {
            status: 200,
            headers: vec![],
            body: b"late".to_vec(),
            final_url: "http://example.com/api/data".to_string(),
            redirected: false,
        }));
        rt.tick(Instant::now());
        rt.drain_jobs();
        assert_eq!(eval_str(&mut rt, "window.__out2"), "abort");
        assert!(seen.borrow().is_empty(), "sync hook must not run");
    }

    /// `withCredentials` + ACAO `*` fails (the M138 rule).
    #[test]
    fn xhr_cross_origin_cors() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let mut rt = runtime_at_example("<html><body></body></html>");
        rt.set_fetch_hook(cors_canned_hook(seen.clone()));
        // (a) GET /allow → load, 200, body, filtered headers.
        eval(
            &mut rt,
            r#"
            window.__out = '';
            var x = new XMLHttpRequest();
            x.onload = () => { window.__out = 'load:' + x.status + ':' + x.responseText + ':' + x.getResponseHeader('X-Secret') + ':' + x.getResponseHeader('X-Exposed') + ':' + x.responseURL; };
            x.onerror = () => { window.__out = 'error:' + x.status; };
            x.open('GET', 'http://other.com/allow');
            x.send();
            "#,
        );
        rt.drain_jobs();
        assert_eq!(
            eval_str(&mut rt, "window.__out"),
            "load:200:ok:null:1:http://other.com/allow"
        );
        // (b) GET /deny (no ACAO) → error, status 0.
        eval(
            &mut rt,
            r#"
            window.__out = '';
            var x = new XMLHttpRequest();
            x.onload = () => { window.__out = 'load:' + x.status; };
            x.onerror = () => { window.__out = 'error:' + x.status + ':' + x.responseText; };
            x.open('GET', 'http://other.com/deny');
            x.send();
            "#,
        );
        rt.drain_jobs();
        assert_eq!(eval_str(&mut rt, "window.__out"), "error:0:");
        // (c) PUT /put → preflight OPTIONS, then load.
        eval(
            &mut rt,
            r#"
            window.__out = '';
            var x = new XMLHttpRequest();
            x.onload = () => { window.__out = 'load:' + x.status + ':' + x.responseText; };
            x.onerror = () => { window.__out = 'error:' + x.status; };
            x.open('PUT', 'http://other.com/put');
            x.send();
            "#,
        );
        rt.drain_jobs();
        assert_eq!(eval_str(&mut rt, "window.__out"), "load:200:put-ok");
        // (d) withCredentials: /cred resolves, /cred-wild fails.
        eval(
            &mut rt,
            r#"
            window.__out = '';
            var x = new XMLHttpRequest();
            x.onload = () => { window.__out = 'load:' + x.status + ':' + x.responseText; };
            x.onerror = () => { window.__out = 'error:' + x.status; };
            x.open('GET', 'http://other.com/cred');
            x.withCredentials = true;
            x.send();
            "#,
        );
        rt.drain_jobs();
        assert_eq!(eval_str(&mut rt, "window.__out"), "load:200:ok");
        eval(
            &mut rt,
            r#"
            window.__out = '';
            var x = new XMLHttpRequest();
            x.onload = () => { window.__out = 'load:' + x.status; };
            x.onerror = () => { window.__out = 'error:' + x.status; };
            x.open('GET', 'http://other.com/cred-wild');
            x.withCredentials = true;
            x.send();
            "#,
        );
        rt.drain_jobs();
        assert_eq!(eval_str(&mut rt, "window.__out"), "error:0");
        // The hook saw: GET allow, GET deny, OPTIONS put + PUT
        // put, GET cred, GET cred-wild — one OPTIONS total.
        let seen = seen.borrow();
        assert_eq!(
            seen.iter().filter(|(_, m, _, _)| m == "OPTIONS").count(),
            1,
            "one OPTIONS total: {seen:?}"
        );
        assert_eq!(seen.len(), 6, "six hook calls: {seen:?}");
    }

    /// M140: `fetch()` passes the parsed `init.credentials`
    /// mode through the hook — `omit` here (the 4th recorded
    /// element of the canned hook's `seen` tuple).
    #[test]
    fn fetch_binding_passes_omit_to_hook() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let mut rt = runtime_at_example("<html><body></body></html>");
        rt.set_fetch_hook(canned_hook(seen.clone()));
        eval(
            &mut rt,
            r#"
            window.__out = '';
            (async () => {
                const r = await fetch('/api/data', { credentials: 'omit' });
                window.__out = r.status + ':' + (await r.text());
            })();
            "#,
        );
        rt.drain_jobs();
        assert_eq!(eval_str(&mut rt, "window.__out"), "200:{\"a\":1}");
        let seen = seen.borrow();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].3, CredentialsMode::Omit);
    }

    /// M140: `credentials: 'include'` reaches the hook as
    /// `Include` (cross-origin `/cred` resolves: specific
    /// ACAO + Allow-Credentials).
    #[test]
    fn fetch_binding_passes_include_to_hook() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let mut rt = runtime_at_example("<html><body></body></html>");
        rt.set_fetch_hook(cors_canned_hook(seen.clone()));
        eval(
            &mut rt,
            r#"
            window.__out = '';
            (async () => {
                const r = await fetch('http://other.com/cred', { credentials: 'include' });
                window.__out = r.status + ':' + (await r.text());
            })();
            "#,
        );
        rt.drain_jobs();
        assert_eq!(eval_str(&mut rt, "window.__out"), "200:ok");
        let seen = seen.borrow();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].3, CredentialsMode::Include);
    }

    /// M140: the default (`credentials` unset) reaches the hook
    /// as `SameOrigin`.
    #[test]
    fn fetch_binding_passes_same_origin_to_hook() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let mut rt = runtime_at_example("<html><body></body></html>");
        rt.set_fetch_hook(canned_hook(seen.clone()));
        eval(
            &mut rt,
            r#"
            window.__out = '';
            (async () => {
                const r = await fetch('/api/data');
                window.__out = r.status + ':' + (await r.text());
            })();
            "#,
        );
        rt.drain_jobs();
        assert_eq!(eval_str(&mut rt, "window.__out"), "200:{\"a\":1}");
        let seen = seen.borrow();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].3, CredentialsMode::SameOrigin);
    }

    /// M140: a preflight OPTIONS call ALWAYS reaches the hook
    /// as `Omit` — even when the main fetch is `include`
    /// (the preflight never carries credentials, Fetch §4.6).
    /// The main PUT then carries the parsed `Include`.
    /// (`/put-cred`: the canned pair whose OPTIONS + PUT both
    /// carry the specific origin + Allow-Credentials, so the
    /// credentialed PUT resolves.)
    #[test]
    fn fetch_preflight_passes_omit_to_hook() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let mut rt = runtime_at_example("<html><body></body></html>");
        rt.set_fetch_hook(cors_canned_hook(seen.clone()));
        eval(
            &mut rt,
            r#"
            window.__out = '';
            (async () => {
                const r = await fetch('http://other.com/put-cred', {
                    method: 'PUT',
                    headers: { 'X-Custom': '1' },
                    credentials: 'include',
                });
                window.__out = r.status + ':' + (await r.text());
            })();
            "#,
        );
        rt.drain_jobs();
        assert_eq!(eval_str(&mut rt, "window.__out"), "200:put-ok");
        let seen = seen.borrow();
        assert_eq!(seen.len(), 2, "preflight + main: {seen:?}");
        assert_eq!(seen[0].1, "OPTIONS");
        assert_eq!(seen[0].3, CredentialsMode::Omit);
        assert_eq!(seen[1].1, "PUT");
        assert_eq!(seen[1].3, CredentialsMode::Include);
    }

    /// M140: XHR passes `Include` when `withCredentials` is
    /// true, `SameOrigin` otherwise (the stored flag, mapped
    /// at `send()`).
    #[test]
    fn xhr_passes_include_when_with_credentials() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let mut rt = runtime_at_example("<html><body></body></html>");
        rt.set_fetch_hook(canned_hook(seen.clone()));
        eval(
            &mut rt,
            r#"
            const x = new XMLHttpRequest();
            x.open('GET', '/api/data');
            x.withCredentials = true;
            x.send();
            const y = new XMLHttpRequest();
            y.open('GET', '/api/data');
            y.send();
            "#,
        );
        rt.drain_jobs();
        let seen = seen.borrow();
        assert_eq!(seen.len(), 2, "two XHR sends: {seen:?}");
        assert_eq!(seen[0].3, CredentialsMode::Include);
        assert_eq!(seen[1].3, CredentialsMode::SameOrigin);
    }

    /// M138: a GET (or HEAD) with a body rejects in the init
    /// path, before the hook runs.
    #[test]
    fn fetch_get_with_body_rejects() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let mut rt = runtime_at_example("<html><body></body></html>");
        rt.set_fetch_hook(cors_canned_hook(seen.clone()));
        eval(
            &mut rt,
            r#"
            window.__err = '';
            (async () => {
                try { await fetch('/api/data', { method: 'GET', body: 'x' }); }
                catch (e) { window.__err = e.name + ':' + e.message; }
            })();
            "#,
        );
        rt.drain_jobs();
        assert_eq!(
            eval_str(&mut rt, "window.__err"),
            "TypeError:fetch() GET/HEAD requests cannot have a body"
        );
        assert!(seen.borrow().is_empty(), "the hook was never called");
    }

    /// M138: a caller-set `Origin` header is stripped silently
    /// (forbidden-header rule) — same-origin the hook sees no
    /// `Origin` at all, cross-origin it sees exactly ONE
    /// `Origin`, the engine's serialized document origin.
    #[test]
    fn fetch_cors_forbidden_origin_header_is_stripped() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let mut rt = runtime_at_example("<html><body></body></html>");
        rt.set_fetch_hook(cors_canned_hook(seen.clone()));
        eval(
            &mut rt,
            r#"
            window.__out = '';
            (async () => {
                await fetch('/api/data', { headers: { 'Origin': 'http://evil.example' } });
                await fetch('http://other.com/allow', { headers: { 'Origin': 'http://evil.example' } });
                window.__out = 'done';
            })();
            "#,
        );
        rt.drain_jobs();
        assert_eq!(eval_str(&mut rt, "window.__out"), "done");
        let seen = seen.borrow();
        assert_eq!(seen.len(), 2);
        assert!(
            !seen[0].2.iter().any(|(k, _)| k.eq_ignore_ascii_case("origin")),
            "same-origin sees no Origin: {:?}",
            seen[0].2
        );
        let origins: Vec<&(String, String)> = seen[1]
            .2
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case("origin"))
            .collect();
        assert_eq!(origins.len(), 1, "exactly one Origin: {:?}", seen[1].2);
        assert_eq!(origins[0].1, "http://example.com");
    }

    /// M65: a POST with a string body reaches the hook with the
    /// method, the exact bytes, and the default content-type —
    /// unless the caller set one, which wins (no duplicate).
    #[test]
    fn fetch_post_sends_string_body_with_default_content_type() {
        let seen: Rc<
            RefCell<Vec<(String, String, Vec<(String, String)>, Option<Vec<u8>>, CredentialsMode)>>,
        > = Rc::new(RefCell::new(Vec::new()));
        let seen_c = seen.clone();
        let mut rt = runtime_at_example("<html><body></body></html>");
        rt.set_fetch_hook(Rc::new(
            move |url: &str,
                  method: &str,
                  headers: &[(String, String)],
                  body: Option<&[u8]>,
                  credentials: CredentialsMode| {
                seen_c.borrow_mut().push((
                    url.to_string(),
                    method.to_string(),
                    headers.to_vec(),
                    body.map(|b| b.to_vec()),
                    credentials,
                ));
                Ok(FetchResult {
                    status: 200,
                    headers: vec![(
                        "Content-Type".to_string(),
                        "application/json".to_string(),
                    )],
                    body: b"{\"a\":1}".to_vec(),
                    final_url: url.to_string(),
                    redirected: false,
                })
            },
        ));
        eval(
            &mut rt,
            r#"
            window.__out = '';
            (async () => {
                const r = await fetch('/api/data', { method: 'POST', body: 'hello=1' });
                window.__out = (await r.text());
                const r2 = await fetch('/api/data', { method: 'POST', body: 'x', headers: { 'Content-Type': 'application/json' } });
                window.__out += '|' + (await r2.text());
            })();
            "#,
        );
        rt.drain_jobs();
        assert_eq!(eval_str(&mut rt, "window.__out"), "{\"a\":1}|{\"a\":1}");
        let seen = seen.borrow();
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[0].1, "POST");
        assert_eq!(seen[0].3.as_deref(), Some(b"hello=1".as_slice()));
        assert!(
            seen[0].2.iter().any(|(k, v)| k.eq_ignore_ascii_case("content-type")
                && v == "text/plain;charset=UTF-8"),
            "default content-type appended: {:?}",
            seen[0].2
        );
        assert_eq!(seen[1].3.as_deref(), Some(b"x".as_slice()));
        let cts: Vec<&(String, String)> = seen[1]
            .2
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case("content-type"))
            .collect();
        assert_eq!(cts.len(), 1, "caller content-type wins, no duplicate");
        assert_eq!(cts[0].1, "application/json");
    }

    /// M152: `Response.redirected` is the plumbed
    /// `FetchResult.redirected` (true iff a hop was followed)
    /// and `Response.clone()` preserves type, url,
    /// `redirected`, status, headers, and body. The opaque arm
    /// is always `redirected === false` (its URL list is « »)
    /// even when the hook reports hops. M167: `text()` /
    /// `json()` consume the body, so a clone after `text()`
    /// now throws `TypeError` — but the clone itself never
    /// disturbs the original, which stays readable after the
    /// clone (this test clones BEFORE any `text()`).
    #[test]
    fn fetch_response_redirected_and_clone() {
        let mut rt = runtime_at_example("<html><body></body></html>");
        rt.set_fetch_hook(Rc::new(
            move |url: &str,
                  _method: &str,
                  _headers: &[(String, String)],
                  _body: Option<&[u8]>,
                  _credentials: CredentialsMode| {
                match url {
                    "http://example.com/api/redir" => Ok(FetchResult {
                        status: 200,
                        headers: vec![(
                            "Content-Type".to_string(),
                            "application/json".to_string(),
                        )],
                        body: b"{\"a\":1}".to_vec(),
                        final_url: url.to_string(),
                        redirected: true,
                    }),
                    "http://example.com/api/data" => Ok(FetchResult {
                        status: 200,
                        headers: vec![(
                            "Content-Type".to_string(),
                            "application/json".to_string(),
                        )],
                        body: b"{\"a\":1}".to_vec(),
                        final_url: url.to_string(),
                        redirected: false,
                    }),
                    "http://other.com/api/data" => Ok(FetchResult {
                        status: 200,
                        headers: vec![(
                            "Content-Type".to_string(),
                            "application/json".to_string(),
                        )],
                        body: b"{\"a\":1}".to_vec(),
                        final_url: url.to_string(),
                        redirected: true,
                    }),
                    _ => Err("network down".to_string()),
                }
            },
        ));
        eval(
            &mut rt,
            r#"
            window.__out = '';
            (async () => {
                const r = await fetch('/api/redir');
                const c = r.clone();
                const cc = c.clone();
                // M152 note: Veyra's `Headers` has only `get` /
                // `has` (M83 Tier 1) — there is no `Headers.set`
                // to mutate with, so header independence is
                // asserted as fresh-object identity + equal
                // contents (each `build_response_object` call
                // builds a NEW `Headers` object from the list).
                window.__out = [
                    r.redirected, c.redirected, cc.redirected,
                    r.url, c.url,
                    r.type, c.type,
                    r.status, c.status,
                    r.headers.get('Content-Type'), c.headers.get('Content-Type'),
                    r.headers !== c.headers, c.headers !== cc.headers,
                    await r.text(), await c.text(), await cc.text(),
                ].join('|');
                const d = await fetch('/api/data');
                window.__out += ';' + [d.redirected, d.clone().redirected].join('|');
                const o = await fetch('http://other.com/api/data', { mode: 'no-cors' });
                const oc = o.clone();
                window.__out += ';' + [o.type, o.status, o.url, o.redirected, oc.redirected, oc.type].join('|');
            })();
            "#,
        );
        rt.drain_jobs();
        assert_eq!(
            eval_str(&mut rt, "window.__out"),
            "true|true|true|http://example.com/api/redir|http://example.com/api/redir|basic|basic|200|200|application/json|application/json|true|true|{\"a\":1}|{\"a\":1}|{\"a\":1};false|false;opaque|0||false|false|opaque"
        );
    }

    /// M65: a non-string body rejects with a `TypeError` instead
    /// of silently stringifying to `"[object Object]"` — and the
    /// hook is never called. M83: a plain object still rejects;
    /// the supported non-string bodies are `FormData` /
    /// `URLSearchParams` / `Blob` / `ArrayBuffer` / views (see
    /// `fetch_companions.rs`).
    #[test]
    fn fetch_post_non_string_body_rejects() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let mut rt = runtime_at_example("<html><body></body></html>");
        rt.set_fetch_hook(canned_hook(seen.clone()));
        eval(
            &mut rt,
            r#"
            window.__err = '';
            (async () => {
                try { await fetch('/api/data', { method: 'POST', body: { a: 1 } }); }
                catch (e) { window.__err = e.name + ':' + e.message; }
            })();
            "#,
        );
        rt.drain_jobs();
        assert_eq!(
            eval_str(&mut rt, "window.__err"),
            "TypeError:fetch() body has an unsupported type"
        );
        assert!(seen.borrow().is_empty(), "the hook was never called");
    }

    #[test]
    fn fetch_without_hook_or_document_url_rejects() {
        // No hook installed: same-origin URL still rejects.
        let mut rt = runtime_at_example("<html><body></body></html>");
        eval(
            &mut rt,
            r#"
            window.__err = '';
            (async () => {
                try { await fetch('/api/data'); }
                catch (e) { window.__err = e.name + ':' + e.message; }
            })();
            "#,
        );
        rt.drain_jobs();
        assert_eq!(
            eval_str(&mut rt, "window.__err"),
            "TypeError:fetch is not available: no fetch hook installed"
        );

        // No document URL: even with a hook, there is no origin to
        // match, so the fetch rejects (fail closed).
        let seen = Rc::new(RefCell::new(Vec::new()));
        let mut rt2 = BoaRuntime::new_empty().unwrap();
        rt2.set_fetch_hook(canned_hook(seen.clone()));
        eval(
            &mut rt2,
            r#"
            window.__err = '';
            (async () => {
                try { await fetch('https://example.com/api/data'); }
                catch (e) { window.__err = e.name + ':' + e.message; }
            })();
            "#,
        );
        rt2.drain_jobs();
        assert_eq!(
            eval_str(&mut rt2, "window.__err"),
            "TypeError:cross-origin fetch not supported"
        );
        assert!(seen.borrow().is_empty());
    }

    #[test]
    fn event_capture_order_and_current_target() {
        let html = "<html><body><div id=\"d\"><button id=\"b\">x</button></div></body></html>";
        let doc = parse_document(html).document;
        let button = get_element_by_id(&doc.root, "b").unwrap();
        let mut rt = BoaRuntime::new(&doc).unwrap();
        eval(
            &mut rt,
            r#"
            window.__order = [];
            const log = (label) => (e) => { window.__order.push(label + ':' + e.currentTarget.tagName); };
            document.documentElement.addEventListener('click', log('html-cap'), true);
            document.getElementById('d').addEventListener('click', log('div-cap'), true);
            document.getElementById('b').addEventListener('click', log('btn'));
            document.getElementById('d').addEventListener('click', log('div-bub'));
            document.documentElement.addEventListener('click', log('html-bub'));
            "#,
        );
        assert!(rt.dispatch_click(&button));
        assert_eq!(
            eval_str(&mut rt, "window.__order.join(',')"),
            "html-cap:HTML,div-cap:DIV,btn:BUTTON,div-bub:DIV,html-bub:HTML"
        );
    }

    #[test]
    fn event_stop_propagation_and_prevent_default() {
        let html = "<html><body><div id=\"d\"><button id=\"b\">x</button></div></body></html>";
        let doc = parse_document(html).document;
        let button = get_element_by_id(&doc.root, "b").unwrap();
        let mut rt = BoaRuntime::new(&doc).unwrap();
        eval(
            &mut rt,
            r#"
            window.__ran = [];
            document.getElementById('d').addEventListener('click', (e) => {
                window.__ran.push('div-cap');
                e.stopPropagation();
            }, true);
            document.getElementById('b').addEventListener('click', () => window.__ran.push('btn'));
            "#,
        );
        assert!(rt.dispatch_click(&button));
        assert_eq!(eval_str(&mut rt, "window.__ran.join(',')"), "div-cap");

        // preventDefault: dispatch returns false.
        let mut rt2 = BoaRuntime::new(&doc).unwrap();
        eval(
            &mut rt2,
            "document.getElementById('b').addEventListener('click', (e) => e.preventDefault());",
        );
        assert!(!rt2.dispatch_click(&button));
    }

    #[test]
    fn event_remove_listener_and_click_method() {
        let html = "<html><body><button id=\"b\">x</button></body></html>";
        let doc = parse_document(html).document;
        let button = get_element_by_id(&doc.root, "b").unwrap();
        let mut rt = BoaRuntime::new(&doc).unwrap();
        eval(
            &mut rt,
            r#"
            window.__n = 0;
            window.__h = () => { window.__n += 1; };
            document.getElementById('b').addEventListener('click', window.__h);
            "#,
        );
        eval(&mut rt, "document.getElementById('b').click();");
        assert_eq!(eval_num(&mut rt, "window.__n"), 1.0);
        eval(
            &mut rt,
            "document.getElementById('b').removeEventListener('click', window.__h);",
        );
        eval(&mut rt, "document.getElementById('b').click();");
        assert_eq!(eval_num(&mut rt, "window.__n"), 1.0);
        // Rust-side dispatch reaches the same JS listener.
        assert!(rt.dispatch_click(&button));
        assert_eq!(eval_num(&mut rt, "window.__n"), 1.0);
    }

    #[test]
    fn event_target_and_bubbles_flags() {
        let html = "<html><body><div id=\"d\"><button id=\"b\">x</button></div></body></html>";
        let doc = parse_document(html).document;
        let button = get_element_by_id(&doc.root, "b").unwrap();
        let mut rt = BoaRuntime::new(&doc).unwrap();
        eval(
            &mut rt,
            r#"
            window.__info = '';
            document.getElementById('d').addEventListener('click', (e) => {
                window.__info = e.target.tagName + '/' + e.type + '/' + e.bubbles + '/' + e.cancelable;
            });
            "#,
        );
        assert!(rt.dispatch_click(&button));
        assert_eq!(eval_str(&mut rt, "window.__info"), "BUTTON/click/true/true");
    }

    #[test]
    fn rust_and_js_listeners_both_run() {
        use std::cell::Cell;
        use std::rc::Rc as StdRc;
        let html = "<html><body><button id=\"b\">x</button></body></html>";
        let doc = parse_document(html).document;
        let button = get_element_by_id(&doc.root, "b").unwrap();
        let rust_ran = StdRc::new(Cell::new(false));
        let rust_ran2 = rust_ran.clone();
        veyra_dom::add_event_listener(
            &button,
            "click",
            false,
            StdRc::new(move |_| rust_ran2.set(true)),
        );
        let mut rt = BoaRuntime::new(&doc).unwrap();
        eval(
            &mut rt,
            "window.__n = 0; document.getElementById('b').addEventListener('click', () => { window.__n += 1; });",
        );
        assert!(rt.dispatch_click(&button));
        assert!(rust_ran.get());
        assert_eq!(eval_num(&mut rt, "window.__n"), 1.0);
    }

    // -- M10: ES modules ------------------------------------------------

    use crate::loader::ModuleFetchHook;

    /// A runtime at `http://example.com/page.html` with a canned
    /// module hook serving `map` (absolute URL → source) and
    /// recording every URL it is asked for in `seen`.
    fn module_runtime(
        map: HashMap<String, String>,
        seen: Rc<RefCell<Vec<String>>>,
    ) -> BoaRuntime {
        let mut doc = parse_document("<html><body></body></html>").document;
        doc.url = Some("http://example.com/page.html".to_string());
        let mut rt = BoaRuntime::new(&doc).unwrap();
        let hook: ModuleFetchHook = Rc::new(move |url: &str, _mode: crate::CredentialsMode| {
            seen.borrow_mut().push(url.to_string());
            map.get(url)
                .cloned()
                .ok_or_else(|| format!("could not find module `{url}`"))
        });
        rt.set_module_fetch_hook(hook);
        rt
    }

    fn seen_urls() -> Rc<RefCell<Vec<String>>> {
        Rc::new(RefCell::new(Vec::new()))
    }

    #[test]
    fn module_dynamic_import_from_classic_uses_same_origin_mode() {
        // M142 (§2.2): a dynamic `import()` from a CLASSIC
        // script has no importing module, so its mode is the
        // default `same-origin` (`Referrer::Script` — no map
        // lookup). The specifier resolves against the document
        // URL (the classic referrer has no URL of its own).
        use crate::loader::ModuleFetchHook;
        let mut doc = parse_document("<html><body></body></html>").document;
        doc.url = Some("http://example.com/page.html".to_string());
        let mut rt = BoaRuntime::new(&doc).unwrap();
        let seen: Rc<RefCell<Vec<(String, crate::CredentialsMode)>>> =
            Rc::new(RefCell::new(Vec::new()));
        let seen2 = Rc::clone(&seen);
        let hook: ModuleFetchHook =
            Rc::new(move |url: &str, mode: crate::CredentialsMode| {
                seen2.borrow_mut().push((url.to_string(), mode));
                match url {
                    "http://example.com/lib.js" => {
                        Ok("export const v = 'lib-ok';".to_string())
                    }
                    other => Err(format!("could not find module `{other}`")),
                }
            });
        rt.set_module_fetch_hook(hook);
        rt.eval(
            "window.__p = import('./lib.js').then(m => { window.__m = m.v; });",
            "test",
        )
        .unwrap();
        let _ = rt.drain_jobs();
        assert_eq!(
            seen.borrow().as_slice(),
            &[(
                "http://example.com/lib.js".to_string(),
                crate::CredentialsMode::SameOrigin
            )]
        );
        assert_eq!(eval_str(&mut rt, "window.__m"), "lib-ok");
    }

    #[test]
    fn module_worker_import_uses_default_same_origin_mode() {
        // M142 (§2.8): a worker runtime shares the document's
        // origin (`document_url` from the SAME `SharedDocState`)
        // and its loader reads the same hook, so a worker import
        // goes through the seam — with the DEFAULT `same-origin`
        // mode, because no `WorkerOptions.credentials` plumbing
        // exists (which IS the spec default).
        use crate::loader::ModuleFetchHook;
        let shared = Rc::new(RefCell::new(crate::runtime::SharedDocState {
            document_url: Some("http://example.com/page.html".to_string()),
            ..crate::runtime::SharedDocState::default()
        }));
        let mut worker = BoaRuntime::new_worker(&shared).unwrap();
        let seen: Rc<RefCell<Vec<(String, crate::CredentialsMode)>>> =
            Rc::new(RefCell::new(Vec::new()));
        let seen2 = Rc::clone(&seen);
        let hook: ModuleFetchHook =
            Rc::new(move |url: &str, mode: crate::CredentialsMode| {
                seen2.borrow_mut().push((url.to_string(), mode));
                match url {
                    "http://example.com/lib.js" => {
                        Ok("export const v = 'wlib';".to_string())
                    }
                    other => Err(format!("could not find module `{other}`")),
                }
            });
        worker.set_module_fetch_hook(hook);
        let (res, _) = worker.eval_module(
            "import { v } from './lib.js'; globalThis.__w = v;",
            "http://example.com/worker.js",
        );
        res.unwrap();
        assert_eq!(
            seen.borrow().as_slice(),
            &[(
                "http://example.com/lib.js".to_string(),
                crate::CredentialsMode::SameOrigin
            )]
        );
        assert_eq!(eval_str(&mut worker, "globalThis.__w"), "wlib");
    }

    #[test]
    fn module_two_module_graph_named_default_and_dedupe() {
        let seen = seen_urls();
        let mut rt = module_runtime(
            HashMap::from([(
                "http://example.com/b.js".to_string(),
                "export const x = 41; export default function greet() { return 'hi'; }"
                    .to_string(),
            )]),
            seen.clone(),
        );
        // Two imports of the same URL from one entry = one fetch.
        let loaded = rt
            .eval_module(
                "import { x } from './b.js'; import def from './b.js'; import * as ns from './b.js'; window.__out = x + 1; window.__greet = def(); window.__ns = ns.x;",
                "http://example.com/page.html",
            )
            .0.unwrap();
        assert_eq!(loaded, 2, "entry + one dep");
        assert_eq!(eval_num(&mut rt, "window.__out"), 42.0);
        assert_eq!(eval_str(&mut rt, "window.__greet"), "hi");
        assert_eq!(eval_num(&mut rt, "window.__ns"), 41.0);
        assert_eq!(seen.borrow().as_slice(), ["http://example.com/b.js"]);
        assert_eq!(rt.module_count(), 1, "only the dep is cached");
    }

    #[test]
    fn module_cycle_live_bindings() {
        let seen = seen_urls();
        let mut rt = module_runtime(
            HashMap::from([
                (
                    "http://example.com/cycle-a.js".to_string(),
                    "import { bVal } from './cycle-b.js'; export const aVal = 'A' + bVal; export function getA() { return aVal; }"
                        .to_string(),
                ),
                (
                    "http://example.com/cycle-b.js".to_string(),
                    "import { aVal } from './cycle-a.js'; export const bVal = 'B'; export function getB() { return 'B' + aVal; }"
                        .to_string(),
                ),
            ]),
            seen,
        );
        let loaded = rt
            .eval_module(
                "import { getA } from './cycle-a.js'; import { getB } from './cycle-b.js'; window.__cyc = getA() + '/' + getB();",
                "http://example.com/page.html",
            )
            .0.unwrap();
        assert_eq!(loaded, 3, "entry + a + b");
        assert_eq!(eval_str(&mut rt, "window.__cyc"), "AB/BAB");
    }

    #[test]
    fn module_self_import_evaluates_once_and_tdz_throws() {
        // Regression test (Test262 `eval-self-once`,
        // `instn-named-bndng-*`): an entry that imports itself must
        // resolve to the SAME module identity, not a second parse
        // of the same URL. Before the entry was registered in the
        // loader cache, the self-import became a second module
        // that evaluated first — the entry body then ran a second
        // time (`__runs == 2`) and `typeof selfX` saw an already
        // initialized binding instead of throwing ReferenceError.
        let seen = seen_urls();
        let source = "import { x as selfX } from './self.js';\n\
            window.__tdz = (() => { try { typeof selfX; return 'no-throw'; } catch (e) { return e.name; } })();\n\
            export let x = 23;\n\
            window.__runs = (window.__runs || 0) + 1;\n\
            window.__x = x;"
            .to_string();
        let mut rt = module_runtime(
            HashMap::from([("http://example.com/self.js".to_string(), source.clone())]),
            seen.clone(),
        );
        let loaded = rt
            .eval_module(&source, "http://example.com/self.js")
            .0.unwrap();
        assert_eq!(loaded, 1, "entry only: the self-import is the entry itself");
        assert_eq!(seen.borrow().as_slice(), [] as [&str; 0], "self-import fetched nothing");
        assert_eq!(eval_num(&mut rt, "window.__runs"), 1.0, "evaluated exactly once");
        assert_eq!(eval_str(&mut rt, "window.__tdz"), "ReferenceError");
        assert_eq!(eval_num(&mut rt, "window.__x"), 23.0);
    }

    #[test]
    fn module_re_exports_and_side_effect_import() {
        let seen = seen_urls();
        let mut rt = module_runtime(
            HashMap::from([
                (
                    "http://example.com/b.js".to_string(),
                    "export const x = 41;".to_string(),
                ),
                (
                    "http://example.com/re.js".to_string(),
                    "export * from './b.js'; export { x as ex } from './b.js';".to_string(),
                ),
                (
                    "http://example.com/side.js".to_string(),
                    "window.__side = (window.__side || 0) + 1;".to_string(),
                ),
            ]),
            seen,
        );
        rt.eval_module(
            "import { x, ex } from './re.js'; window.__re = x + ex;",
            "http://example.com/page.html",
        )
        .0.unwrap();
        assert_eq!(eval_num(&mut rt, "window.__re"), 82.0);
        rt.eval_module("import './side.js';", "http://example.com/page.html")
            .0.unwrap();
        assert_eq!(eval_num(&mut rt, "window.__side"), 1.0);
    }

    #[test]
    fn module_top_level_await_settles() {
        let seen = seen_urls();
        let mut rt = module_runtime(HashMap::new(), seen);
        rt.eval_module(
            "await Promise.resolve(5); window.__tla = 5;",
            "http://example.com/page.html",
        )
        .0.unwrap();
        assert_eq!(eval_num(&mut rt, "window.__tla"), 5.0);
    }

    #[test]
    fn module_dynamic_import_from_module_and_classic() {
        let seen = seen_urls();
        let mut rt = module_runtime(
            HashMap::from([(
                "http://example.com/dyn.js".to_string(),
                "export const z = 7;".to_string(),
            )]),
            seen,
        );
        rt.eval_module(
            "const m = await import('./dyn.js'); window.__dyn = m.z;",
            "http://example.com/page.html",
        )
        .0.unwrap();
        assert_eq!(eval_num(&mut rt, "window.__dyn"), 7.0);
        // Dynamic import from a classic script with a URL path.
        eval(
            &mut rt,
            "import('./dyn.js').then(m => { window.__dyn2 = m.z; });",
        );
        rt.drain_jobs();
        assert_eq!(eval_num(&mut rt, "window.__dyn2"), 7.0);
    }

    #[test]
    fn module_import_meta_url_and_resolve() {
        let seen = seen_urls();
        let mut rt = module_runtime(
            HashMap::from([(
                "http://example.com/meta.js".to_string(),
                "export const u = import.meta.url; export const hasResolve = typeof import.meta.resolve; export const rel = import.meta.resolve('./b.js'); export const parent = import.meta.resolve('../up.js'); export const root = import.meta.resolve('/root.js'); export const abs = import.meta.resolve('https://other.com/x.js'); function throws(s) { try { import.meta.resolve(s); return 'no-throw'; } catch (e) { return e.name + ':' + e.message; } } export const bare = throws('lodash'); export const scheme = throws('data:text/javascript,export{}'); export const jsScheme = throws('javascript:alert(1)'); export const empty = throws('');"
                    .to_string(),
            )]),
            seen,
        );
        rt.eval_module(
            "import { u, hasResolve, rel, parent, root, abs, bare, scheme, jsScheme, empty } from './meta.js'; window.__u = u; window.__hr = hasResolve; window.__rel = rel; window.__parent = parent; window.__root = root; window.__abs = abs; window.__bare = bare; window.__scheme = scheme; window.__jsScheme = jsScheme; window.__empty = empty;",
            "http://example.com/page.html",
        )
        .0.unwrap();
        assert_eq!(eval_str(&mut rt, "window.__u"), "http://example.com/meta.js");
        assert_eq!(eval_str(&mut rt, "window.__hr"), "function");
        assert_eq!(eval_str(&mut rt, "window.__rel"), "http://example.com/b.js");
        assert_eq!(eval_str(&mut rt, "window.__parent"), "http://example.com/up.js");
        assert_eq!(eval_str(&mut rt, "window.__root"), "http://example.com/root.js");
        // Syntactic only (§2.2): a cross-origin absolute URL
        // resolves to its string — importing it would still fail
        // at fetch time, but `resolve` does not check origin.
        assert_eq!(eval_str(&mut rt, "window.__abs"), "https://other.com/x.js");
        assert_eq!(
            eval_str(&mut rt, "window.__bare"),
            "TypeError:bare specifier not supported (no import maps): lodash"
        );
        assert_eq!(
            eval_str(&mut rt, "window.__scheme"),
            "TypeError:unsupported module scheme: data"
        );
        assert_eq!(
            eval_str(&mut rt, "window.__jsScheme"),
            "TypeError:unsupported module scheme: javascript"
        );
        assert_eq!(
            eval_str(&mut rt, "window.__empty"),
            "TypeError:empty module specifier"
        );
    }

    #[test]
    fn module_import_meta_resolve_without_base_url_throws() {
        // No module path that parses as a URL ("test") and no
        // document URL (`new_empty`): there is nothing to resolve
        // against, so `resolve` throws TypeError.
        let mut rt = BoaRuntime::new_empty().unwrap();
        rt.eval_module(
            "globalThis.__r = (() => { try { import.meta.resolve('./b.js'); return 'no-throw'; } catch (e) { return e.name + ':' + e.message; } })();",
            "test",
        )
        .0.unwrap();
        assert_eq!(
            eval_str(&mut rt, "globalThis.__r"),
            "TypeError:import.meta.resolve: no base URL for this module"
        );
    }

    #[test]
    fn module_import_map_bare_import_and_resolve() {
        let seen = seen_urls();
        let mut rt = module_runtime(
            HashMap::from([
                (
                    "http://example.com/lib.js".to_string(),
                    "export const v = 'lib-ok';".to_string(),
                ),
                (
                    "http://example.com/lib/sub.js".to_string(),
                    "export const v = 'sub-ok';".to_string(),
                ),
            ]),
            seen,
        );
        // The map is registered before the entry module evaluates
        // (the engine does this at collection time); the loader
        // consults it for bare imports and `import.meta.resolve`
        // captures a clone of it in the native fn.
        let map = crate::import_map::ImportMap::parse(
            r#"{"imports": {
                "my-lib": "./lib.js",
                "my-lib/": "./lib/",
                "blocked": null
            }}"#,
            "http://example.com/page.html",
        )
        .unwrap();
        rt.set_import_map(Some(map));
        rt.eval_module(
            "import { v as libV } from 'my-lib'; import { v as subV } from 'my-lib/sub.js'; window.__lib = libV; window.__sub = subV; window.__resolved = import.meta.resolve('my-lib'); function throws(s) { try { import.meta.resolve(s); return 'no-throw'; } catch (e) { return e.name + ':' + e.message; } } window.__blocked = throws('blocked'); window.__unmapped = throws('unmapped');",
            "http://example.com/page.html",
        )
        .0.unwrap();
        assert_eq!(eval_str(&mut rt, "window.__lib"), "lib-ok");
        assert_eq!(eval_str(&mut rt, "window.__sub"), "sub-ok");
        assert_eq!(
            eval_str(&mut rt, "window.__resolved"),
            "http://example.com/lib.js"
        );
        assert_eq!(
            eval_str(&mut rt, "window.__blocked"),
            "TypeError:bare specifier blocked by import map: blocked"
        );
        assert_eq!(
            eval_str(&mut rt, "window.__unmapped"),
            "TypeError:bare specifier not in import map: unmapped"
        );
    }

    /// M173: a scoped module graph — the entry module under
    /// `/scope2/` resolves `a` from its scope, `b`/`c` from
    /// top-level `"imports"`; `import.meta.resolve` respects
    /// the scope through the same seam; a `null` entry in the
    /// scope blocks with no fallback to top-level.
    #[test]
    fn module_import_map_scopes_referrer_aware_graph() {
        let seen = seen_urls();
        let mut rt = module_runtime(
            HashMap::from([
                (
                    "http://example.com/dir/scope2-a.js".to_string(),
                    "export const v = 'scope2-a';".to_string(),
                ),
                (
                    "http://example.com/dir/top-a.js".to_string(),
                    "export const v = 'top-a';".to_string(),
                ),
                (
                    "http://example.com/dir/top-b.js".to_string(),
                    "export const v = 'top-b';".to_string(),
                ),
                (
                    "http://example.com/dir/top-c.js".to_string(),
                    "export const v = 'top-c';".to_string(),
                ),
            ]),
            seen,
        );
        let map = crate::import_map::ImportMap::parse(
            r#"{"imports": {
                "a": "./top-a.js",
                "b": "./top-b.js",
                "c": "./top-c.js",
                "x": "./top-x.js"
            }, "scopes": {
                "/scope2/": {"a": "./scope2-a.js", "x": null}
            }}"#,
            "http://example.com/dir/page.html",
        )
        .unwrap();
        rt.set_import_map(Some(map));
        rt.eval_module(
            "import { v as a } from 'a'; import { v as b } from 'b'; import { v as c } from 'c'; globalThis.__a = a; globalThis.__b = b; globalThis.__c = c; globalThis.__resolved = import.meta.resolve('a');",
            "http://example.com/scope2/r.mjs",
        )
        .0.unwrap();
        assert_eq!(eval_str(&mut rt, "globalThis.__a"), "scope2-a");
        assert_eq!(eval_str(&mut rt, "globalThis.__b"), "top-b");
        assert_eq!(eval_str(&mut rt, "globalThis.__c"), "top-c");
        assert_eq!(
            eval_str(&mut rt, "globalThis.__resolved"),
            "http://example.com/dir/scope2-a.js"
        );
        // Same specifier from outside the scope: top-level.
        rt.eval_module(
            "import { v as a } from 'a'; globalThis.__a1 = a;",
            "http://example.com/scope1/r.mjs",
        )
        .0.unwrap();
        assert_eq!(eval_str(&mut rt, "globalThis.__a1"), "top-a");
        // A `null` entry in the scope blocks, even though
        // top-level maps the specifier.
        let err = rt
            .eval_module(
                "import { v as x } from 'x'; globalThis.__x = x;",
                "http://example.com/scope2/r.mjs",
            )
            .0
            .unwrap_err();
        assert!(
            err.message.contains("blocked by import map: x"),
            "message: {}",
            err.message
        );
    }

    /// M173 §1.2 (HTML §8.1.5.1 step 5): a worker's import map
    /// is EMPTY — the document's map is NOT inherited, even
    /// though the worker shares the document's `SharedDocState`.
    /// The M136 §5.5 wording was true only in the narrow sense
    /// that `set_import_map` is never called on a worker runtime;
    /// a probe on the M172 binary showed the shared state
    /// leaking the map into the worker's loader (a worker bare
    /// `import()` RESOLVED through it). The worker gate lives in
    /// `VeyraModuleLoader::import_map`, not in the shared state.
    #[test]
    fn module_worker_import_map_is_empty() {
        let seen = seen_urls();
        let mut rt = module_runtime(
            HashMap::from([
                (
                    "http://example.com/lib.js".to_string(),
                    "export const v = 'lib-ok';".to_string(),
                ),
                (
                    "http://example.com/lib2.js".to_string(),
                    "export const v = 'lib2-ok';".to_string(),
                ),
            ]),
            seen,
        );
        let map = crate::import_map::ImportMap::parse(
            r#"{"imports": {"my-lib": "./lib.js"}}"#,
            "http://example.com/page.html",
        )
        .unwrap();
        rt.set_import_map(Some(map));
        // Sanity: the bare specifier resolves in the MAIN runtime.
        rt.eval_module(
            "import { v } from 'my-lib'; globalThis.__lib = v;",
            "http://example.com/page.html",
        )
        .0
        .unwrap();
        assert_eq!(eval_str(&mut rt, "globalThis.__lib"), "lib-ok");
        // The worker runtime shares the document's state — but
        // its loader sees an empty map.
        let shared = rt.shared_doc();
        let mut worker = BoaRuntime::new_worker(&shared).unwrap();
        worker.set_worker_id(1);
        let err = worker
            .eval_module(
                "import { v } from 'my-lib'; globalThis.__bare = v;",
                "http://example.com/w.js",
            )
            .0
            .unwrap_err();
        assert!(
            err.message
                .contains("bare specifier not supported (no import maps): my-lib"),
            "message: {}",
            err.message
        );
        // …while a URL-like import in the same worker still works.
        worker
            .eval_module(
                "import { v } from './lib2.js'; globalThis.__rel = v;",
                "http://example.com/w.js",
            )
            .0
            .unwrap();
        assert_eq!(eval_str(&mut worker, "globalThis.__rel"), "lib2-ok");
    }

    /// M139 (M135 §5.4 CORRECTED): `import.meta.resolve()` with
    /// zero arguments does NOT throw an arity error — the live
    /// HTML Standard builds `resolve` as a plain builtin
    /// (`CreateBuiltinFunction`, no WebIDL interface), whose
    /// first step is `ToString(specifier)`. The missing argument
    /// converts like `undefined` and resolution of
    /// `"undefined"` fails with the resolver's TypeError. This
    /// pins that behavior: the message names the `"undefined"`
    /// specifier and contains no arity wording.
    #[test]
    fn module_resolve_zero_args_converts_like_undefined() {
        let mut rt = BoaRuntime::new_empty().unwrap();
        rt.eval_module(
            "globalThis.__r = (() => { try { import.meta.resolve(); return 'no-throw'; } catch (e) { return e.name + ':' + e.message; } })();",
            "http://example.com/page.html",
        )
        .0.unwrap();
        let got = eval_str(&mut rt, "globalThis.__r");
        assert!(
            got.starts_with("TypeError:"),
            "0-arg resolve must throw TypeError, got: {got}"
        );
        assert!(got.contains("undefined"), "message: {got}");
        assert!(
            !got.contains("1 argument required"),
            "no WebIDL arity error exists for this builtin: {got}"
        );
    }

    /// M139: explicit `undefined` behaves identically to zero
    /// arguments (same conversion, same message), and a 1-arg
    /// relative specifier still resolves (no regression from
    /// the 0-arg pin).
    #[test]
    fn module_resolve_explicit_undefined_matches_zero_args() {
        let mut rt = BoaRuntime::new_empty().unwrap();
        rt.eval_module(
            "globalThis.__r = (() => { try { import.meta.resolve(undefined); return 'no-throw'; } catch (e) { return e.name + ':' + e.message; } })(); \
             globalThis.__s = (() => { try { return import.meta.resolve('./x.js'); } catch (e) { return e.name + ':' + e.message; } })();",
            "http://example.com/page.html",
        )
        .0.unwrap();
        assert_eq!(
            eval_str(&mut rt, "globalThis.__r"),
            "TypeError:bare specifier not supported (no import maps): undefined"
        );
        assert_eq!(
            eval_str(&mut rt, "globalThis.__s"),
            "http://example.com/x.js"
        );
    }

    #[test]
    fn module_import_map_unmapped_keeps_old_message_without_map() {
        // No map registered: the bare-specifier failure keeps the
        // M135 message verbatim (M135 gates pin it).
        let mut rt = BoaRuntime::new_empty().unwrap();
        rt.eval_module(
            "globalThis.__r = (() => { try { import.meta.resolve('lodash'); return 'no-throw'; } catch (e) { return e.name + ':' + e.message; } })();",
            "http://example.com/page.html",
        )
        .0.unwrap();
        assert_eq!(
            eval_str(&mut rt, "globalThis.__r"),
            "TypeError:bare specifier not supported (no import maps): lodash"
        );
    }

    #[test]
    fn module_bare_specifier_fails() {
        let seen = seen_urls();
        let mut rt = module_runtime(HashMap::new(), seen);
        let err = rt
            .eval_module("import 'lodash';", "http://example.com/page.html")
            .0.unwrap_err();
        assert!(err.message.contains("bare specifier"), "message: {}", err.message);
    }

    // M137: the cross-origin half of this test moved out — a
    // cross-origin import now LOADS (see
    // `module_cross_origin_import_loads`); only the bad-scheme
    // half stays here.
    #[test]
    fn module_bad_scheme_fails() {
        let seen = seen_urls();
        let mut rt = module_runtime(HashMap::new(), seen);
        let err = rt
            .eval_module("import 'veyra:internal';", "http://example.com/page.html")
            .0.unwrap_err();
        assert!(
            err.message.contains("unsupported module scheme"),
            "message: {}",
            err.message
        );
    }

    #[test]
    fn module_cross_origin_import_loads() {
        // M137: the loader no longer gates on origin — the
        // resolved cross-origin URL goes to the fetch hook.
        let seen = seen_urls();
        let mut rt = module_runtime(
            HashMap::from([(
                "https://other.com/x.js".to_string(),
                "export const v = 'x-ok';".to_string(),
            )]),
            seen.clone(),
        );
        rt.eval_module(
            "import { v } from 'https://other.com/x.js'; window.__x = v;",
            "http://example.com/page.html",
        )
        .0
        .unwrap();
        assert_eq!(eval_str(&mut rt, "window.__x"), "x-ok");
        assert_eq!(
            seen.borrow().as_slice(),
            ["https://other.com/x.js".to_string()]
        );
    }

    #[test]
    fn module_cross_origin_transitive_import_loads() {
        // other.com/mid.js imports './leaf.js' — relative to the
        // cross-origin module itself, so the leaf is other.com too.
        let seen = seen_urls();
        let mut rt = module_runtime(
            HashMap::from([
                (
                    "https://other.com/mid.js".to_string(),
                    "import { v } from './leaf.js'; export const w = 'mid-' + v;"
                        .to_string(),
                ),
                (
                    "https://other.com/leaf.js".to_string(),
                    "export const v = 'leaf-ok';".to_string(),
                ),
            ]),
            seen,
        );
        rt.eval_module(
            "import { w } from 'https://other.com/mid.js'; window.__w = w;",
            "http://example.com/page.html",
        )
        .0
        .unwrap();
        assert_eq!(eval_str(&mut rt, "window.__w"), "mid-leaf-ok");
    }

    #[test]
    fn module_cross_origin_missing_fails_through_fetch_error() {
        // M137: a cross-origin import that cannot be fetched fails
        // through the EXISTING fetch-error path — the message is
        // the hook's error, never the deleted "not supported" one.
        let seen = seen_urls();
        let mut rt = module_runtime(HashMap::new(), seen);
        let err = rt
            .eval_module(
                "import 'https://other.com/gone.js';",
                "http://example.com/page.html",
            )
            .0
            .unwrap_err();
        assert!(
            !err.message.contains("not supported"),
            "message: {}",
            err.message
        );
        assert!(
            err.message.contains("could not find module"),
            "message: {}",
            err.message
        );
    }

    #[test]
    fn module_cross_origin_import_map_entry_loads() {
        // M136 + M137 composition: a map entry pointing at a
        // cross-origin URL loads through the bare import and
        // through import.meta.resolve.
        let seen = seen_urls();
        let mut rt = module_runtime(
            HashMap::from([(
                "https://other.com/x.js".to_string(),
                "export const v = 'x-ok';".to_string(),
            )]),
            seen,
        );
        let map = crate::import_map::ImportMap::parse(
            r#"{"imports": {"x-lib": "https://other.com/x.js"}}"#,
            "http://example.com/page.html",
        )
        .unwrap();
        rt.set_import_map(Some(map));
        rt.eval_module(
            "import { v } from 'x-lib'; window.__x = v; window.__r = import.meta.resolve('x-lib');",
            "http://example.com/page.html",
        )
        .0
        .unwrap();
        assert_eq!(eval_str(&mut rt, "window.__x"), "x-ok");
        assert_eq!(eval_str(&mut rt, "window.__r"), "https://other.com/x.js");
    }

    #[test]
    fn module_cross_origin_import_meta_url() {
        // A cross-origin module's import.meta.url is its own
        // cross-origin URL (mirrors gate check 5).
        let seen = seen_urls();
        let mut rt = module_runtime(
            HashMap::from([(
                "https://other.com/u.js".to_string(),
                "export const u = import.meta.url;".to_string(),
            )]),
            seen,
        );
        rt.eval_module(
            "import { u } from 'https://other.com/u.js'; window.__u = u;",
            "http://example.com/page.html",
        )
        .0
        .unwrap();
        assert_eq!(
            eval_str(&mut rt, "window.__u"),
            "https://other.com/u.js"
        );
    }

    #[test]
    fn module_missing_export_and_syntax_error_fail() {
        let seen = seen_urls();
        let mut rt = module_runtime(
            HashMap::from([
                (
                    "http://example.com/b.js".to_string(),
                    "export const x = 41;".to_string(),
                ),
                (
                    "http://example.com/bad.js".to_string(),
                    "export const broken = ;".to_string(),
                ),
            ]),
            seen,
        );
        let err = rt
            .eval_module(
                "import { nope } from './b.js'; window.__link = 1;",
                "http://example.com/page.html",
            )
            .0.unwrap_err();
        assert!(!err.message.is_empty(), "link error is recorded");
        assert_eq!(eval(&mut rt, "typeof window.__link"), JsValue::String("undefined".to_string()));
        let err = rt
            .eval_module(
                "import { broken } from './bad.js'; window.__bad = 1;",
                "http://example.com/page.html",
            )
            .0.unwrap_err();
        assert!(!err.message.is_empty(), "syntax error is recorded");
        assert_eq!(eval(&mut rt, "typeof window.__bad"), JsValue::String("undefined".to_string()));
    }

    #[test]
    fn module_missing_specifier_fails() {
        let seen = seen_urls();
        let mut rt = module_runtime(HashMap::new(), seen);
        let err = rt
            .eval_module(
                "import { q } from './nope.js';",
                "http://example.com/page.html",
            )
            .0.unwrap_err();
        assert!(err.message.contains("could not find module"), "message: {}", err.message);
    }

    #[test]
    fn module_no_hook_import_fails_but_entry_parses() {
        let mut doc = parse_document("<html><body></body></html>").document;
        doc.url = Some("http://example.com/page.html".to_string());
        let mut rt = BoaRuntime::new(&doc).unwrap();
        // No hook installed: the entry itself runs, its import fails.
        rt.eval_module("window.__entry = 1;", "http://example.com/page.html")
            .0.unwrap();
        assert_eq!(eval_num(&mut rt, "window.__entry"), 1.0);
        let err = rt
            .eval_module(
                "import { x } from './b.js';",
                "http://example.com/page.html",
            )
            .0.unwrap_err();
        assert!(err.message.contains("no fetch hook"), "message: {}", err.message);
    }

    #[test]
    fn module_classic_global_readable_module_let_scoped() {
        let seen = seen_urls();
        let mut rt = module_runtime(HashMap::new(), seen);
        eval(&mut rt, "var classicVar = 10; window.classicWin = 20;");
        rt.eval_module(
            "window.__fromMod = classicVar + window.classicWin; let modLet = 99; window.__modLet = modLet;",
            "http://example.com/page.html",
        )
        .0.unwrap();
        assert_eq!(eval_num(&mut rt, "window.__fromMod"), 30.0);
        assert_eq!(eval_num(&mut rt, "window.__modLet"), 99.0);
        // A classic script cannot read the module's top-level `let`.
        assert_eq!(
            eval_str(&mut rt, "typeof modLet"),
            "undefined"
        );
        let err = rt.eval("modLet;", "test").unwrap_err();
        assert!(
            err.message.contains("ReferenceError") || err.message.contains("not defined"),
            "message: {}",
            err.message
        );
    }

    #[test]
    fn module_exports_listing() {
        let seen = seen_urls();
        let mut rt = module_runtime(HashMap::new(), seen);
        let exports = rt
            .eval_module_exports(
                "export const a = 1; export default function f() { return 2; } export const b = 'x';",
                "http://example.com/page.html",
            )
            .unwrap();
        // The namespace also carries Symbol.toStringTag ("Module");
        // export names are the string keys (order is Boa's).
        let mut by_name: HashMap<String, JsValue> = HashMap::new();
        for (name, value) in &exports {
            if !name.starts_with("Symbol(") {
                by_name.insert(name.clone(), value.clone());
            }
        }
        assert_eq!(by_name.len(), 3);
        assert_eq!(by_name["a"], JsValue::Number(1.0));
        assert_eq!(by_name["b"], JsValue::String("x".to_string()));
        assert!(matches!(by_name["default"], JsValue::Object(_)));
        // Side-effect-only module: empty namespace, still runs.
        let exports = rt
            .eval_module_exports("window.__se = 1;", "http://example.com/page.html")
            .unwrap();
        assert!(exports.is_empty());
        assert_eq!(eval_num(&mut rt, "window.__se"), 1.0);
    }

    #[test]
    fn module_eval_module_cached_reuses_parsed_module() {
        let seen = seen_urls();
        let mut rt = module_runtime(
            HashMap::from([(
                "http://example.com/m.js".to_string(),
                "window.__m = (window.__m || 0) + 1; export const v = 1;".to_string(),
            )]),
            seen,
        );
        let first = rt
            .eval_module_cached("window.__m = (window.__m || 0) + 1;", "http://example.com/m.js")
            .0.unwrap();
        assert_eq!(first, 1);
        assert_eq!(eval_num(&mut rt, "window.__m"), 1.0);
        // Second evaluation of the same URL: no re-run, 0 newly loaded.
        let second = rt
            .eval_module_cached("window.__m = (window.__m || 0) + 1;", "http://example.com/m.js")
            .0.unwrap();
        assert_eq!(second, 0);
        assert_eq!(eval_num(&mut rt, "window.__m"), 1.0);
    }

    /// M118 §2.1: module namespace identity across realms. The
    /// same module URL evaluated in the main runtime and in a
    /// sandbox runtime (same shared document state) must give
    /// DISTINCT namespace objects, run its body once PER realm,
    /// and keep exported mutable state isolated per realm. (The
    /// spec rule: each realm has its own module map — a module
    /// instance is per-realm, never shared.)
    #[test]
    fn module_identity_distinct_across_realms() {
        const MOD_URL: &str = "http://example.com/m.js";
        const MOD_SRC: &str = "window.__runs = (window.__runs || 0) + 1; export let x = 1; export function setX(v) { x = v; } export function getX() { return x; }";
        let seen = seen_urls();
        let mut main = module_runtime(
            HashMap::from([(MOD_URL.to_string(), MOD_SRC.to_string())]),
            seen.clone(),
        );
        // Main realm: body runs once.
        assert_eq!(main.eval_module_cached(MOD_SRC, MOD_URL).0.unwrap(), 1);
        assert_eq!(eval_num(&mut main, "window.__runs"), 1.0);
        // Sandbox realm (same shared doc state, own loader):
        // body runs once HERE too — not zero (shared instance)
        // and not two (double evaluation).
        let mut sbx = BoaRuntime::new_sandbox(&main.shared_doc()).expect("sandbox builds");
        assert_eq!(sbx.eval_module_cached(MOD_SRC, MOD_URL).0.unwrap(), 1);
        assert_eq!(eval_num(&mut sbx, "window.__runs"), 1.0);
        assert_eq!(eval_num(&mut main, "window.__runs"), 1.0);
        // Distinct namespaces: `GetModuleNamespace` is cached
        // per module instance (Boa 0.22 `Module::namespace`), so
        // two calls on the SAME module give the SAME object —
        // and the two realms' objects must differ.
        let ns_main = main
            .module_loader
            .cached(MOD_URL)
            .expect("main cached the module")
            .namespace(&mut main.context);
        let ns_main_again = main
            .module_loader
            .cached(MOD_URL)
            .expect("main cached the module")
            .namespace(&mut main.context);
        assert_eq!(ns_main, ns_main_again, "namespace() is stable per module");
        let ns_sbx = sbx
            .module_loader
            .cached(MOD_URL)
            .expect("sandbox cached the module")
            .namespace(&mut sbx.context);
        assert_ne!(ns_main, ns_sbx, "namespaces differ across realms");
        // Mutable state is isolated: mutate via dynamic import
        // in main, read back in the sandbox.
        let after_set = main
            .eval_awaited(
                "import('http://example.com/m.js').then(ns => { ns.setX(42); return ns.getX(); })",
                "test",
                None,
            )
            .expect("dynamic import in main settles");
        assert_eq!(after_set, JsValue::Number(42.0));
        let sbx_x = sbx
            .eval_awaited(
                "import('http://example.com/m.js').then(ns => ns.getX())",
                "test",
                None,
            )
            .expect("dynamic import in sandbox settles");
        assert_eq!(sbx_x, JsValue::Number(1.0), "sandbox still sees x = 1");
        // Neither mutation nor the dynamic imports re-ran the body.
        assert_eq!(eval_num(&mut main, "window.__runs"), 1.0);
        assert_eq!(eval_num(&mut sbx, "window.__runs"), 1.0);
        // The entry modules were parsed from the given source;
        // no fetch hook call was needed (both loaders had the
        // entry cached by the time `import()` ran).
        assert!(seen.borrow().is_empty(), "no module fetch: {:?}", seen.borrow());
    }

    /// M118 §2.1(4) control: within ONE realm, the same URL
    /// gives the SAME namespace object and does NOT re-run the
    /// body — `import()` twice returns `===` identical
    /// namespaces.
    #[test]
    fn module_identity_same_realm_reuses_namespace() {
        const MOD_URL: &str = "http://example.com/m.js";
        const MOD_SRC: &str = "window.__runs = (window.__runs || 0) + 1; export const v = 7;";
        let seen = seen_urls();
        let mut rt = module_runtime(
            HashMap::from([(MOD_URL.to_string(), MOD_SRC.to_string())]),
            seen,
        );
        assert_eq!(rt.eval_module_cached(MOD_SRC, MOD_URL).0.unwrap(), 1);
        assert_eq!(rt.eval_module_cached(MOD_SRC, MOD_URL).0.unwrap(), 0);
        assert_eq!(eval_num(&mut rt, "window.__runs"), 1.0);
        let ns_a = rt
            .module_loader
            .cached(MOD_URL)
            .expect("module cached")
            .namespace(&mut rt.context);
        let ns_b = rt
            .module_loader
            .cached(MOD_URL)
            .expect("module cached")
            .namespace(&mut rt.context);
        assert_eq!(ns_a, ns_b, "same realm, same module: one namespace object");
        let same = rt
            .eval_awaited(
                "(async () => { const a = await import('http://example.com/m.js'); const b = await import('http://example.com/m.js'); return a === b; })()",
                "test",
                None,
            )
            .expect("dynamic imports settle");
        assert_eq!(same, JsValue::Bool(true));
        assert_eq!(eval_num(&mut rt, "window.__runs"), 1.0, "body ran once");
    }

    /// M119 §3: engine-driven `load` delivery into a sandbox
    /// realm. `dispatch_load_in_sandbox` fires the sandbox
    /// runtime's OWN window `load` entries — `window.onload`
    /// and `addEventListener("load")` — against the sandbox
    /// global, and does NOT fire the main runtime's
    /// `window.onload` (the realms are independent; the main
    /// `load` is a separate dispatch). It also does NOT run the
    /// body's `onload` attribute: the attribute belongs to the
    /// document realm and lives in main's window slot, never in
    /// a sandbox's — the sandbox walk has nothing to sync. The
    /// document here carries the attribute, so that last
    /// assertion is a real one (a leak would set the counter).
    #[test]
    fn sandbox_load_delivery_fires_sandbox_window_handlers_only() {
        let mut doc =
            parse_document("<html><body onload=\"window.__bodyOnload = (window.__bodyOnload || 0) + 1\"></body></html>")
                .document;
        doc.url = Some("http://example.com/page.html".to_string());
        let mut main = BoaRuntime::new(&doc).unwrap();
        let mut sbx = BoaRuntime::new_sandbox(&main.shared_doc()).expect("sandbox builds");
        eval(
            &mut main,
            "window.onload = () => { window.__mainLoad = (window.__mainLoad || 0) + 1; };",
        );
        eval(
            &mut sbx,
            "window.__sbxLoad = 0; window.__sbxListener = 0; \
             window.onload = () => { window.__sbxLoad = window.__sbxLoad + 1; }; \
             window.addEventListener('load', () => { window.__sbxListener = window.__sbxListener + 1; });",
        );
        assert!(sbx.dispatch_load_in_sandbox());
        assert_eq!(eval_num(&mut sbx, "window.__sbxLoad"), 1.0);
        assert_eq!(eval_num(&mut sbx, "window.__sbxListener"), 1.0);
        assert_eq!(
            eval_num(&mut main, "window.__mainLoad || 0"),
            0.0,
            "sandbox delivery must not fire main's onload"
        );
        assert_eq!(
            eval_num(&mut sbx, "window.__bodyOnload || 0"),
            0.0,
            "the body's onload attribute must not run in the sandbox"
        );
    }

    /// M31: `enumerable_keys` (the `Object.keys` step behind
    /// `object_properties`) must NOT invoke getters. This is
    /// tested at the Rust level, calling the helper directly:
    /// at the CDP level the value-read step of `getProperties`
    /// (pre-existing M27 behaviour) invokes getters too, so a
    /// CDP-level `called == false` assertion could never
    /// separate the two steps. The helper itself only calls
    /// `Object.keys`, which never runs getter code.
    #[test]
    fn enumerable_keys_does_not_invoke_getters() {
        let mut rt = BoaRuntime::new_empty().unwrap();
        let value = eval(
            &mut rt,
            r#"(() => {
                const o = {};
                let called = false;
                Object.defineProperty(o, "g", {
                    get() { called = true; return 1; },
                    enumerable: true,
                });
                o.plain = 2;
                Object.defineProperty(o, "hidden", {
                    value: 3, enumerable: false,
                });
                globalThis.__m31_called = () => called;
                return o;
            })()"#,
        );
        let JsValue::Object(id) = value else {
            panic!("expected an object handle, got {value:?}");
        };
        let obj_value = rt.resolve_object(id).expect("handle resolves");
        let obj = obj_value.as_object().expect("handle is an object");
        let keys = rt.enumerable_keys(&obj).expect("Object.keys succeeds");
        assert!(keys.contains("g"), "enumerable getter key listed: {keys:?}");
        assert!(keys.contains("plain"), "plain key listed: {keys:?}");
        assert!(
            !keys.contains("hidden"),
            "non-enumerable key NOT listed: {keys:?}"
        );
        assert!(
            !eval_bool(&mut rt, "globalThis.__m31_called()"),
            "getter was not invoked by enumerable_keys"
        );
    }

    /// M31: `enumerable_keys` on a real array lists the indices
    /// but not `length` — the exact distinction Playwright's
    /// `page.$$` needs.
    #[test]
    fn enumerable_keys_array_lists_indices_not_length() {
        let mut rt = BoaRuntime::new_empty().unwrap();
        let value = eval(&mut rt, "[10, 20, 30]");
        let JsValue::Object(id) = value else {
            panic!("expected an array handle, got {value:?}");
        };
        let obj_value = rt.resolve_object(id).expect("handle resolves");
        let obj = obj_value.as_object().expect("handle is an object");
        let keys = rt.enumerable_keys(&obj).expect("Object.keys succeeds");
        assert!(keys.contains("0"), "index 0 listed: {keys:?}");
        assert!(keys.contains("1"), "index 1 listed: {keys:?}");
        assert!(keys.contains("2"), "index 2 listed: {keys:?}");
        assert!(!keys.contains("length"), "length NOT listed: {keys:?}");
    }

    // M47 Phase 2: `release_document` must drop the style hook
    // (and with it the captured snapshot), the listeners, and the
    // document root — a plain drop does not (Boa's thread-local
    // heap keeps the native closures alive).
    #[test]
    fn release_document_drops_hooks_and_root() {
        let doc = parse_document("<html><body><p>hi</p></body></html>").document;
        let orig_root_ptr = Rc::as_ptr(&doc.root) as usize;
        let mut rt = BoaRuntime::new(&doc).expect("runtime creation");
        let sentinel = Rc::new(42u32);
        let probe = sentinel.clone();
        let hook: StyleHook = Rc::new(move |_node: &NodeRef| {
            let _ = &sentinel;
            None
        });
        rt.set_style_hook(hook);
        let _ = eval(&mut rt, "document.body.addEventListener('click', () => {}); 1");
        assert!(rt.state.borrow().shared.borrow().style_hook.is_some());
        assert!(!rt.state.borrow().listeners.is_empty());
        assert_eq!(Rc::strong_count(&probe), 2);
        rt.release_document();
        assert!(rt.state.borrow().shared.borrow().style_hook.is_none());
        assert!(rt.state.borrow().listeners.is_empty());
        assert!(rt.state.borrow().shared.borrow().layout_hook.is_none());
        assert!(rt.state.borrow().shared.borrow().fetch_hook.is_none());
        assert_eq!(Rc::strong_count(&probe), 1, "hook dropped");
        assert_ne!(
            Rc::as_ptr(&rt.state.borrow().shared.borrow().document_root) as usize,
            orig_root_ptr,
            "document root reset to a fresh empty document"
        );
    }

    // M66 Gate 0 (runtime level): the click default action,
    // the `submit`-event chain, and the Enter rule.
    const FORM_RT_HTML: &str = r##"<html><body>
      <form id="f" action="/form-echo" method="post">
        <input type="text" id="q" name="q" value="hi">
        <input type="checkbox" id="agree" name="agree" value="yes">
        <input type="radio" id="r1" name="color" value="red">
        <input type="radio" id="r2" name="color" value="blue">
        <input type="submit" id="go" name="send" value="Go">
      </form>
      <form id="g" action="/form-echo" method="get">
        <input type="text" id="only" name="only" value="x">
      </form>
      <form id="h" action="/form-echo" method="get">
        <input type="text" id="two1" name="a" value="1">
        <input type="text" id="two2" name="b" value="2">
      </form>
      <a id="nav" href="/page2.html">Go</a>
      <a id="frag" href="#top">Frag</a>
      <a id="blank" href="/page2.html" target="_blank">Blank</a>
      <a id="wrap" href="/page3.html"><span id="wrap-span">Wrapped</span></a>
      <a id="mail" href="mailto:a@b.c">Mail</a>
    </body></html>"##;

    fn form_runtime() -> BoaRuntime {
        let mut doc = parse_document(FORM_RT_HTML).document;
        doc.url = Some("http://127.0.0.1/page-form.html".to_string());
        BoaRuntime::new(&doc).expect("runtime creation")
    }

    #[test]
    fn click_toggles_checkbox_and_fires_input_change() {
        let mut rt = form_runtime();
        let agree = get_element_by_id(&rt.state.borrow().shared.borrow().document_root.clone(), "agree").unwrap();
        eval(
            &mut rt,
            r#"
            window.__log = [];
            const a = document.getElementById('agree');
            a.addEventListener('input', () => window.__log.push('input'));
            a.addEventListener('change', () => window.__log.push('change'));
            "#,
        );
        assert!(rt.dispatch_click(&agree));
        assert_eq!(eval_bool(&mut rt, "document.getElementById('agree').checked"), true);
        assert_eq!(eval_str(&mut rt, "window.__log.join(',')"), "input,change");
        assert!(rt.dispatch_click(&agree));
        assert_eq!(eval_bool(&mut rt, "document.getElementById('agree').checked"), false);
    }

    #[test]
    fn click_radio_sets_group() {
        let mut rt = form_runtime();
        let root = rt.state.borrow().shared.borrow().document_root.clone();
        let r1 = get_element_by_id(&root, "r1").unwrap();
        let r2 = get_element_by_id(&root, "r2").unwrap();
        assert!(rt.dispatch_click(&r2));
        assert_eq!(eval_bool(&mut rt, "document.getElementById('r2').checked"), true);
        assert_eq!(eval_bool(&mut rt, "document.getElementById('r1').checked"), false);
        assert!(rt.dispatch_click(&r1));
        assert_eq!(eval_bool(&mut rt, "document.getElementById('r1').checked"), true);
        assert_eq!(eval_bool(&mut rt, "document.getElementById('r2').checked"), false);
    }

    #[test]
    fn click_submit_queues_post_and_prevented_submit_queues_nothing() {
        let mut rt = form_runtime();
        let root = rt.state.borrow().shared.borrow().document_root.clone();
        let go = get_element_by_id(&root, "go").unwrap();
        assert!(rt.dispatch_click(&go));
        let actions = rt.take_submit_actions();
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].method, "POST");
        assert_eq!(actions[0].url, "http://127.0.0.1/form-echo");
        assert_eq!(
            String::from_utf8(actions[0].body.clone().unwrap()).unwrap(),
            "q=hi&send=Go"
        );
        // A prevented `submit` queues nothing (the checkbox /
        // radio state is untouched by the submit path).
        eval(
            &mut rt,
            "document.getElementById('f').addEventListener('submit', (e) => e.preventDefault());",
        );
        assert!(rt.dispatch_click(&go));
        assert!(rt.take_submit_actions().is_empty());
    }

    #[test]
    fn form_submit_skips_submit_event_and_request_submit_fires_it() {
        let mut rt = form_runtime();
        eval(
            &mut rt,
            r#"
            window.__submits = 0;
            window.__submitter = 'none';
            document.getElementById('f').addEventListener('submit', (e) => {
              window.__submits += 1;
              window.__submitter = e.submitter ? e.submitter.id : 'null';
            });
            "#,
        );
        eval(&mut rt, "document.getElementById('f').submit();");
        assert_eq!(eval_num(&mut rt, "window.__submits"), 0.0);
        assert_eq!(rt.take_submit_actions().len(), 1);
        eval(
            &mut rt,
            "document.getElementById('f').requestSubmit(document.getElementById('go'));",
        );
        assert_eq!(eval_num(&mut rt, "window.__submits"), 1.0);
        assert_eq!(eval_str(&mut rt, "window.__submitter"), "go");
        assert_eq!(rt.take_submit_actions().len(), 1);
        // A non-submit-button submitter is a TypeError.
        let err = rt.eval(
            "document.getElementById('f').requestSubmit(document.getElementById('q'));",
            "test",
        );
        assert!(err.is_err());
    }

    #[test]
    fn enter_rule_button_single_input_two_inputs() {
        let mut rt = form_runtime();
        // Form `f` HAS a submit button: Enter submits with it.
        eval(&mut rt, "document.getElementById('q').focus();");
        rt.dispatch_key_event(KeyEventKind::KeyDown, "Enter", "Enter", "", 13, 0, 0);
        let actions = rt.take_submit_actions();
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].method, "POST");
        // Form `g` has exactly ONE single-line text input and
        // no button: Enter submits (GET, no submitter pair).
        eval(&mut rt, "document.getElementById('only').focus();");
        rt.dispatch_key_event(KeyEventKind::KeyDown, "Enter", "Enter", "", 13, 0, 0);
        let actions = rt.take_submit_actions();
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].method, "GET");
        assert_eq!(actions[0].url, "http://127.0.0.1/form-echo?only=x");
        // Form `h` has TWO text inputs and no button: Enter
        // submits nothing.
        eval(&mut rt, "document.getElementById('two1').focus();");
        rt.dispatch_key_event(KeyEventKind::KeyDown, "Enter", "Enter", "", 13, 0, 0);
        assert!(rt.take_submit_actions().is_empty());
    }

    #[test]
    fn shift_applies_to_lowercase_letter() {
        // M67: Shift + 'a' reports key "A" and inserts "A"
        // (Chrome behaviour) — the runtime used to pass `key`
        // / `text` through unchanged, so the BiDi Gate 1 step
        // 10 pin (and the same CDP path) saw key "a".
        let mut rt = form_runtime();
        eval(
            &mut rt,
            "window.__keys = []; document.getElementById('q').addEventListener('keydown', (e) => window.__keys.push(e.key + '/' + e.code + '/' + e.shiftKey));",
        );
        eval(&mut rt, "document.getElementById('q').value = '';");
        eval(&mut rt, "document.getElementById('q').focus();");
        // No shift: 'a' stays 'a'.
        rt.dispatch_key_event(KeyEventKind::KeyDown, "a", "KeyA", "a", 65, 0, 0);
        assert_eq!(
            eval_str(&mut rt, "window.__keys.join(',')"),
            "a/KeyA/false"
        );
        assert_eq!(
            eval_str(&mut rt, "document.getElementById('q').value"),
            "a"
        );
        // Shift held (modifiers 8, as the BiDi server computes
        // them once Shift is in the held set): 'a' becomes 'A'.
        rt.dispatch_key_event(KeyEventKind::KeyDown, "Shift", "ShiftLeft", "", 16, 1, 8);
        rt.dispatch_key_event(KeyEventKind::KeyDown, "a", "KeyA", "a", 65, 0, 8);
        assert_eq!(
            eval_str(&mut rt, "window.__keys.join(',')"),
            "a/KeyA/false,Shift/ShiftLeft/true,A/KeyA/true"
        );
        assert_eq!(
            eval_str(&mut rt, "document.getElementById('q').value"),
            "aA"
        );
        rt.dispatch_key_event(KeyEventKind::KeyUp, "a", "KeyA", "", 65, 0, 8);
        rt.dispatch_key_event(KeyEventKind::KeyUp, "Shift", "ShiftLeft", "", 16, 1, 8);
        // Shift released: 'b' stays lowercase again.
        rt.dispatch_key_event(KeyEventKind::KeyDown, "b", "KeyB", "b", 66, 0, 0);
        assert_eq!(
            eval_str(&mut rt, "document.getElementById('q').value"),
            "aAb"
        );
    }

    #[test]
    fn click_on_anchor_queues_get_navigation() {
        // M67: the click default action on `<a href>` queues
        // a plain GET navigation for the engine drain.
        let mut rt = form_runtime();
        let nav = get_element_by_id(&rt.state.borrow().shared.borrow().document_root.clone(), "nav").unwrap();
        assert!(rt.dispatch_click(&nav));
        let actions = rt.take_navigate_actions();
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].url, "http://127.0.0.1/page2.html");
        assert!(rt.take_navigate_actions().is_empty());
    }

    #[test]
    fn anchor_click_edge_cases_queue_nothing() {
        let mut rt = form_runtime();
        let root = rt.state.borrow().shared.borrow().document_root.clone();
        // M214: target=_blank queues a popup navigation.
        let blank = get_element_by_id(&root, "blank").unwrap();
        assert!(rt.dispatch_click(&blank));
        let actions = rt.take_navigate_actions();
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].target.as_deref(), Some("_blank"));
        // mailto:: never fetched, never faked.
        let mail = get_element_by_id(&root, "mail").unwrap();
        assert!(rt.dispatch_click(&mail));
        assert!(rt.take_navigate_actions().is_empty());
    }

    #[test]
    fn anchor_click_fragment_only_queues_for_drain() {
        // M100: a fragment-only click DOES queue a
        // `NavigateAction` now — the old handler-side
        // same-document gate is gone (it compared a
        // fragment-free resolved URL against a
        // fragment-carrying `document_url`, which broke once
        // fragments arrived). The decision moved to the
        // engine drain (`apply_fragment_only`): same display
        // form → update `document_url` + the history entry
        // in place, no refetch, no new entry. The handler
        // cannot do that itself — the tab URL and the history
        // entry live in the engine, not the runtime — so the
        // action must reach the drain. The in-place outcome
        // is proven at the engine level by
        // `location_anchor_clicks` (engine-api).
        let mut rt = form_runtime();
        let root = rt.state.borrow().shared.borrow().document_root.clone();
        let frag = get_element_by_id(&root, "frag").unwrap();
        assert!(rt.dispatch_click(&frag));
        let actions = rt.take_navigate_actions();
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].url, "http://127.0.0.1/page-form.html#top");
    }

    #[test]
    fn location_hash_setter_queues_fragment_navigation() {
        // M174: `location.hash = "section2"` queues a push
        // `NavigateAction` to the fragment URL for the drain.
        let mut rt = form_runtime();
        eval(&mut rt, "location.hash = 'section2';");
        let actions = rt.take_navigate_actions();
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].url, "http://127.0.0.1/page-form.html#section2");
        assert!(!actions[0].replace);
        assert!(rt.take_navigate_actions().is_empty());
    }

    #[test]
    fn location_hash_same_fragment_queues_nothing() {
        // M174: spec step 8 bailout — setting the hash to the
        // current fragment queues nothing (no push, no
        // hashchange).
        let mut rt = form_runtime();
        rt.set_document_url("http://127.0.0.1/page-form.html#section1".to_string());
        eval(&mut rt, "location.hash = location.hash;");
        assert!(rt.take_navigate_actions().is_empty());
        eval(&mut rt, "location.hash = '#section1';");
        assert!(rt.take_navigate_actions().is_empty());
    }

    #[test]
    fn location_hash_empty_removes_fragment() {
        // M174: empty string is NOT special-cased — it removes
        // the fragment and navigates (fires hashchange at the
        // drain).
        let mut rt = form_runtime();
        rt.set_document_url("http://127.0.0.1/page-form.html#section1".to_string());
        eval(&mut rt, "location.hash = '';");
        let actions = rt.take_navigate_actions();
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].url, "http://127.0.0.1/page-form.html");
        assert!(!actions[0].replace);
    }

    #[test]
    fn location_hash_encodes_spaces() {
        // M174: the setter parses its input in fragment state
        // — `"a b"` becomes `"a%20b"`, not a relative path.
        // (The runtime's `document_url` only moves at the
        // engine drain, so the getter is checked after
        // applying the queued URL, as the drain would.)
        let mut rt = form_runtime();
        eval(&mut rt, "location.hash = 'a b';");
        let actions = rt.take_navigate_actions();
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].url, "http://127.0.0.1/page-form.html#a%20b");
        rt.set_document_url(actions[0].url.clone());
        assert_eq!(eval_str(&mut rt, "location.hash"), "#a%20b");
    }

    #[test]
    fn location_assign_replace_reload_queue() {
        // M174: `assign` queues a push navigation, `replace`
        // queues a replace navigation, `reload` queues a reload
        // action — all for the engine drain, never inline.
        let mut rt = form_runtime();
        eval(&mut rt, "location.assign('/page2');");
        let actions = rt.take_navigate_actions();
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].url, "http://127.0.0.1/page2");
        assert!(!actions[0].replace);
        eval(&mut rt, "location.replace('/page3');");
        let actions = rt.take_navigate_actions();
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].url, "http://127.0.0.1/page3");
        assert!(actions[0].replace);
        eval(&mut rt, "location.reload();");
        assert_eq!(rt.take_reload_actions().len(), 1);
        assert!(rt.take_reload_actions().is_empty());
        eval(&mut rt, "location.reload(true);");
        assert_eq!(rt.take_reload_actions().len(), 1);
    }

    /// M203 A200-H7: 10k reloads coalesce to one pending
    /// reload; 10k navigations cap at the pending limit
    /// with the last destination kept; consecutive history
    /// traversals coalesce by summing.
    #[test]
    fn m203_navigation_queues_coalesce_and_cap() {
        let mut rt = form_runtime();
        eval(&mut rt, "for (let i = 0; i < 10000; i++) location.reload();");
        assert_eq!(rt.take_reload_actions().len(), 1);

        eval(
            &mut rt,
            "for (let i = 0; i < 10000; i++) location.assign('/p' + i);",
        );
        let actions = rt.take_navigate_actions();
        assert_eq!(actions.len(), MAX_PENDING_NAVIGATIONS);
        assert_eq!(actions.last().unwrap().url, "http://127.0.0.1/p9999");

        // Consecutive duplicates coalesce entirely.
        eval(
            &mut rt,
            "for (let i = 0; i < 100; i++) location.assign('/same');",
        );
        assert_eq!(rt.take_navigate_actions().len(), 1);

        // Traversals never coalesce (each fires its own
        // popstate); the queue cap bounds them and excess
        // calls throw SecurityError inside the loop.
        eval(
            &mut rt,
            "let n = 0; try { for (let i = 0; i < 10000; i++) { history.back(); n++; } } catch (e) {} window.__n = n;",
        );
        let actions = rt.take_history_actions();
        assert_eq!(actions.len(), MAX_PENDING_HISTORY_ACTIONS);
        assert!(actions.iter().all(|a| matches!(a, HistoryAction::Traverse { delta: -1 })));

        eval(&mut rt, "history.back(); history.forward();");
        assert_eq!(rt.take_history_actions().len(), 2);
    }

    /// M203 A200-H6: clipboard store origin/grant rules.
    #[test]
    fn m203_clipboard_store_origin_rules() {
        let mut store = ClipboardStore::new();
        assert!(store.can_read(Some("https://b.example"))); // empty
        store.text = "secret".to_string();
        store.writer_origin = Some("https://a.example".to_string());
        assert!(store.can_read(Some("https://a.example")));
        assert!(!store.can_read(Some("https://b.example")));
        assert!(!store.can_read(None));
        store.grant("clipboard-read", Some("https://b.example"));
        assert!(store.can_read(Some("https://b.example")));
        assert!(!store.can_read(Some("https://c.example")));
        store.reset_permissions();
        assert!(!store.can_read(Some("https://b.example")));
        store.grant("clipboard-read", None);
        assert!(store.can_read(Some("https://c.example")));
        store.clear();
        assert!(store.text.is_empty());
        assert!(store.writer_origin.is_none());
    }

    #[test]
    fn location_assign_invalid_throws_syntaxerror() {
        // M174: an unparseable value throws `SyntaxError` and
        // queues nothing (the M125 `href` setter rule, shared
        // via `location_navigate`).
        let mut rt = form_runtime();
        let name = eval_str(
            &mut rt,
            "(() => { try { location.assign('http://'); return 'no-throw'; } catch (e) { return e.name; } })()",
        );
        assert_eq!(name, "SyntaxError");
        assert!(rt.take_navigate_actions().is_empty());
        let name = eval_str(
            &mut rt,
            "(() => { try { location.replace('http://'); return 'no-throw'; } catch (e) { return e.name; } })()",
        );
        assert_eq!(name, "SyntaxError");
        assert!(rt.take_navigate_actions().is_empty());
    }

    #[test]
    fn location_assign_javascript_queues_nothing() {
        // M174: `javascript:` never queues (the engine has no
        // `javascript:` execution path) — same rule as the M125
        // `href` setter.
        let mut rt = form_runtime();
        eval(&mut rt, "location.assign('javascript:window.__x = 1');");
        assert!(rt.take_navigate_actions().is_empty());
        eval(&mut rt, "location.replace('javascript:window.__x = 1');");
        assert!(rt.take_navigate_actions().is_empty());
        assert_eq!(eval_str(&mut rt, "typeof window.__x"), "undefined");
    }

    #[test]
    fn click_on_descendant_of_anchor_navigates() {
        // The hit-test returns the span; the activation
        // behaviour walks up to the enclosing anchor.
        let mut rt = form_runtime();
        let span =
            get_element_by_id(&rt.state.borrow().shared.borrow().document_root.clone(), "wrap-span").unwrap();
        assert!(rt.dispatch_click(&span));
        let actions = rt.take_navigate_actions();
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].url, "http://127.0.0.1/page3.html");
    }

    #[test]
    fn enter_rule_prevented_keypress_submits_nothing() {
        let mut rt = form_runtime();
        eval(
            &mut rt,
            "document.getElementById('only').addEventListener('keypress', (e) => e.preventDefault());",
        );
        eval(&mut rt, "document.getElementById('only').focus();");
        rt.dispatch_key_event(KeyEventKind::KeyDown, "Enter", "Enter", "", 13, 0, 0);
        assert!(rt.take_submit_actions().is_empty());
    }

    #[test]
    fn reset_button_restores_defaults() {
        let html = r#"<html><body>
          <form id="f" action="/x" method="get">
            <input type="text" id="q" name="q" value="hi">
            <input type="checkbox" id="agree" name="agree" checked>
            <select id="pick" name="pick">
              <option value="a">A</option>
              <option value="b" selected>B</option>
            </select>
            <input type="reset" id="rst" value="Reset">
          </form>
        </body></html>"#;
        let mut doc = parse_document(html).document;
        doc.url = Some("http://127.0.0.1/page-form.html".to_string());
        let mut rt = BoaRuntime::new(&doc).expect("runtime creation");
        eval(
            &mut rt,
            r#"
            document.getElementById('q').value = 'changed';
            document.getElementById('agree').checked = false;
            document.getElementById('pick').value = 'a';
            "#,
        );
        let root = rt.state.borrow().shared.borrow().document_root.clone();
        let rst = get_element_by_id(&root, "rst").unwrap();
        assert!(rt.dispatch_click(&rst));
        assert_eq!(eval_str(&mut rt, "document.getElementById('q').value"), "hi");
        assert_eq!(
            eval_bool(&mut rt, "document.getElementById('agree').checked"),
            true
        );
        assert_eq!(eval_str(&mut rt, "document.getElementById('pick').value"), "b");
    }

    // M161: `document.write` state machine — pure tests, no
    // engine drain involved.
    #[test]
    fn document_write_state_multi_arg_join() {
        let mut s = DocumentWriteState::default();
        s.write("<h1>");
        s.write("a");
        s.write("</h1>");
        assert!(s.parser_active());
        assert_eq!(s.buffer(), "<h1>a</h1>");
        assert!(s.close("about:blank"));
        assert_eq!(
            s.take_rewrite(),
            Some(("about:blank".to_string(), "<h1>a</h1>".to_string()))
        );
    }

    #[test]
    fn document_write_state_writeln_adds_lf() {
        let mut s = DocumentWriteState::default();
        s.writeln("line1");
        s.writeln("line2");
        assert_eq!(s.buffer(), "line1\nline2\n");
        assert!(s.close("about:blank"));
        assert_eq!(
            s.take_rewrite().map(|(_, html)| html),
            Some("line1\nline2\n".to_string())
        );
    }

    #[test]
    fn document_write_state_implicit_open() {
        // No `open()` first: the first `write()` opens
        // implicitly (§8.4.3 step 9).
        let mut s = DocumentWriteState::default();
        assert!(!s.parser_active());
        s.write("<p>x</p>");
        assert!(s.parser_active());
        assert_eq!(s.buffer(), "<p>x</p>");
    }

    #[test]
    fn document_write_state_close_without_parser_is_noop() {
        let mut s = DocumentWriteState::default();
        assert!(!s.close("about:blank"));
        assert_eq!(s.take_rewrite(), None);
        // ...and the state is untouched, so a later write
        // still implicitly opens.
        s.write("x");
        assert!(s.parser_active());
    }

    #[test]
    fn document_write_state_take_once_guard() {
        let mut s = DocumentWriteState::default();
        s.write("a");
        assert!(s.close("about:blank"));
        assert!(s.take_rewrite().is_some());
        // A second drain in the same evaluate finds nothing.
        assert_eq!(s.take_rewrite(), None);
        // A second close() overwrites the queued rewrite
        // (same end state as Chrome: the second open cleared
        // the first document).
        s.write("b");
        assert!(s.close("about:blank"));
        assert_eq!(
            s.take_rewrite().map(|(_, html)| html),
            Some("b".to_string())
        );
    }

    // M161: JS-level pins — the bindings exist, `open()` flips
    // readiness to "loading", and WITHOUT an engine drain the
    // document is untouched (drain semantics: the rewrite only
    // lands in `after_js_for_in_realm`).
    #[test]
    fn document_write_bindings_exist_and_open_sets_loading() {
        let mut rt = runtime_for("<html><head><title>Old</title></head><body><p>old</p></body></html>");
        assert_eq!(
            eval_str(
                &mut rt,
                "typeof document.write + ',' + typeof document.writeln + ',' + typeof document.open + ',' + typeof document.close"
            ),
            "function,function,function,function"
        );
        assert_eq!(eval_str(&mut rt, "document.readyState"), "loading");
        eval(&mut rt, "document.open()");
        assert_eq!(eval_str(&mut rt, "document.readyState"), "loading");
        // No engine drain here: the old DOM is still visible.
        assert_eq!(
            eval_str(&mut rt, "document.body.textContent"),
            "old"
        );
        assert_eq!(eval_str(&mut rt, "document.title"), "Old");
    }

    #[test]
    fn document_write_close_without_engine_leaves_dom() {
        let mut rt = runtime_for("<html><body><p>old</p></body></html>");
        eval(
            &mut rt,
            "document.open(); document.write('<h1>baru</h1>'); document.close();",
        );
        // No drain ran: the rewrite is queued, the old DOM
        // stands (the drain-semantics pin, gate check 10).
        assert_eq!(
            eval_str(&mut rt, "document.body.textContent"),
            "old"
        );
        // And `close()` with no parser is a no-op.
        let mut rt2 = runtime_for("<html><body><p>old</p></body></html>");
        eval(&mut rt2, "document.close()");
        assert_eq!(
            eval_str(&mut rt2, "document.body.textContent"),
            "old"
        );
    }

    // M161: `console.debug` exists and records a `Debug`
    // entry (the Playwright `setContent` tag needs the CDP
    // type `"debug"`).
    #[test]
    fn console_debug_records_debug_level() {
        let mut rt = runtime_for("<html><body></body></html>");
        eval(&mut rt, "console.debug('--playwright--set--content--x--')");
        let logs = rt.console_logs();
        assert_eq!(logs.len(), 1);
        assert_eq!(logs[0].level, ConsoleLevel::Debug);
        assert_eq!(logs[0].message, "--playwright--set--content--x--");
    }
}

#[cfg(all(test, not(feature = "js")))]
mod stub_tests {
    use super::*;

    #[test]
    fn stub_is_inert() {
        let mut rt = BoaRuntime::new_empty().unwrap();
        assert!(!rt.js_enabled());
        assert!(rt.eval("1 + 1", "t").is_err());
        assert_eq!(rt.drain_jobs(), 0);
        assert_eq!(rt.tick(Instant::now()), 0);
        assert!(rt.console_logs().is_empty());
        assert!(rt.script_errors().is_empty());
        assert!(!rt.take_mutated());
    }
}
