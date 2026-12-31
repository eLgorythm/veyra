use super::*;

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
pub(crate) const SERIALIZE_MAX_DEPTH: u32 = 512;
/// Maximum serialized nodes per `serialize_object` call (M23):
/// terminates cyclic / heavily-shared graphs that the depth cap
/// alone cannot bound (a cycle re-serializes at every level until
/// the depth cap, and a shared subtree is serialized at every
/// occurrence).
pub(crate) const SERIALIZE_MAX_NODES: usize = 100_000;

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
pub(crate) fn replace_selection(state: &mut InputState, text: &str) {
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
pub(crate) fn delete_selection_or_char(state: &mut InputState, backward: bool) -> bool {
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
pub(crate) fn move_caret(state: &mut InputState, key: &str, shift: bool, is_textarea: bool) {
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
