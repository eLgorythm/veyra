//! The engine-thread actor (M21).
//!
//! The `Engine` is `!Send` (`Rc<RefCell>` DOM, `&mut self`
//! everywhere) and its network path uses `block_on` per fetch, so
//! it lives on ONE dedicated OS thread — the engine thread — and
//! never moves. The tokio server sends commands over
//! `std::sync::mpsc` and awaits replies via `tokio::sync::oneshot`.
//! Commands execute SERIALLY on the engine thread: one command at
//! a time, concurrent clients queue, nothing races. This matches
//! the engine's synchronous nature — it is documented, not hidden.
//!
//! The actor also owns the target-event broadcast: after a command
//! that changes targets (create / close / navigate) it sends a
//! `TargetEvent` on the broadcast channel, so every connected
//! client can be told. The engine thread sends on the channel
//! synchronously (`broadcast::Sender::send` never blocks); a
//! connection with no receiver loses nothing — the channel only
//! exists while the server runs.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle, ThreadId};
use std::time::{Duration, Instant};

use tokio::sync::{broadcast, oneshot};
use veyra_core::Config;
use veyra_engine_api::{
    BidiDisownHandle, BidiLocator, BidiNodeError, BidiStartNode, CallArgument, ClipRect,
    ColorScheme, ConsoleEntry, CookieInput, CookieView, Engine, HistoryEntryView, JsError,
    JsObjectId, JsValue, KeyEventKind, LayoutMetrics, MouseEventKind, NavigationMilestone,
    NetworkEvent, ObjectProperty, ReducedMotion, SelectedFile, TouchEventKind, TouchPointInput,
    AutomationBroker, AutomationEvent, BrokerEvent, EmulationFeature, EmulationValue, FrameEvent, FrameInfo, InterceptDecision, InterceptPhase, InitScriptOwner, WorkerEvent,
    mint_loader_id, RenderingMode,
};

use crate::protocol::{TargetInfo, VersionInfo};

/// What the engine thread tells connected clients about a target.
/// Sent on the broadcast channel AFTER the command that caused it
/// has completed on the engine thread.
#[derive(Debug, Clone)]
pub enum TargetEvent {
    /// A tab was created (`Target.targetCreated`).
    Created { target: TargetInfo },
    /// A tab was closed (`Target.targetDestroyed`).
    Destroyed { target_id: u64 },
    /// A tab's title/URL changed (`Target.targetInfoChanged`).
    InfoChanged { target: TargetInfo },
    /// A tab finished loading (`Page.loadEventFired`). The load
    /// already completed when this is sent — `navigate_network`
    /// returns after the load — so clients see the event AFTER
    /// the `Page.navigate` command's response. That ordering is
    /// honest for a synchronous engine and is recorded in
    /// DEVTOOLS_EVALUATION.md. (M44: the `Page.lifecycleEvent`
    /// sequence is NO LONGER emitted from here — `init` +
    /// `DOMContentLoaded` now fire EARLY, live, via
    /// `NavigationStarted` / `DomContentLoaded` below, and
    /// only `load` is emitted from this burst — and
    /// `Page.frameNavigated` moved to the `DomContentLoaded`
    /// event too: the commit MUST precede the DCL event or
    /// Playwright wipes it from `_firedLifecycleEvents`.)
    /// M163 (revised): NO `ax_root` — the first M163 build
    /// carried the root here and built the full AX tree on
    /// the engine thread inside the navigate tail; the ~3 ms
    /// delay lets the navigate reply win the server's biased
    /// `select!` before `LoadFired` is consumed, splitting
    /// `loadEventFired` out of the response batch and widening
    /// the window where Playwright's post-goto `evaluate` finds
    /// the main-world context destroyed (proven by bisect +
    /// DIAG trace + Playwright-side trace). The root is
    /// fetched by the server's post-command step instead
    /// (`ax_load_complete`), after the reply is determined.
    LoadFired {
        target_id: u64,
        url: String,
        loader_id: String,
        browser_context_id: String,
    },
    /// A navigation STARTED (M44): the engine began a new
    /// document (loader id minted, log emptied). Fired
    /// synchronously from inside the navigation — the server
    /// forwards it live while `Page.navigate` is still in
    /// flight. The `url` is the REQUESTED input, pre-redirect
    /// (Chrome-faithful). CDP: `Page.lifecycleEvent` `"init"`.
    NavigationStarted {
        target_id: u64,
        url: String,
        loader_id: String,
        browser_context_id: String,
    },
    /// A navigation COMMITTED (M98): the document response was
    /// received and the load will proceed. Fired from the
    /// engine's commit point, before parsing — the `url` is the
    /// FINAL one (post-redirect), unlike Started's requested
    /// url. A failed navigation never produces this event, only
    /// Started. BiDi: `browsingContext.navigationCommitted`
    /// (Puppeteer 25.18 waits for it before the load wait).
    /// CDP: no event (empty arm in `event_texts`).
    NavigationCommitted {
        target_id: u64,
        url: String,
        loader_id: String,
        browser_context_id: String,
    },
    /// The document parsed + JS runtime set up, BEFORE
    /// subresources (M44 early DCL). Fired synchronously from
    /// inside the navigation — the server forwards it live.
    /// The `url` is the FINAL url. CDP: `Page.frameNavigated`
    /// (the COMMIT — it must precede the DCL lifecycle event,
    /// see server.rs) + `Page.lifecycleEvent`
    /// `"DOMContentLoaded"` + `Page.domContentEventFired`.
    DomContentLoaded {
        target_id: u64,
        url: String,
        loader_id: String,
        browser_context_id: String,
    },
    /// A same-document URL change (M57): `history.pushState`
    /// / `replaceState` moved the URL without loading a new
    /// document, so there is no new loader id and no lifecycle
    /// burst. Chrome sends `Page.navigatedWithinDocument`
    /// (navigationType `"historyApi"`) for the history API;
    /// Playwright maps it to
    /// `frameCommittedSameDocumentNavigation` and updates
    /// `frame._url` from it — without this event `page.url()`
    /// stays at the pre-pushState URL and `waitForURL` matches
    /// a stale URL (which made Gate 1 step 4's wait resolve
    /// immediately and the title read race the traversal
    /// burst). BiDi: `browsingContext.historyUpdated`
    /// (Puppeteer sets `BrowsingContext.#url` from it).
    NavigatedWithinDocument {
        target_id: u64,
        url: String,
        browser_context_id: String,
    },
    /// A navigation created a NEW document (new JS runtime):
    /// the old execution contexts are gone and new ones exist
    /// — the main world and every isolated world the sessions
    /// created (`Page.createIsolatedWorld`). Sent after
    /// `InfoChanged`, before `LoadFired`. Clients (Playwright
    /// especially) REPLACE their world contexts on navigation
    /// and wait for the fresh `executionContextCreated` events
    /// before any `evaluate` — without this, `page.evaluate`
    /// after a `goto` hangs forever on a `utilityContext()`
    /// promise that never resolves. The context id is the
    /// session's (unchanged across navigations); the CONTENT
    /// behind it is the new document's global.
    ContextsRecreated {
        target_id: u64,
        url: String,
        browser_context_id: String,
        /// M204 A200-M18: the navigation's loader id — the
        /// BiDi side dedups realm-id rotation by it (every
        /// connection forwards the same broadcast).
        loader_id: String,
    },
    /// CDP Network events (M39): the `requestWillBeSent` →
    /// `responseReceived` → `loadingFinished` (or
    /// `loadingFailed`) triplets of one engine call's fetches,
    /// in fetch order, document first. Broadcast AFTER the
    /// command that caused them completed — the same honest
    /// synchronous-burst ordering as `LoadFired`. The server
    /// forwards them only to sessions on this target with
    /// `Network` enabled; the engine records them regardless
    /// (for `Network.getResponseBody`).
    NetworkEvents {
        target_id: u64,
        events: Vec<NetworkEvent>,
        browser_context_id: String,
    },
    /// A request paused for interception (M50): the engine
    /// thread is BLOCKED inside the hook until the server
    /// resolves it. `interception_id` is the Fetch requestId
    /// (the client answers with it); `network_request_id` is
    /// the Network requestId already carried by the
    /// `requestWillBeSent` that preceded this pause (the
    /// loader id for a document, `req-N` for a subresource).
    /// `decision_tx` is the hook's answer channel — the server
    /// stores a clone in the session's pending table when it
    /// forwards the pause, and the first decision sent wins
    /// (a second send on the same channel is ignored by the
    /// hook, which already returned). The server forwards this
    /// only to sessions on the target with Fetch enabled; when
    /// none is left (detach / disconnect / disable) it resolves
    /// every pending pause to Continue — fail-open, never hang
    /// the navigation.
    FetchPaused {
        target_id: u64,
        interception_id: String,
        url: String,
        method: String,
        headers: Vec<(String, String)>,
        resource_type: String,
        network_request_id: String,
        decision_tx: PauseDecision,
        browser_context_id: String,
    },
    /// A response paused for interception (M61): the engine
    /// thread is BLOCKED inside the hook until the server
    /// resolves it — same shape as `FetchPaused`, but the
    /// pause carries the RESPONSE (the fetch already ran).
    /// `status` / `headers` are the received response's;
    /// `redirect_count` is the final hop count;
    /// `from_cache` / `version` / `body_len` are the
    /// response's (the version is the negotiated one, or the
    /// conventional `"http/1.1"` for a fulfilled synthetic).
    /// The server builds the blocked `network.responseStarted`
    /// event from these fields — no hold-and-replace: the pause
    /// IS the blocked event, because the engine has not emitted
    /// `ResponseReceived` yet. The CDP server auto-continues
    /// this pause immediately (no response-stage support in
    /// CDP); the BiDi server converts it when a response-phase
    /// intercept matches, else auto-continues. Same fail-open
    /// rule as `FetchPaused`: a closed channel is Continue.
    ResponsePaused {
        target_id: u64,
        interception_id: String,
        url: String,
        method: String,
        resource_type: String,
        network_request_id: String,
        status: u16,
        headers: Vec<(String, String)>,
        from_cache: bool,
        version: String,
        redirect_count: u32,
        body_len: usize,
        decision_tx: PauseDecision,
        browser_context_id: String,
    },
    /// An auth challenge paused for interception (M64): the
    /// engine thread is BLOCKED inside the hook until the
    /// server resolves it — same shape as `ResponsePaused`
    /// (the 401 already arrived), but the pause carries the
    /// parsed `WWW-Authenticate` challenges instead of a
    /// body. `status` is always 401; `challenges` are the
    /// `(scheme, realm)` pairs the engine parsed, in the
    /// order the server sent them. The BiDi server builds the
    /// blocked `network.authRequired` event from these fields
    /// (no hold-and-replace for the response — the blocked
    /// event is `authRequired`, not `responseStarted`, and
    /// the engine has not emitted `ResponseReceived` yet, so
    /// exactly one `responseStarted` follows the decision
    /// with NO suppression marker). The CDP server
    /// auto-continues this pause immediately (no auth-stage
    /// support in CDP). Same fail-open rule as the other
    /// pauses: a closed channel is Continue.
    AuthPaused {
        target_id: u64,
        interception_id: String,
        url: String,
        method: String,
        resource_type: String,
        network_request_id: String,
        status: u16,
        headers: Vec<(String, String)>,
        challenges: Vec<(String, String)>,
        from_cache: bool,
        version: String,
        redirect_count: u32,
        body_len: usize,
        decision_tx: PauseDecision,
        browser_context_id: String,
    },
    /// M245: a user prompt opened (BiDi userPromptOpened).
    UserPromptOpened {
        target_id: u64,
        browser_context_id: String,
        kind: String,
        message: String,
        default_value: Option<String>,
    },
    /// M245: a user prompt closed (BiDi userPromptClosed).
    UserPromptClosed {
        target_id: u64,
        browser_context_id: String,
        accepted: bool,
        user_text: Option<String>,
    },
    /// M245: BiDi script.message channel data.
    ScriptMessage {
        target_id: u64,
        browser_context_id: String,
        channel: String,
        data: serde_json::Value,
    },
    /// M245: download events (BiDi downloadWillBegin/End).
    DownloadWillBegin {
        target_id: u64,
        browser_context_id: String,
        url: String,
        filename: String,
    },
    DownloadEnd {
        target_id: u64,
        browser_context_id: String,
        url: String,
        filename: String,
        filepath: Option<String>,
        complete: bool,
    },
    /// M245: a navigation aborted as a document load
    /// (download diversion; BiDi navigationAborted).
    NavigationAborted {
        target_id: u64,
        browser_context_id: String,
        url: String,
    },
    /// M245: a navigation failed (BiDi navigationFailed).
    NavigationFailed {
        target_id: u64,
        browser_context_id: String,
        url: String,
    },
    /// A dedicated worker was created (M120): its realm now
    /// exists and can be evaluated. `target_id` is the CDP
    /// worker target id; `worker_id` is the engine worker id
    /// (the BiDi server registers it in the `WorkerRegistry`
    /// from this event — the handler is sync, so the id must
    /// travel in the event); `owner_realm` is the owning
    /// window realm id (`realm-<tab>`) — the BiDi `owners`
    /// value; `browser_context_id` is the owning tab's
    /// context (the CDP server needs it for the worker
    /// `TargetInfo`). The BiDi server maps this to
    /// `script.realmCreated` (type `dedicated-worker`,
    /// `owners: [owner_realm]`); the CDP server maps it to
    /// `Target.targetCreated` (type `worker`) + auto-attach.
    WorkerCreated {
        target_id: u64,
        tab_id: u64,
        worker_id: u64,
        url: String,
        owner_realm: String,
        browser_context_id: String,
    },
    /// A dedicated worker was destroyed (M120): `terminate()`
    /// / `close()` / navigation / tab close. The BiDi server
    /// maps this to `script.realmDestroyed`; the CDP server
    /// to `Target.targetDestroyed` + session detach.
    WorkerDestroyed { target_id: u64 },
    /// A worker realm produced NEW script errors (M120):
    /// the per-worker M96 diff, drained after every command
    /// and every idle tick (a worker's load throw happens
    /// inside a drain, not inside an evaluate the actor
    /// diffs). `errors` are the full `JsError`s (message
    /// + stack); `url` is the worker script URL (the CDP
    /// `exceptionDetails` fallback when the error carries no
    /// filename); `tab_id` / `worker_id` let the BiDi server
    /// register the realm on demand (the owner is always
    /// `realm-<tab>`, so the registration needs no actor
    /// round trip). The BiDi server maps them to
    /// `log.entryAdded` (type `javascript`, `source.realm`
    /// = the worker realm — Puppeteer surfaces them as the
    /// page's `pageerror`); the CDP server to
    /// `Runtime.exceptionThrown` on the worker session.
    WorkerScriptErrors {
        target_id: u64,
        tab_id: u64,
        worker_id: u64,
        errors: Vec<JsError>,
        url: String,
    },
    /// A worker realm produced NEW console entries (M120):
    /// the per-worker console diff, same drain points as
    /// `WorkerScriptErrors`. Mapped to `log.entryAdded`
    /// (BiDi) / `Runtime.consoleAPICalled` (CDP) on the
    /// worker session.
    WorkerConsole {
        target_id: u64,
        tab_id: u64,
        worker_id: u64,
        entries: Vec<ConsoleEntry>,
    },
    /// A child frame was created and loaded (M179). CDP:
    /// `Page.frameAttached` + `Runtime.executionContextCreated`
    /// (the server mints the context id); BiDi:
    /// `browsingContext.contextCreated` + `script.realmCreated`.
    FrameCreated {
        info: FrameInfo,
        browser_context_id: String,
    },
    /// A child frame navigated (initial load included, right
    /// after `FrameCreated`). CDP: `Page.frameNavigated` +
    /// fresh `executionContextCreated`; BiDi: no event (the
    /// contextCreated carried the final URL; a later navigate
    /// surfaces via the command reply / getTree).
    FrameNavigated { info: FrameInfo, initial: bool },
    /// A child frame was discarded (element removed, parent
    /// navigation, tab close). CDP: `Page.frameDetached` +
    /// `executionContextDestroyed`; BiDi:
    /// `browsingContext.contextDestroyed` +
    /// `script.realmDestroyed`.
    FrameDestroyed { frame_id: u64, tab_id: u64 },
    /// New script errors from a frame realm (M179), the
    /// per-frame M96 diff — same drain points as the worker
    /// diff. CDP: `Runtime.exceptionThrown` on the page
    /// session; BiDi: `log.entryAdded` with the frame realm.
    FrameScriptErrors {
        frame_id: u64,
        tab_id: u64,
        errors: Vec<JsError>,
        url: String,
    },
    /// New console entries from a frame realm (M179).
    FrameConsole {
        frame_id: u64,
        tab_id: u64,
        entries: Vec<ConsoleEntry>,
    },
    /// M214: a file input was clicked (CDP
    /// `Page.fileChooserOpened`, BiDi
    /// `input.fileDialogOpened`). `object_id` is minted in
    /// the owner realm (frame realm when `frame_id` is set);
    /// `element` is the BiDi node RemoteValue.
    FileChooserOpened {
        target_id: u64,
        frame_id: Option<u64>,
        object_id: u64,
        backend_node_id: u64,
        element: serde_json::Value,
        multiple: bool,
        browser_context_id: String,
    },
}

/// The reply to a successful `Page.navigate` / `Page.reload`.
#[derive(Debug)]
pub struct NavigateReply {
    /// Page title after the load.
    pub title: String,
    /// Final URL after the load (after redirects).
    pub url: String,
    /// The loader id for this navigation (for `Page.getFrameTree`
    /// and the `Page.lifecycleEvent` sequence).
    pub loader_id: String,
    /// Console entries the page produced during the load, not
    /// previously reported (see `console_new`).
    pub console_new: Vec<ConsoleEntry>,
    /// M96: script errors the page produced during the load,
    /// not previously reported (see `script_errors_new`) —
    /// the errors `console_new`'s sibling diff surfaces as
    /// `Runtime.exceptionThrown` / `log.entryAdded` events.
    pub script_errors_new: Vec<JsError>,
}

/// The outcome of a `Runtime.evaluate` — always returned, even
/// when the expression throws, so console entries produced before
/// the throw are not lost (the server emits `consoleAPICalled`
/// for them, then reports the throw as `exceptionDetails`).
#[derive(Debug)]
pub struct EvaluateOutcome {
    /// The completion value (or the settled promise value), or
    /// the `JsError` when the expression threw.
    pub result: Result<JsValue, JsError>,
    /// The document URL the expression ran against (for
    /// `exceptionDetails.url`).
    pub url: String,
    /// Console entries the evaluation produced, not previously
    /// reported (see `console_new`).
    pub console_new: Vec<ConsoleEntry>,
    /// M96: script errors the evaluation produced, not
    /// previously reported (see `script_errors_new`). A
    /// throwing expression appears here AND as the outcome's
    /// `Err` — the server reports the throw once as
    /// `exceptionDetails` and emits it once as an event.
    pub script_errors_new: Vec<JsError>,
    /// M57: the navigation the call itself caused, if any —
    /// `(final url, loader id)`. A JS `history.back()` /
    /// `forward()` / `go()` traverses inside the evaluate (the
    /// deferred drain), so the driver needs the same lifecycle
    /// burst a `Page.navigate` gets, or Playwright keeps a
    /// pending document and reads the title as `Loading <url>`
    /// forever. Detected by the loader id: every navigation
    /// mints a new one in `begin_navigation`. `None` when the
    /// call navigated nowhere (the common case).
    pub navigated: Option<(String, String)>,
    /// M57: a same-document URL change during the call, if any
    /// — the final URL after a `pushState` / `replaceState`
    /// that ran inside the evaluate. No new loader id is
    /// minted, so `navigation_during_call` does not see it;
    /// the driver still needs `Page.navigatedWithinDocument`
    /// / `browsingContext.historyUpdated`, or `page.url()`
    /// goes stale. `None` when the URL is unchanged, or when
    /// a full navigation happened (the burst's
    /// `frameNavigated` then carries the final URL).
    pub same_document_url: Option<String>,
}

/// Which protocol server issued a command (M204 H15). The
/// console / script-error delivered watermarks are keyed by
/// consumer: CDP and BiDi share one actor in the combined
/// server, and a single shared watermark meant whichever
/// protocol ran the next command consumed the exception —
/// the other protocol never saw it. Each consumer now has
/// its own watermark, so both observe every entry exactly
/// once. The pre-existing actor methods default to `Bidi`
/// (their historical caller set); the CDP server uses the
/// `*_for` variants with `Cdp`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Consumer {
    Cdp,
    Bidi,
}

/// One command for the engine thread. Each variant carries its
/// reply channel; the engine thread always answers (a dropped
/// reply only means the caller went away).
pub enum EngineCommand {
    GetVersion {
        reply: oneshot::Sender<VersionInfo>,
    },
    ListTargets {
        reply: oneshot::Sender<Vec<TargetInfo>>,
    },
    GetTarget {
        target_id: u64,
        reply: oneshot::Sender<Option<TargetInfo>>,
    },
    /// Route a CDP worker target id to its (owning tab,
    /// worker) (M120): `None` = not a worker target. The CDP
    /// server resolves worker sessions through this instead
    /// of keeping its own map (a worker created before the
    /// client connected never broadcasts to it).
    ResolveWorkerTarget {
        target_id: u64,
        reply: oneshot::Sender<Option<(u64, u64)>>,
    },
    CreateTarget {
        url: Option<String>,
        /// M192: Playwright 1.66 `newPage({background:true})`
        /// — do not steal the foreground tab.
        background: bool,
        /// The CDP browser context the new tab belongs to
        /// (M40). `None` = the default context.
        browser_context_id: Option<String>,
        /// `Err` when the context id is unknown (M42): the
        /// engine is the single choke point for the check, so
        /// the CDP server and the BiDi dispatcher both get the
        /// same error instead of each keeping a second list.
        reply: oneshot::Sender<Result<TargetInfo, String>>,
    },
    /// CDP `Target.createBrowserContext` (M42): mint a context
    /// id (`ctx-N`) in the engine. `None` when the engine
    /// thread is gone.
    CreateBrowserContext {
        mode: RenderingMode,
        reply: oneshot::Sender<String>,
    },
    /// CDP `Target.disposeBrowserContext` (M42): close the
    /// context's tabs, forget the id, drop its jar + cache.
    /// The reply is the ids of the tabs that actually closed,
    /// so the arm can broadcast `TargetEvent::Destroyed` for
    /// exactly those. `Err` for the default context, an unknown
    /// id, or a tab that could not close. `None` when the engine
    /// thread is gone.
    SetRenderingMode {
        browser_context_id: String,
        mode: RenderingMode,
        reply: oneshot::Sender<Result<(), String>>,
    },
    DisposeBrowserContext {
        browser_context_id: String,
        reply: oneshot::Sender<Result<Vec<u64>, String>>,
    },
    /// CDP `Target.getBrowserContexts` (M42): `"default"`
    /// first, then in creation order. `None` when the engine
    /// thread is gone.
    ListBrowserContexts {
        reply: oneshot::Sender<Vec<String>>,
    },
    /// CDP `Storage.getCookies` (M42): the context's cookies.
    /// `Err` for an unknown context. `None` when the engine
    /// thread is gone.
    GetCookies {
        browser_context_id: String,
        reply: oneshot::Sender<Result<Vec<CookieView>, String>>,
    },
    /// CDP `Storage.setCookies` (M42): insert cookies into the
    /// context's jar. The caller validates the fields first.
    /// `Err` for an unknown context. `None` when the engine
    /// thread is gone.
    SetCookies {
        browser_context_id: String,
        cookies: Vec<CookieInput>,
        reply: oneshot::Sender<Result<(), String>>,
    },
    /// CDP `Storage.clearCookies` (M42): empty the context's
    /// jar. `Err` for an unknown context. `None` when the
    /// engine thread is gone.
    ClearCookies {
        browser_context_id: String,
        reply: oneshot::Sender<Result<(), String>>,
    },
    /// CDP `Browser.grantPermissions` (M203 A200-H6):
    /// automation permission grants for one context.
    GrantPermissions {
        browser_context_id: String,
        origin: Option<String>,
        permissions: Vec<String>,
        reply: oneshot::Sender<Result<(), String>>,
    },
    /// CDP `Browser.resetPermissions` (M203).
    ResetPermissions {
        browser_context_id: String,
        reply: oneshot::Sender<Result<(), String>>,
    },
    /// M245: BiDi `permissions.setPermission`.
    SetPermission {
        browser_context_id: String,
        origin: String,
        name: String,
        state: String,
        reply: oneshot::Sender<Result<(), String>>,
    },
    /// M245: BiDi `network.setExtraHeaders`.
    SetExtraHeaders {
        headers: Vec<(String, String)>,
        browser_context_id: Option<String>,
        target_id: Option<u64>,
        reply: oneshot::Sender<()>,
    },
    /// M249: BiDi emulation set (1a).
    SetEmulation {
        feature: EmulationFeature,
        value: Option<EmulationValue>,
        contexts: Option<Vec<u64>>,
        user_contexts: Option<Vec<String>>,
        owner: Option<String>,
        reply: oneshot::Sender<Result<(), String>>,
    },
    /// M249: BiDi session end emulation cleanup.
    ClearEmulationSession {
        session: String,
        reply: oneshot::Sender<()>,
    },
    /// M245: BiDi `browser.setDownloadBehavior`.
    SetDownloadBehavior {
        behavior: String,
        destination_folder: Option<String>,
        user_contexts: Option<Vec<String>>,
        reply: oneshot::Sender<()>,
    },
    /// BiDi `storage.deleteCookies` (M42): delete the
    /// context's cookies matching ALL given filters (`None` =
    /// wildcard). `Err` for an unknown context. `None` when
    /// the engine thread is gone.
    DeleteCookies {
        browser_context_id: String,
        name: Option<String>,
        domain: Option<String>,
        path: Option<String>,
        reply: oneshot::Sender<Result<(), String>>,
    },
    CloseTarget {
        target_id: u64,
        reply: oneshot::Sender<bool>,
    },
    Navigate {
        target_id: u64,
        url: String,
        consumer: Consumer,
        reply: oneshot::Sender<Result<NavigateReply, String>>,
    },
    Reload {
        target_id: u64,
        consumer: Consumer,
        reply: oneshot::Sender<Result<NavigateReply, String>>,
    },
    /// CDP `Page.setDocumentContent` (M161): replace the
    /// target's document with `html` (same URL, no history
    /// push — the engine `document.write` rewrite through a
    /// CDP entry point). Same reply shape as `Reload`
    /// (`NavigateReply` carries the new loader id + the
    /// console/script-error delta for the `await_with_live_`
    /// extras).
    SetDocumentContent {
        target_id: u64,
        html: String,
        consumer: Consumer,
        reply: oneshot::Sender<Result<NavigateReply, String>>,
    },
    /// CDP `Page.navigateToHistoryEntry` (M52): traverse to
    /// one history entry (`entry_id` = the history index, see
    /// `HistoryEntryView`) through the same hook + lifecycle
    /// shape as `Reload` — the Playwright `page.goBack()` /
    /// `page.goForward()` path. `Err` = unknown target /
    /// unknown entry id / failed refetch.
    NavigateToHistoryEntry {
        target_id: u64,
        entry_id: u64,
        consumer: Consumer,
        reply: oneshot::Sender<Result<NavigateReply, String>>,
    },
    /// CDP `Page.getNavigationHistory` (M52): read-only.
    /// `None` = no such target.
    GetNavigationHistory {
        target_id: u64,
        reply: oneshot::Sender<Option<(usize, Vec<HistoryEntryView>)>>,
    },
    Evaluate {
        target_id: u64,
        expression: String,
        /// M111: `Some(name)` evaluates in that sandbox realm
        /// (created lazily on first use); `None` is the main
        /// realm. CDP passes `None`.
        sandbox: Option<String>,
        await_promise: bool,
        /// M105: real-time bound for the await path (`Some` =
        /// the wait the driver passes — BiDi `BIDI_AWAIT_WAIT`
        /// 30 s since M105, CDP `CDP_AWAIT_WAIT` 30 s since
        /// M127; `None` = the fast-error contract, no real-time
        /// waiting — kept for callers that pass `None`
        /// deliberately; no production awaited caller does
        /// anymore). Threaded to
        /// `Engine::evaluate_js_awaited`.
        await_wait: Option<Duration>,
        consumer: Consumer,
        reply: oneshot::Sender<EvaluateOutcome>,
    },
    /// CDP `Runtime.callFunctionOn`: call a function (source)
    /// with a `this` object and arguments on `target_id`. The
    /// reply is an `EvaluateOutcome` like `Evaluate` — a throw
    /// inside the called function is `Err` inside the outcome
    /// (the server maps it to `exceptionDetails`). `this` is a
    /// `CallArgument` (M53): CDP passes `ObjectId`, BiDi may
    /// pass `NodeSharedId` (resolved engine-side).
    CallFunctionOn {
        target_id: u64,
        function_declaration: String,
        this: Option<CallArgument>,
        args: Vec<CallArgument>,
        /// M111: the realm to call in (see `Evaluate`).
        sandbox: Option<String>,
        await_promise: bool,
        /// M105: real-time bound for the await path, as in
        /// `Evaluate` above. Threaded to
        /// `Engine::call_function_on`.
        await_wait: Option<Duration>,
        consumer: Consumer,
        reply: oneshot::Sender<EvaluateOutcome>,
    },
    /// BiDi / CDP evaluate in a worker realm (M120): the worker
    /// analogue of `Evaluate` — `target_id` is the OWNING TAB
    /// (the engine switches to it), `worker_id` selects the
    /// worker runtime. No sandbox (a worker has no sub-realms);
    /// no navigation hooks (a worker cannot navigate).
    EvaluateWorker {
        target_id: u64,
        worker_id: u64,
        expression: String,
        await_promise: bool,
        await_wait: Option<Duration>,
        reply: oneshot::Sender<EvaluateOutcome>,
    },
    /// BiDi / CDP `callFunctionOn` in a worker realm (M120):
    /// the worker analogue of `CallFunctionOn`.
    CallFunctionOnWorker {
        target_id: u64,
        worker_id: u64,
        function_declaration: String,
        this: Option<CallArgument>,
        args: Vec<CallArgument>,
        await_promise: bool,
        await_wait: Option<Duration>,
        reply: oneshot::Sender<EvaluateOutcome>,
    },
    /// BiDi `script.disown` in a worker realm (M120): the
    /// worker analogue of `BidiDisown` — the dispatch resolves
    /// the realm to (tab, worker) first.
    BidiDisownWorker {
        target_id: u64,
        worker_id: u64,
        handles: Vec<BidiDisownHandle>,
        reply: oneshot::Sender<Result<(), BidiNodeError>>,
    },
    /// BiDi `browsingContext.locateNodes` (M53): run `locator`
    /// against the live DOM of `target_id`. The inner `Result`
    /// is the engine's locate error (`BidiNodeError` — the
    /// dispatcher maps each variant to its wire code); the
    /// outer `None` (from the handler) is "no such target"
    /// (the engine thread is gone — the engine itself reports
    /// an unknown tab as `BidiNodeError::NoSuchBrowsingContext`).
    BidiLocateNodes {
        target_id: u64,
        locator: BidiLocator,
        max_node_count: Option<usize>,
        max_dom_depth: u32,
        start_nodes: Vec<BidiStartNode>,
        reply: oneshot::Sender<Result<Vec<serde_json::Value>, BidiNodeError>>,
    },
    /// BiDi `script.disown` (M53): drop the named node
    /// mappings on `target_id`. Same reply shape as
    /// `BidiLocateNodes`.
    BidiDisown {
        target_id: u64,
        handles: Vec<BidiDisownHandle>,
        /// M111: the realm the handles are checked against
        /// (a handle disowned in the wrong realm is
        /// `no such handle`); `None` is the main realm.
        sandbox: Option<String>,
        reply: oneshot::Sender<Result<(), BidiNodeError>>,
    },
    /// BiDi Tier 2 (M53): the node shape for a
    /// `script.evaluate` / `script.callFunction` result object.
    /// `None` = no such target / no runtime / the object is
    /// not a DOM node — the caller keeps the existing
    /// `{type: 'object', handle}` behaviour.
    BidiNodeForObject {
        target_id: u64,
        object_id: JsObjectId,
        /// M111: the realm the object id is resolved in;
        /// `None` is the main realm.
        sandbox: Option<String>,
        reply: oneshot::Sender<Option<serde_json::Value>>,
    },
    /// Serialize a JS object (by its `__veyra_refs` id) to a JSON
    /// value — BiDi `script.evaluate` / `script.callFunction`
    /// results with `resultOwnership: "none"` (M23). The reply is
    /// `None` when the target does not exist, there is no runtime,
    /// or the value is not JSON-shaped; the BiDi layer then falls
    /// back to the handle-only RemoteValue (the M22 behaviour).
    /// Additive only: CDP never sends this command.
    SerializeObject {
        target_id: u64,
        id: JsObjectId,
        max_depth: u32,
        /// M111: the realm the handle is looked up in;
        /// `None` is the main realm.
        sandbox: Option<String>,
        reply: oneshot::Sender<Option<veyra_engine_api::SerializedValue>>,
    },
    /// Serialize a JS object in a worker realm (M120): the
    /// worker analogue of `SerializeObject` — `target_id` is
    /// the owning tab, `worker_id` selects the worker runtime.
    SerializeObjectWorker {
        target_id: u64,
        worker_id: u64,
        id: JsObjectId,
        max_depth: u32,
        reply: oneshot::Sender<Option<veyra_engine_api::SerializedValue>>,
    },
    /// Evaluate in a child frame realm (M179): `frame_id`
    /// selects the frame (the engine resolves its tab).
    EvaluateFrame {
        frame_id: u64,
        /// M204 H13: isolated-world key (`ensure_frame_world`)
        /// or `None` for the frame realm itself.
        world: Option<String>,
        expression: String,
        await_promise: bool,
        await_wait: Option<Duration>,
        reply: oneshot::Sender<EvaluateOutcome>,
    },
    /// `callFunctionOn` in a child frame realm (M179).
    CallFunctionOnFrame {
        frame_id: u64,
        world: Option<String>,
        function_declaration: String,
        this: Option<CallArgument>,
        args: Vec<CallArgument>,
        await_promise: bool,
        await_wait: Option<Duration>,
        reply: oneshot::Sender<EvaluateOutcome>,
    },
    /// BiDi `browsingContext.locateNodes` in a child frame
    /// (M179).
    BidiLocateNodesFrame {
        frame_id: u64,
        locator: BidiLocator,
        max_node_count: Option<usize>,
        max_dom_depth: u32,
        start_nodes: Vec<BidiStartNode>,
        reply: oneshot::Sender<Result<Vec<serde_json::Value>, BidiNodeError>>,
    },
    /// BiDi `script.disown` in a child frame realm (M179).
    BidiDisownFrame {
        frame_id: u64,
        handles: Vec<BidiDisownHandle>,
        reply: oneshot::Sender<Result<(), BidiNodeError>>,
    },
    /// BiDi Tier 2 node shape for a frame-realm result (M179).
    BidiNodeForObjectFrame {
        frame_id: u64,
        object_id: JsObjectId,
        reply: oneshot::Sender<Option<serde_json::Value>>,
    },
    /// Serialize a JS object in a child frame realm (M179).
    SerializeObjectFrame {
        frame_id: u64,
        world: Option<String>,
        id: JsObjectId,
        max_depth: u32,
        reply: oneshot::Sender<Option<veyra_engine_api::SerializedValue>>,
    },
    /// All live child frames of a tab (M179) — getTree /
    /// getFrameTree / attach replay.
    GetFrames {
        target_id: u64,
        reply: oneshot::Sender<Vec<FrameInfo>>,
    },
    /// M204 H13: get-or-create an isolated world on the top
    /// document (`Page.createIsolatedWorld`): the sandbox
    /// realm `name` over the tab's shared document. `Err` =
    /// no document/runtime.
    EnsureWorld {
        target_id: u64,
        name: String,
        reply: oneshot::Sender<Result<(), String>>,
    },
    /// M204 H13: get-or-create an isolated world of a child
    /// frame; the reply is the world key to pass back as
    /// `world` on frame commands.
    EnsureFrameWorld {
        frame_id: u64,
        name: String,
        reply: oneshot::Sender<Result<String, String>>,
    },
    /// M204 M13: CDP `Performance.getMetrics` real subset.
    PerformanceMetrics {
        target_id: u64,
        reply: oneshot::Sender<Vec<(String, f64)>>,
    },
    /// M275: performance metrics for the active tab (BiDi).
    PerformanceMetricsActive {
        reply: oneshot::Sender<Vec<(String, f64)>>,
    },
    /// Route a frame id to its owning tab (M179): `None` =
    /// not a live frame.
    ResolveFrame {
        frame_id: u64,
        reply: oneshot::Sender<Option<u64>>,
    },
    /// Navigate a child frame (M179, BiDi
    /// `browsingContext.navigate` on the frame context).
    NavigateFrame {
        frame_id: u64,
        url: String,
        reply: oneshot::Sender<Result<FrameInfo, String>>,
    },
    /// `subtype: "node"` check in a frame realm (M179).
    ObjectSubtypeFrame {
        frame_id: u64,
        world: Option<String>,
        id: JsObjectId,
        reply: oneshot::Sender<bool>,
    },
    /// CDP `Runtime.getProperties` in a frame realm (M179).
    GetPropertiesFrame {
        frame_id: u64,
        world: Option<String>,
        id: JsObjectId,
        own_only: bool,
        reply: oneshot::Sender<Result<Vec<ObjectProperty>, String>>,
    },
    /// CDP `Runtime.releaseObject` in a frame realm (M179).
    ReleaseObjectFrame {
        frame_id: u64,
        world: Option<String>,
        id: JsObjectId,
        reply: oneshot::Sender<()>,
    },
    Screenshot {
        target_id: u64,
        /// Optional clip region (M26): `None` = whole viewport
        /// (the M21 behaviour). `Some` = real pixmap crop via
        /// `composite_png_clipped`.
        clip: Option<ClipRect>,
        /// `Err` = no such target. `Ok(None)` = rasterization
        /// unavailable in this build (`skia` off) — an honest
        /// `None` from `composite_png`, not a missing target.
        reply: oneshot::Sender<Result<Option<Vec<u8>>, String>>,
    },
    /// M224 CDP screencast frame for `target_id`, downscaled to
    /// fit max bounds. Reply: (png, frame_w, frame_h, scroll_x,
    /// scroll_y, viewport_w, viewport_h); Ok(None) = no rasterizer.
    ScreencastFrame {
        target_id: u64,
        max_width: Option<u32>,
        max_height: Option<u32>,
        reply: oneshot::Sender<Result<Option<(Vec<u8>, u32, u32, f32, f32, f32, f32)>, String>>,
    },
    /// CDP `Page.getLayoutMetrics` (M25): viewport + scrollable
    /// content size of `target_id`. Read-only. `Err` = no such
    /// target.
    LayoutMetrics {
        target_id: u64,
        reply: oneshot::Sender<Result<LayoutMetrics, String>>,
    },
    /// CDP `Network.getResponseBody` (M39): the retained body of
    /// `request_id` on `target_id`, as `(body, base64Encoded)`.
    /// `None` = no such target; `Err` = unknown request id /
    /// body not retained (the engine's honest errors).
    GetResponseBody {
        target_id: u64,
        request_id: String,
        reply: oneshot::Sender<Option<Result<(String, bool), String>>>,
    },
    /// BiDi `network.getData` with `dataType: "request"` (M65):
    /// the request body of `request_id` on `target_id`, as
    /// `(body, base64Encoded)` — a GET's body is empty, never an
    /// error. `None` = no such target; `Err` = unknown request
    /// id (the engine's honest error).
    GetRequestBody {
        target_id: u64,
        request_id: String,
        reply: oneshot::Sender<Option<Result<(String, bool), String>>>,
    },
    /// CDP `Network.setCacheDisabled` (M50): the engine records
    /// the tab in its per-tab disabled set (the flag is read on
    /// the next fetch).
    SetCacheDisabled {
        target_id: u64,
        disabled: bool,
        reply: oneshot::Sender<()>,
    },
    /// Read-only view of one tab's cache flag (M62: BiDi
    /// `network.setCacheBehavior` Gate 0 asserts the flag
    /// flips; no behaviour change — the engine method only
    /// reads the set).
    IsCacheDisabled {
        target_id: u64,
        reply: oneshot::Sender<bool>,
    },
    /// M271: BiDi browsingContext.setBypassCSP.
    SetBypassCsp {
        target_id: u64,
        bypass: bool,
        reply: oneshot::Sender<()>,
    },
    /// M271: BiDi browsingContext.print (one-page PDF).
    PrintPdf {
        target_id: u64,
        page_w_cm: f64,
        page_h_cm: f64,
        margin_cm: f64,
        scale: f64,
        reply: oneshot::Sender<Result<Option<Vec<u8>>, String>>,
    },
    /// M218: CDP Network.emulateNetworkConditions offline.
    SetOffline {
        target_id: u64,
        offline: bool,
        reply: oneshot::Sender<()>,
    },
    /// CDP `Network.clearBrowserCache` (M50): the engine clears
    /// the tab's browser-context HTTP cache (cookies untouched).
    ClearBrowserCache {
        target_id: u64,
        reply: oneshot::Sender<()>,
    },
    /// CDP DOM domain (M27): one command per method. The inner
    /// `Result` is the engine's DOM error (unknown id, no layout
    /// object, detached node, …); the outer `Err` (from the
    /// handler) is "no such target". `dom_get_document` /
    /// `dom_describe_node` / `dom_get_box_model` replies are
    /// `serde_json::Value` — the engine serializes `DOM.Node` /
    /// the box model in one place.
    DomGetDocument {
        target_id: u64,
        depth: i32,
        reply: oneshot::Sender<Result<serde_json::Value, String>>,
    },
    DomRequestNode {
        target_id: u64,
        frame_id: Option<u64>,
        /// M204 H13: isolated-world key the objectId resolves
        /// in (`None` = frame/main realm).
        world: Option<String>,
        object_id: JsObjectId,
        reply: oneshot::Sender<Result<(u64, Vec<(u64, serde_json::Value)>), String>>,
    },
    DomGetFrameOwner {
        target_id: u64,
        frame_id: u64,
        reply: oneshot::Sender<Result<(u64, u64), String>>,
    },
    DomDescribeNode {
        target_id: u64,
        frame_id: Option<u64>,
        /// M204 H13: isolated-world key the objectId resolves
        /// in (`None` = frame/main realm).
        world: Option<String>,
        node_id: Option<u64>,
        backend_node_id: Option<u64>,
        object_id: Option<JsObjectId>,
        depth: Option<i32>,
        reply: oneshot::Sender<Result<serde_json::Value, String>>,
    },
    DomResolveNode {
        target_id: u64,
        frame_id: Option<u64>,
        /// M204 H13: isolated-world key the objectId resolves
        /// in (`None` = frame/main realm).
        world: Option<String>,
        node_id: Option<u64>,
        backend_node_id: Option<u64>,
        // (M38: the objectId the M37 server arm discarded —
        // resolving by objectId alone used to error with "no
        // nodeId, backendNodeId or objectId given".)
        object_id: Option<JsObjectId>,
        reply: oneshot::Sender<Result<(JsObjectId, Option<u64>), String>>,
    },
    DomGetContentQuads {
        target_id: u64,
        frame_id: Option<u64>,
        /// M204 H13: isolated-world key the objectId resolves
        /// in (`None` = frame/main realm).
        world: Option<String>,
        node_id: Option<u64>,
        backend_node_id: Option<u64>,
        object_id: Option<JsObjectId>,
        reply: oneshot::Sender<Result<Vec<[f64; 8]>, String>>,
    },
    DomGetBoxModel {
        target_id: u64,
        frame_id: Option<u64>,
        /// M204 H13: isolated-world key the objectId resolves
        /// in (`None` = frame/main realm).
        world: Option<String>,
        node_id: Option<u64>,
        backend_node_id: Option<u64>,
        object_id: Option<JsObjectId>,
        reply: oneshot::Sender<Result<serde_json::Value, String>>,
    },
    DomScrollIntoView {
        target_id: u64,
        frame_id: Option<u64>,
        /// M204 H13: isolated-world key the objectId resolves
        /// in (`None` = frame/main realm).
        world: Option<String>,
        node_id: Option<u64>,
        backend_node_id: Option<u64>,
        object_id: Option<JsObjectId>,
        reply: oneshot::Sender<Result<(), String>>,
    },
    /// CDP `DOM.setFileInputFiles` (M195): the server read
    /// the paths from disk; the engine sets the selection in
    /// the node's owner realm and fires input+change.
    DomSetFileInputFiles {
        target_id: u64,
        frame_id: Option<u64>,
        /// M204 H13: isolated-world key the objectId resolves
        /// in (`None` = frame/main realm).
        world: Option<String>,
        node_id: Option<u64>,
        backend_node_id: Option<u64>,
        object_id: Option<JsObjectId>,
        files: Vec<SelectedFile>,
        reply: oneshot::Sender<Result<(), String>>,
    },
    /// BiDi `input.setFiles` (M195): element by sharedId;
    /// the error carries the BiDi code (`no such element` /
    /// `invalid argument`).
    BidiSetFiles {
        target_id: u64,
        shared_id: String,
        files: Vec<SelectedFile>,
        reply: oneshot::Sender<Result<(), (&'static str, String)>>,
    },
    /// CDP `Accessibility.getPartialAXTree` (M153): the AX
    /// subtree of one DOM node (`None` ids = the document
    /// root). `fetch_relatives` adds the ancestors and the
    /// siblings of the node and of each ancestor.
    AxGetPartialTree {
        target_id: u64,
        frame_id: Option<u64>,
        /// M204 H13: isolated-world key the objectId resolves
        /// in (`None` = frame/main realm).
        world: Option<String>,
        node_id: Option<u64>,
        backend_node_id: Option<u64>,
        object_id: Option<JsObjectId>,
        fetch_relatives: bool,
        reply: oneshot::Sender<Result<serde_json::Value, String>>,
    },
    /// CDP `Accessibility.getFullAXTree` (M153): the whole
    /// tree, or the root plus `depth` levels (`None` / -1 =
    /// unlimited).
    AxGetFullTree {
        target_id: u64,
        depth: Option<i32>,
        reply: oneshot::Sender<Result<serde_json::Value, String>>,
    },
    /// CDP `Accessibility.getRootAXNode` (M153): the single
    /// root node.
    AxGetRootNode {
        target_id: u64,
        reply: oneshot::Sender<Result<serde_json::Value, String>>,
    },
    /// CDP `Accessibility.getAXNodeAndAncestors` (M153): the
    /// node plus its ancestors, target first.
    AxGetNodeAndAncestors {
        target_id: u64,
        frame_id: Option<u64>,
        /// M204 H13: isolated-world key the objectId resolves
        /// in (`None` = frame/main realm).
        world: Option<String>,
        node_id: Option<u64>,
        backend_node_id: Option<u64>,
        object_id: Option<JsObjectId>,
        reply: oneshot::Sender<Result<serde_json::Value, String>>,
    },
    /// CDP `Accessibility.getChildAXNodes` (M153): the direct
    /// children of one AX node, by its `AXNodeId`.
    AxGetChildNodes {
        target_id: u64,
        ax_node_id: String,
        reply: oneshot::Sender<Result<serde_json::Value, String>>,
    },
    /// CDP `Accessibility.queryAXTree` (M153): every node in
    /// one DOM node's subtree (including ignored ones) whose
    /// role and/or computed name match exactly.
    AxQueryTree {
        target_id: u64,
        frame_id: Option<u64>,
        /// M204 H13: isolated-world key the objectId resolves
        /// in (`None` = frame/main realm).
        world: Option<String>,
        node_id: Option<u64>,
        backend_node_id: Option<u64>,
        object_id: Option<JsObjectId>,
        accessible_name: Option<String>,
        role: Option<String>,
        reply: oneshot::Sender<Result<serde_json::Value, String>>,
    },
    /// M163 D3: how many DOM mutations landed since the last
    /// AX drain for `target_id` — and advance the AX cursor
    /// past them. `None` when the tab has no JS runtime yet
    /// (or the `js` feature is off). The server's post-command
    /// `nodesUpdated` step calls this after every command from
    /// a session with AX state; a zero count short-circuits
    /// before any tree rebuild.
    AxMutationCount {
        target_id: u64,
        reply: oneshot::Sender<Option<usize>>,
    },
    /// CDP `Input.dispatchMouseEvent` (M37): dispatch a
    /// synthetic mouse event at a CSS point (hit-tested by the
    /// engine). `None` when the engine thread is gone (the
    /// caller maps it to a closed-session error); the `Ok` reply
    /// is `()` — a point with no hit target dispatches nothing
    /// and is still a success (Chrome dispatches no element
    /// event for an empty point either).
    DispatchMouseEvent {
        target_id: u64,
        kind: MouseEventKind,
        x: f64,
        y: f64,
        button: i32,
        buttons: i32,
        click_count: i32,
        modifiers: u32,
        reply: oneshot::Sender<()>,
    },
    /// CDP `Input.dispatchTouchEvent` (M40): dispatch a
    /// synthetic touch event (touchStart / touchMove / touchEnd /
    /// touchCancel) with the points the server parsed. `None`
    /// when the engine thread is gone; the `Ok` reply is `()` —
    /// a point with no hit target dispatches nothing and is still
    /// a success (same empty-point rule as the mouse arm).
    DispatchTouchEvent {
        target_id: u64,
        kind: TouchEventKind,
        points: Vec<TouchPointInput>,
        reply: oneshot::Sender<()>,
    },
    /// CDP `Input.dispatchMouseEvent` `mouseWheel` (M88):
    /// wheel-scroll the innermost scrollable ancestor under
    /// the point by `(delta_x, delta_y)`. `None` when the
    /// engine thread is gone; the `Ok` reply is `()` — a wheel
    /// over a point with nothing scrollable is still a success
    /// (Chrome does not error when nothing scrolls). No
    /// interception hooks: a wheel dispatches no JS event and
    /// cannot navigate.
    WheelScroll {
        target_id: u64,
        x: f32,
        y: f32,
        delta_x: f32,
        delta_y: f32,
        reply: oneshot::Sender<()>,
    },
    /// CDP `Emulation.setTouchEmulationEnabled` (M40): store the
    /// emulated touch state engine-side (the `SetColorScheme`
    /// pattern). M41: carries the target id — the emulation is
    /// per tab, so one page's toggle never leaks into another.
    /// `None` when the engine thread is gone.
    SetTouchEmulation {
        target_id: u64,
        enabled: bool,
        max_touch_points: Option<u32>,
        reply: oneshot::Sender<()>,
    },
    /// CDP `Emulation.setTimezoneOverride` (M147): store the
    /// timezone override engine-side (the `SetTouchEmulation`
    /// pattern — per tab, so one page's override never leaks
    /// into another). `None` clears the override. The zone was
    /// validated by the server arm before dispatch.
    SetTimezoneOverride {
        target_id: u64,
        timezone: Option<String>,
        reply: oneshot::Sender<()>,
    },
    /// CDP `Input.dispatchKeyEvent` (M38): dispatch a synthetic
    /// key event (keydown / keyup / char) with the editing
    /// consequences of `keyDown`. `None` when the engine thread
    /// is gone; the `Ok` reply is `()` — a key event with no
    /// target (no document) is still a success.
    DispatchKeyEvent {
        target_id: u64,
        kind: KeyEventKind,
        key: String,
        code: String,
        text: String,
        vk_code: i32,
        location: i32,
        modifiers: u32,
        reply: oneshot::Sender<()>,
    },
    /// CDP `Input.insertText` (M38): insert text at the caret of
    /// the focused editable element. The `Ok` reply is whether
    /// anything was inserted (false = no editable target, or
    /// `beforeinput` prevented).
    InsertText {
        target_id: u64,
        text: String,
        reply: oneshot::Sender<bool>,
    },
    /// Runtime prerequisite (M27 baseline): is the
    /// `__veyra_refs` object `id` a DOM node wrapper? Used by
    /// the server to add `subtype: "node"` to RemoteObjects so
    /// Playwright's `createHandle` builds an `ElementHandle`.
    /// `false` for stale ids and non-node objects.
    ObjectSubtype {
        target_id: u64,
        world: Option<String>,
        id: JsObjectId,
        reply: oneshot::Sender<bool>,
    },
    /// CDP `Runtime.getProperties` (M27 baseline): the object's
    /// own (or inherited, when `own_only` is false) properties.
    GetProperties {
        target_id: u64,
        world: Option<String>,
        id: JsObjectId,
        own_only: bool,
        reply: oneshot::Sender<Result<Vec<ObjectProperty>, String>>,
    },
    /// CDP `Runtime.releaseObject` (M27 baseline): drop the
    /// `__veyra_refs` entry. Unknown ids are a no-op.
    ReleaseObject {
        target_id: u64,
        world: Option<String>,
        id: JsObjectId,
        reply: oneshot::Sender<()>,
    },
    BringToFront {
        target_id: u64,
        reply: oneshot::Sender<bool>,
    },
    /// Register a script to run before the document's own
    /// scripts on every later load (CDP
    /// `Page.addScriptToEvaluateOnNewDocument`, BiDi
    /// `script.addPreloadScript`). `contexts: None` runs on
    /// every tab; `Some(ids)` scopes to those tabs (M108).
    /// `from_bidi` selects the evaluate-then-call contract
    /// (M108); CDP passes `false`. The reply is the script's
    /// identifier. `owner` (M117) records who the script
    /// belongs to: `Global` for CDP, `Session(id)` for BiDi.
    AddInitScript {
        source: String,
        contexts: Option<Vec<u64>>,
        /// M204 A200-M17: BiDi `userContexts` scope (`None` =
        /// not user-context-scoped; CDP passes `None`).
        user_contexts: Option<Vec<String>>,
        from_bidi: bool,
        /// M111 Tier 2: `Some(name)` runs the script in that
        /// sandbox realm on every matching load; `None` is the
        /// main realm. CDP passes `None`.
        sandbox: Option<String>,
        owner: InitScriptOwner,
        /// M245: BiDi channel argument name.
        channel: Option<String>,
        reply: oneshot::Sender<String>,
    },
    /// Remove a script registered by `AddInitScript` (CDP
    /// `Page.removeScriptToEvaluateOnNewDocument`). The reply
    /// is whether a script with that identifier existed.
    RemoveInitScript {
        identifier: String,
        reply: oneshot::Sender<bool>,
    },
    /// Remove a script registered by `AddInitScript`, but only
    /// when its owner matches (M117 — BiDi
    /// `script.removePreloadScript`). The reply is whether a
    /// script with that identifier AND that owner existed; a
    /// wrong owner answers exactly like an unknown id.
    RemoveInitScriptOwned {
        identifier: String,
        owner: InitScriptOwner,
        reply: oneshot::Sender<bool>,
    },
    /// Prune every script owned by one BiDi session (M117 —
    /// `session.end` / connection close). The reply is how many
    /// scripts were removed.
    RemoveInitScriptsOfSession {
        session_id: String,
        reply: oneshot::Sender<usize>,
    },
    /// M202 H14: claim a tab for an automation session (the
    /// session created it), for session-scoped preload.
    ClaimTabForSession {
        tab_id: u64,
        session_id: String,
        reply: oneshot::Sender<()>,
    },
    /// Resize the engine viewport (CDP
    /// `Emulation.setDeviceMetricsOverride` / `clearDeviceMetricsOverride`).
    Resize {
        width: f32,
        height: f32,
        reply: oneshot::Sender<()>,
    },
    /// M215: device pixel ratio (CDP deviceScaleFactor).
    SetDevicePixelRatio {
        dpr: f32,
        reply: oneshot::Sender<()>,
    },
    /// Set the emulated color scheme (CDP
    /// `Emulation.setEmulatedMedia` with `prefers-color-scheme`).
    SetColorScheme {
        scheme: ColorScheme,
        reply: oneshot::Sender<()>,
    },
    /// Set the emulated reduced-motion preference (CDP
    /// `Emulation.setEmulatedMedia` with `prefers-reduced-motion`).
    SetReducedMotion {
        preference: ReducedMotion,
        reply: oneshot::Sender<()>,
    },
    /// F0d test hook: proves a command runs on the engine thread.
    Ping {
        reply: oneshot::Sender<ThreadId>,
    },
}

/// The engine thread's handle. `Clone` (one clone per connection
/// task); dropping the LAST clone closes the channel and the
/// engine thread exits. `EngineActor` is `Send + Sync` — the
/// `mpsc::Sender` is — so connection tasks on any tokio worker
/// can hold it.
#[derive(Clone)]
pub struct EngineActor {
    tx: Sender<EngineCommand>,
    events: broadcast::Sender<TargetEvent>,
    thread_id: ThreadId,
    browser_ws_url: String,
    /// M50: targets with request interception armed, refcounted
    /// per target id (one count per `Fetch.enable` on any
    /// connection). Shared with the engine thread — the server
    /// writes it synchronously on enable/disable/detach/
    /// disconnect, the engine thread reads it in
    /// `navigate_on_tab` to decide the hook install. No engine
    /// command is involved (the engine thread blocks in the
    /// hook, so a command could never reach it in time).
    interception_enabled: Arc<Mutex<HashMap<u64, usize>>>,
    /// M245: shared automation broker (dialogs/channels).
    automation_broker: Arc<AutomationBroker>,
    /// M165: the pause-arbitration registry. One matcher per
    /// (target, side, session): the matcher is the session's
    /// OWN arm predicate (CDP `fetch_matches` for the request
    /// phase + the `fetch_handle_auth` flag for auth; BiDi
    /// `matching_intercept_ids_for_phase` for the armed phases),
    /// snapshotted at registration time and refreshed on every
    /// intercept change. The registry answers one question —
    /// `would_emit_pause` — "would ANY session, on either
    /// side, emit a blocked event for this pause?" An
    /// auto-continue site consults it before pre-empting the
    /// other side's answer. Keyed by session so a dead
    /// session's matcher is removed with it (D4); a matcher
    /// left behind would make a later pause wait for a dead
    /// session — a future hang, not just a leak.
    pause_matchers: Arc<PauseMatcherRegistry>,
}

/// M165 D1: which side of a combined-mode server a pause
/// matcher belongs to. The registry is keyed by (target, side,
/// session): the two sides' matchers are consulted together by
/// `would_emit_pause`, and a session's matchers are removed
/// with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PauseSide {
    Cdp,
    Bidi,
}

/// M165 D1: one pause, as a matcher sees it. The matcher
/// answers "would MY session emit a blocked event for this
/// pause?" — the same predicate its arm uses to decide whether
/// to emit (CDP `fetch_matches` / the auth flag; BiDi
/// `matching_intercept_ids_for_phase`).
#[derive(Debug, Clone)]
pub struct PauseQuery {
    pub target_id: u64,
    pub phase: InterceptPhase,
    pub url: String,
}

/// M165 D1: a session's pause matcher — its own arm predicate,
/// snapshotted at registration time. `Send + Sync`: the
/// registry is shared across the CDP and BiDi connection
/// tasks, and a matcher is consulted from whichever task
/// processes the pause first.
pub type PauseMatcher = Arc<dyn Fn(&PauseQuery) -> bool + Send + Sync>;

/// M165 D1: the shared, match-aware arbitration registry.
/// One matcher per (target, side, session). `register`
/// replaces; `unregister` drops one key; `unregister_session`
/// drops everything a session registered. `would_emit` is
/// true iff ANY matcher for the target matches the query.
/// Matchers are pure predicates (a URL-pattern test, a flag
/// read, a captured phase set) — they never block and never
/// touch the registry, so calling them outside the lock is
/// safe and calling them inside it would be too; the code
/// matchers can never deadlock the registry. `Debug` is
/// hand-written (a matcher is a closure, so no derive):
/// it prints the entry count only, never a matcher.
#[derive(Default)]
pub struct PauseMatcherRegistry {
    inner: Mutex<HashMap<(u64, PauseSide, String), PauseMatcher>>,
}

impl std::fmt::Debug for PauseMatcherRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let n = self.inner.lock().map(|m| m.len()).unwrap_or(0);
        f.debug_struct("PauseMatcherRegistry")
            .field("entries", &n)
            .finish()
    }
}

impl PauseMatcherRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(
        &self,
        target_id: u64,
        side: PauseSide,
        session: &str,
        matcher: PauseMatcher,
    ) {
        let mut map = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        map.insert((target_id, side, session.to_string()), matcher);
    }

    pub fn unregister(&self, target_id: u64, side: PauseSide, session: &str) {
        let mut map = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        map.remove(&(target_id, side, session.to_string()));
    }

    pub fn unregister_session(&self, side: PauseSide, session: &str) {
        let mut map = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        map.retain(|(_, s, sess), _| !(*s == side && sess == session));
    }

    pub fn would_emit(&self, target_id: u64, phase: InterceptPhase, url: &str) -> bool {
        let query = PauseQuery {
            target_id,
            phase,
            url: url.to_string(),
        };
        let candidates: Vec<PauseMatcher> = {
            let map = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            map.iter()
                .filter(|((t, _, _), _)| *t == target_id)
                .map(|(_, m)| Arc::clone(m))
                .collect()
        };
        candidates.iter().any(|m| m(&query))
    }
}

/// M165 D3: a pause's decision sender with first-send-wins.
/// The engine takes the FIRST decision sent on the hook's
/// channel; a second send on the same channel is ignored by
/// the hook, which already returned. `PauseDecision` makes
/// that visible: `send` returns `true` iff THIS call claimed
/// the pause (the decision was sent); a later send returns
/// `false` WITHOUT sending, so the caller can report an
/// honest error instead of `{}` for an answer that never
/// applied. Clones share the claim flag — every session holds
/// a clone of the same pause, and exactly one of them wins.
///
/// The claim-then-send order is airtight: the first claimer
/// always finds the receiver alive, because the hook blocks
/// in `recv()` until a decision arrives or every sender is
/// dropped — and a sender exists exactly while a pending
/// entry (or the in-flight event) holds one. A send can
/// therefore only fail after a claim, never before it; the
/// failure is ignored the same way the raw `mpsc::Sender`
/// sites ignored it.
#[derive(Debug, Clone)]
pub struct PauseDecision {
    tx: Sender<InterceptDecision>,
    claimed: Arc<AtomicBool>,
}

impl PauseDecision {
    pub fn new(tx: Sender<InterceptDecision>) -> Self {
        Self {
            tx,
            claimed: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Send `decision` iff no send has claimed this pause
    /// yet. Returns `true` iff this call claimed the pause.
    pub fn send(&self, decision: InterceptDecision) -> bool {
        if self.claimed.swap(true, Ordering::SeqCst) {
            return false;
        }
        let _ = self.tx.send(decision);
        true
    }
}

impl EngineActor {
    /// Spawn the engine thread with one blank page (`about:blank`,
    /// tab 1) and return the handle plus the thread's `JoinHandle`
    /// (the server joins it after the last actor clone drops).
    /// `browser_ws_url` is the real browser-session URL (built by
    /// the server after binding); `events` is the broadcast
    /// channel the engine thread sends `TargetEvent`s on. Blocks
    /// until the engine thread reports its id — the thread is up
    /// before `start` returns.
    pub fn start(
        browser_ws_url: String,
        events: broadcast::Sender<TargetEvent>,
    ) -> (Self, JoinHandle<()>) {
        let (tx, rx) = mpsc::channel::<EngineCommand>();
        let (id_tx, id_rx) = mpsc::channel::<ThreadId>();
        let events_for_thread = events.clone();
        let interception_enabled = Arc::new(Mutex::new(HashMap::new()));
        let interception_for_thread = interception_enabled.clone();
        let pause_matchers = Arc::new(PauseMatcherRegistry::new());
        let automation_broker = Arc::new(AutomationBroker::new());
        let broker_for_thread = automation_broker.clone();
        let ws_url = browser_ws_url.clone();
        // M27 prerequisite fix: the engine thread runs ALL Boa
        // evaluation, and Boa 0.22's recursive parser/bytecode
        // compiler burns ~400 KB of native stack per nesting level
        // of an object/array literal (measured 2026-11-08: a
        // 5-level nested literal overflows Rust's default 2 MiB
        // thread stack; 15 levels overflow the 8 MiB main thread).
        // Playwright's serialized `callFunctionOn` arguments are
        // ~15 levels deep, so every `page.$` crashed the server
        // with a stack overflow before M27 could start. A 64 MiB
        // stack (~130 levels of headroom) is virtual memory only —
        // pages are committed on demand — and there is exactly one
        // engine thread per server. The CLI (`veyra js`) still runs
        // the engine on the 8 MiB main thread, so deeply nested
        // literals in inline page scripts remain a known CLI-only
        // limit (see DEVTOOLS_EVALUATION.md §3.9).
        let handle = thread::Builder::new()
            .name("veyra-engine".to_string())
            .stack_size(64 * 1024 * 1024)
            .spawn(move || {
                let _ = id_tx.send(thread::current().id());
                engine_thread_main(rx, events_for_thread, ws_url, interception_for_thread, broker_for_thread);
            })
            .expect("engine thread spawns");
        let thread_id = id_rx.recv().expect("engine thread reports its id");
        (
            EngineActor {
                tx,
                events,
                thread_id,
                browser_ws_url,
                interception_enabled,
                pause_matchers,
                automation_broker,
            },
            handle,
        )
    }

    /// Mark a target as interception-armed (M50). Refcounted:
    /// each `Fetch.enable` on any connection adds one, each
    /// matching `Fetch.disable` / detach / disconnect removes
    /// one — the hook is installed for a navigation exactly
    /// while the count is > 0. Sync (plain Mutex): the server
    /// writes it on the enable/disable path without an engine
    /// round-trip. A poisoned lock (a previous holder panicked
    /// — impossible in practice: the critical section is three
    /// lines with no fallible call) recovers via `into_inner`
    /// instead of panicking the server task.
    pub fn set_interception_enabled(&self, target_id: u64, enabled: bool) {
        let mut map = self
            .interception_enabled
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if enabled {
            *map.entry(target_id).or_insert(0) += 1;
        } else if let Some(n) = map.get_mut(&target_id) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                map.remove(&target_id);
            }
        }
    }

    /// Whether any session has interception armed for this
    /// target (M50). Read by the engine thread in
    /// `navigate_on_tab`.
    pub fn is_interception_enabled(&self, target_id: u64) -> bool {
        self.interception_enabled
            .lock()
            .map(|m| m.contains_key(&target_id))
            .unwrap_or(false)
    }

    /// Register one pause matcher for a session on a target
    /// (M165 D1/D4). Replaces any matcher already registered
    /// under the same (target, side, session) — a re-enable
    /// with different patterns re-registers, it never stacks.
    pub fn register_pause_matcher(
        &self,
        target_id: u64,
        side: PauseSide,
        session: &str,
        matcher: PauseMatcher,
    ) {
        self.pause_matchers.register(target_id, side, session, matcher);
    }

    /// Drop one session's matcher for one target (M165 D4).
    pub fn unregister_pause_matcher(&self, target_id: u64, side: PauseSide, session: &str) {
        self.pause_matchers.unregister(target_id, side, session);
    }

    /// Drop every matcher a session registered, on any target
    /// (M165 D4 — detach / disconnect / session end, where the
    /// caller must not have to enumerate the session's targets).
    pub fn unregister_pause_matchers_for_session(&self, side: PauseSide, session: &str) {
        self.pause_matchers.unregister_session(side, session);
    }

    /// Would ANY registered matcher emit a blocked event for
    /// this pause (M165 D1)? True iff some session, on either
    /// side, matches (target, phase, url). The matchers are
    /// cloned out of the lock before they run, so a matcher
    /// never executes while the registry is locked.
    pub fn would_emit_pause(&self, target_id: u64, phase: InterceptPhase, url: &str) -> bool {
        self.pause_matchers.would_emit(target_id, phase, url)
    }

    /// The engine thread's id (F0d test: a `Ping` reply must equal
    /// this, and must differ from the caller's thread id).
    pub fn engine_thread_id(&self) -> ThreadId {
        self.thread_id
    }

    /// The broadcast channel target events arrive on. Connection
    /// tasks subscribe to this.
    /// M245: the shared automation broker.
    pub fn automation_broker(&self) -> Arc<AutomationBroker> {
        self.automation_broker.clone()
    }

    pub fn events(&self) -> broadcast::Receiver<TargetEvent> {
        self.events.subscribe()
    }

    /// The real browser-session WebSocket URL.
    pub fn browser_ws_url(&self) -> &str {
        &self.browser_ws_url
    }

    /// Send a command and await its reply. `None` means the engine
    /// thread is gone (server shutting down) — callers treat that
    /// as an internal error, never as a fake result.
    async fn call<T>(&self, f: impl FnOnce(oneshot::Sender<T>) -> EngineCommand) -> Option<T> {
        let (reply_tx, reply_rx) = oneshot::channel();
        if self.tx.send(f(reply_tx)).is_err() {
            return None;
        }
        reply_rx.await.ok()
    }

    pub async fn get_version(&self) -> Option<VersionInfo> {
        self.call(|reply| EngineCommand::GetVersion { reply }).await
    }

    pub async fn list_targets(&self) -> Option<Vec<TargetInfo>> {
        self.call(|reply| EngineCommand::ListTargets { reply }).await
    }

    pub async fn get_target(&self, target_id: u64) -> Option<Option<TargetInfo>> {
        self.call(|reply| EngineCommand::GetTarget { target_id, reply })
            .await
    }

    /// Route a CDP worker target id to its (owning tab,
    /// worker) (M120). The outer `None` = the engine thread
    /// is gone; the inner `None` = not a worker target.
    pub async fn resolve_worker_target(
        &self,
        target_id: u64,
    ) -> Option<Option<(u64, u64)>> {
        self.call(|reply| EngineCommand::ResolveWorkerTarget { target_id, reply })
            .await
    }

    pub async fn create_target(
        &self,
        url: Option<String>,
        browser_context_id: Option<String>,
        background: bool,
    ) -> Option<Result<TargetInfo, String>> {
        self.call(|reply| EngineCommand::CreateTarget {
            url,
            background,
            browser_context_id,
            reply,
        })
        .await
    }

    /// CDP `Target.createBrowserContext` (M42).
    pub async fn create_browser_context(&self) -> Option<String> {
        self.create_browser_context_with_mode(RenderingMode::Normal).await
    }

    pub async fn create_browser_context_with_mode(
        &self,
        mode: RenderingMode,
    ) -> Option<String> {
        self.call(|reply| EngineCommand::CreateBrowserContext { mode, reply })
            .await
    }

    /// CDP `Target.disposeBrowserContext` (M42). The reply is
    /// the ids of the tabs that actually closed.
    pub async fn set_rendering_mode(
        &self,
        browser_context_id: String,
        mode: RenderingMode,
    ) -> Option<Result<(), String>> {
        self.call(|reply| EngineCommand::SetRenderingMode { browser_context_id, mode, reply }).await
    }

    pub async fn dispose_browser_context(
        &self,
        browser_context_id: String,
    ) -> Option<Result<Vec<u64>, String>> {
        self.call(|reply| EngineCommand::DisposeBrowserContext {
            browser_context_id,
            reply,
        })
        .await
    }

    /// CDP `Target.getBrowserContexts` (M42).
    pub async fn list_browser_contexts(&self) -> Option<Vec<String>> {
        self.call(|reply| EngineCommand::ListBrowserContexts { reply })
            .await
    }

    /// CDP `Storage.getCookies` (M42).
    pub async fn get_cookies(
        &self,
        browser_context_id: String,
    ) -> Option<Result<Vec<CookieView>, String>> {
        self.call(|reply| EngineCommand::GetCookies {
            browser_context_id,
            reply,
        })
        .await
    }

    /// CDP `Storage.setCookies` (M42).
    pub async fn set_cookies(
        &self,
        browser_context_id: String,
        cookies: Vec<CookieInput>,
    ) -> Option<Result<(), String>> {
        self.call(|reply| EngineCommand::SetCookies {
            browser_context_id,
            cookies,
            reply,
        })
        .await
    }

    /// CDP `Storage.clearCookies` (M42).
    pub async fn clear_cookies(
        &self,
        browser_context_id: String,
    ) -> Option<Result<(), String>> {
        self.call(|reply| EngineCommand::ClearCookies {
            browser_context_id,
            reply,
        })
        .await
    }

    /// CDP `Browser.grantPermissions` (M203).
    pub async fn grant_permissions(
        &self,
        browser_context_id: String,
        origin: Option<String>,
        permissions: Vec<String>,
    ) -> Option<Result<(), String>> {
        self.call(|reply| EngineCommand::GrantPermissions {
            browser_context_id,
            origin,
            permissions,
            reply,
        })
        .await
    }

    /// CDP `Browser.resetPermissions` (M203).
    pub async fn reset_permissions(
        &self,
        browser_context_id: String,
    ) -> Option<Result<(), String>> {
        self.call(|reply| EngineCommand::ResetPermissions {
            browser_context_id,
            reply,
        })
        .await
    }

    /// M245: BiDi `permissions.setPermission`.
    pub async fn set_permission(
        &self,
        browser_context_id: String,
        origin: String,
        name: String,
        state: String,
    ) -> Option<Result<(), String>> {
        self.call(|reply| EngineCommand::SetPermission {
            browser_context_id,
            origin,
            name,
            state,
            reply,
        })
        .await
    }

    /// M245: BiDi `network.setExtraHeaders`.
    pub async fn set_extra_headers(
        &self,
        headers: Vec<(String, String)>,
        browser_context_id: Option<String>,
        target_id: Option<u64>,
    ) -> Option<()> {
        self.call(|reply| EngineCommand::SetExtraHeaders {
            headers,
            browser_context_id,
            target_id,
            reply,
        })
        .await
    }

    /// M249: BiDi emulation set (1a).
    pub async fn set_emulation(
        &self,
        feature: EmulationFeature,
        value: Option<EmulationValue>,
        contexts: Option<Vec<u64>>,
        user_contexts: Option<Vec<String>>,
        owner: Option<String>,
    ) -> Option<Result<(), String>> {
        self.call(|reply| EngineCommand::SetEmulation {
            feature,
            value,
            contexts,
            user_contexts,
            owner,
            reply,
        })
        .await
    }

    /// M249: BiDi session end emulation cleanup.
    pub async fn clear_emulation_session(&self, session: String) -> Option<()> {
        self.call(|reply| EngineCommand::ClearEmulationSession { session, reply })
            .await
    }

    /// M245: BiDi `browser.setDownloadBehavior`.
    pub async fn set_download_behavior(
        &self,
        behavior: String,
        destination_folder: Option<String>,
        user_contexts: Option<Vec<String>>,
    ) -> Option<()> {
        self.call(|reply| EngineCommand::SetDownloadBehavior {
            behavior,
            destination_folder,
            user_contexts,
            reply,
        })
        .await
    }

    /// M245: add a preload script with a BiDi channel.
    pub async fn add_init_script_with_channel(
        &self,
        source: String,
        contexts: Option<Vec<u64>>,
        user_contexts: Option<Vec<String>>,
        sandbox: Option<String>,
        owner: InitScriptOwner,
        channel: Option<String>,
    ) -> Option<String> {
        self.call(|reply| EngineCommand::AddInitScript {
            source,
            contexts,
            user_contexts,
            from_bidi: true,
            sandbox,
            owner,
            channel,
            reply,
        })
        .await
    }

    /// BiDi `storage.deleteCookies` (M42).
    pub async fn delete_cookies(
        &self,
        browser_context_id: String,
        name: Option<String>,
        domain: Option<String>,
        path: Option<String>,
    ) -> Option<Result<(), String>> {
        self.call(|reply| EngineCommand::DeleteCookies {
            browser_context_id,
            name,
            domain,
            path,
            reply,
        })
        .await
    }

    pub async fn close_target(&self, target_id: u64) -> Option<bool> {
        self.call(|reply| EngineCommand::CloseTarget { target_id, reply })
            .await
    }

    pub async fn navigate(
        &self,
        target_id: u64,
        url: String,
    ) -> Option<Result<NavigateReply, String>> {
        self.navigate_for(Consumer::Bidi, target_id, url).await
    }

    /// M204 H15: `navigate` for a named consumer (the CDP
    /// server passes `Consumer::Cdp` so its console/exception
    /// watermark is its own).
    pub async fn navigate_for(
        &self,
        consumer: Consumer,
        target_id: u64,
        url: String,
    ) -> Option<Result<NavigateReply, String>> {
        self.call(|reply| EngineCommand::Navigate {
            target_id,
            url,
            consumer,
            reply,
        })
        .await
    }

    pub async fn reload(&self, target_id: u64) -> Option<Result<NavigateReply, String>> {
        self.reload_for(Consumer::Bidi, target_id).await
    }

    pub async fn reload_for(
        &self,
        consumer: Consumer,
        target_id: u64,
    ) -> Option<Result<NavigateReply, String>> {
        self.call(|reply| EngineCommand::Reload {
            target_id,
            consumer,
            reply,
        })
        .await
    }

    /// CDP `Page.setDocumentContent` (M161).
    pub async fn set_document_content(
        &self,
        target_id: u64,
        html: String,
    ) -> Option<Result<NavigateReply, String>> {
        self.call(|reply| EngineCommand::SetDocumentContent {
            target_id,
            html,
            consumer: Consumer::Cdp,
            reply,
        })
        .await
    }

    /// CDP `Page.navigateToHistoryEntry` (M52).
    pub async fn navigate_to_history_entry(
        &self,
        target_id: u64,
        entry_id: u64,
    ) -> Option<Result<NavigateReply, String>> {
        self.call(|reply| EngineCommand::NavigateToHistoryEntry {
            target_id,
            entry_id,
            consumer: Consumer::Cdp,
            reply,
        })
        .await
    }

    /// CDP `Page.getNavigationHistory` (M52): the outer
    /// `Option` is `None` when the engine thread is gone; the
    /// inner one is `None` for an unknown target.
    pub async fn navigation_history(
        &self,
        target_id: u64,
    ) -> Option<Option<(usize, Vec<HistoryEntryView>)>> {
        self.call(|reply| EngineCommand::GetNavigationHistory { target_id, reply })
            .await
    }

    pub async fn evaluate(
        &self,
        target_id: u64,
        expression: String,
        await_promise: bool,
        await_wait: Option<Duration>,
        sandbox: Option<String>,
    ) -> Option<EvaluateOutcome> {
        self.evaluate_for(
            Consumer::Bidi,
            target_id,
            expression,
            await_promise,
            await_wait,
            sandbox,
        )
        .await
    }

    /// M204 H15: `evaluate` for a named consumer.
    #[allow(clippy::too_many_arguments)]
    pub async fn evaluate_for(
        &self,
        consumer: Consumer,
        target_id: u64,
        expression: String,
        await_promise: bool,
        await_wait: Option<Duration>,
        sandbox: Option<String>,
    ) -> Option<EvaluateOutcome> {
        self.call(|reply| EngineCommand::Evaluate {
            target_id,
            expression,
            sandbox,
            await_promise,
            await_wait,
            consumer,
            reply,
        })
        .await
    }

    pub async fn call_function_on(
        &self,
        target_id: u64,
        function_declaration: String,
        this: Option<CallArgument>,
        args: Vec<CallArgument>,
        await_promise: bool,
        await_wait: Option<Duration>,
        sandbox: Option<String>,
    ) -> Option<EvaluateOutcome> {
        self.call_function_on_for(
            Consumer::Bidi,
            target_id,
            function_declaration,
            this,
            args,
            await_promise,
            await_wait,
            sandbox,
        )
        .await
    }

    /// M204 H15: `call_function_on` for a named consumer.
    #[allow(clippy::too_many_arguments)]
    pub async fn call_function_on_for(
        &self,
        consumer: Consumer,
        target_id: u64,
        function_declaration: String,
        this: Option<CallArgument>,
        args: Vec<CallArgument>,
        await_promise: bool,
        await_wait: Option<Duration>,
        sandbox: Option<String>,
    ) -> Option<EvaluateOutcome> {
        self.call(|reply| EngineCommand::CallFunctionOn {
            target_id,
            function_declaration,
            this,
            args,
            sandbox,
            await_promise,
            await_wait,
            consumer,
            reply,
        })
        .await
    }

    /// Evaluate in a worker realm (M120): the worker analogue
    /// of `evaluate` — `target_id` is the owning tab,
    /// `worker_id` selects the worker runtime.
    pub async fn evaluate_worker(
        &self,
        target_id: u64,
        worker_id: u64,
        expression: String,
        await_promise: bool,
        await_wait: Option<Duration>,
    ) -> Option<EvaluateOutcome> {
        self.call(|reply| EngineCommand::EvaluateWorker {
            target_id,
            worker_id,
            expression,
            await_promise,
            await_wait,
            reply,
        })
        .await
    }

    /// `callFunctionOn` in a worker realm (M120): the worker
    /// analogue of `call_function_on`.
    pub async fn call_function_on_worker(
        &self,
        target_id: u64,
        worker_id: u64,
        function_declaration: String,
        this: Option<CallArgument>,
        args: Vec<CallArgument>,
        await_promise: bool,
        await_wait: Option<Duration>,
    ) -> Option<EvaluateOutcome> {
        self.call(|reply| EngineCommand::CallFunctionOnWorker {
            target_id,
            worker_id,
            function_declaration,
            this,
            args,
            await_promise,
            await_wait,
            reply,
        })
        .await
    }

    /// BiDi `script.disown` in a worker realm (M120). `None`
    /// = the engine thread is gone; the inner `Err` is the
    /// engine's `BidiNodeError`.
    pub async fn bidi_disown_worker(
        &self,
        target_id: u64,
        worker_id: u64,
        handles: Vec<BidiDisownHandle>,
    ) -> Option<Result<(), BidiNodeError>> {
        self.call(|reply| EngineCommand::BidiDisownWorker {
            target_id,
            worker_id,
            handles,
            reply,
        })
        .await
    }

    /// BiDi `browsingContext.locateNodes` (M53). `None` = the
    /// engine thread is gone; the inner `Err` is the engine's
    /// `BidiNodeError` (unknown tab / bad locator / stale
    /// handle / unsupported locator).
    pub async fn bidi_locate_nodes(
        &self,
        target_id: u64,
        locator: BidiLocator,
        max_node_count: Option<usize>,
        max_dom_depth: u32,
        start_nodes: Vec<BidiStartNode>,
    ) -> Option<Result<Vec<serde_json::Value>, BidiNodeError>> {
        self.call(|reply| EngineCommand::BidiLocateNodes {
            target_id,
            locator,
            max_node_count,
            max_dom_depth,
            start_nodes,
            reply,
        })
        .await
    }

    /// BiDi `script.disown` (M53). `None` = the engine thread
    /// is gone; the inner `Err` is the engine's
    /// `BidiNodeError` (unknown tab / unknown handle).
    pub async fn bidi_disown(
        &self,
        target_id: u64,
        handles: Vec<BidiDisownHandle>,
        sandbox: Option<String>,
    ) -> Option<Result<(), BidiNodeError>> {
        self.call(|reply| EngineCommand::BidiDisown {
            target_id,
            handles,
            sandbox,
            reply,
        })
        .await
    }

    /// BiDi Tier 2 (M53): the node shape for a result object.
    /// `None` = the engine thread is gone; the inner `None` =
    /// not a DOM node.
    pub async fn bidi_node_for_object(
        &self,
        target_id: u64,
        object_id: JsObjectId,
        sandbox: Option<String>,
    ) -> Option<Option<serde_json::Value>> {
        self.call(|reply| EngineCommand::BidiNodeForObject {
            target_id,
            object_id,
            sandbox,
            reply,
        })
        .await
    }

    pub async fn serialize_object(
        &self,
        target_id: u64,
        id: JsObjectId,
        max_depth: u32,
        sandbox: Option<String>,
    ) -> Option<Option<veyra_engine_api::SerializedValue>> {
        self.call(|reply| EngineCommand::SerializeObject {
            target_id,
            id,
            max_depth,
            sandbox,
            reply,
        })
        .await
    }

    /// Serialize a JS object in a worker realm (M120): the
    /// worker analogue of `serialize_object`.
    pub async fn serialize_object_worker(
        &self,
        target_id: u64,
        worker_id: u64,
        id: JsObjectId,
        max_depth: u32,
    ) -> Option<Option<veyra_engine_api::SerializedValue>> {
        self.call(|reply| EngineCommand::SerializeObjectWorker {
            target_id,
            worker_id,
            id,
            max_depth,
            reply,
        })
        .await
    }

    /// Evaluate in a child frame realm (M179).
    pub async fn evaluate_frame(
        &self,
        frame_id: u64,
        expression: String,
        await_promise: bool,
        await_wait: Option<Duration>,
    ) -> Option<EvaluateOutcome> {
        self.evaluate_frame_world(frame_id, None, expression, await_promise, await_wait)
            .await
    }

    /// M204 H13: evaluate in a child frame's isolated world
    /// (`world` = the key from `ensure_frame_world`).
    pub async fn evaluate_frame_world(
        &self,
        frame_id: u64,
        world: Option<String>,
        expression: String,
        await_promise: bool,
        await_wait: Option<Duration>,
    ) -> Option<EvaluateOutcome> {
        self.call(|reply| EngineCommand::EvaluateFrame {
            frame_id,
            world,
            expression,
            await_promise,
            await_wait,
            reply,
        })
        .await
    }

    /// `callFunctionOn` in a child frame realm (M179).
    pub async fn call_function_on_frame(
        &self,
        frame_id: u64,
        function_declaration: String,
        this: Option<CallArgument>,
        args: Vec<CallArgument>,
        await_promise: bool,
        await_wait: Option<Duration>,
    ) -> Option<EvaluateOutcome> {
        self.call_function_on_frame_world(
            frame_id,
            None,
            function_declaration,
            this,
            args,
            await_promise,
            await_wait,
        )
        .await
    }

    /// M204 H13: `callFunctionOn` in a frame isolated world.
    #[allow(clippy::too_many_arguments)]
    pub async fn call_function_on_frame_world(
        &self,
        frame_id: u64,
        world: Option<String>,
        function_declaration: String,
        this: Option<CallArgument>,
        args: Vec<CallArgument>,
        await_promise: bool,
        await_wait: Option<Duration>,
    ) -> Option<EvaluateOutcome> {
        self.call(|reply| EngineCommand::CallFunctionOnFrame {
            frame_id,
            world,
            function_declaration,
            this,
            args,
            await_promise,
            await_wait,
            reply,
        })
        .await
    }

    /// BiDi `browsingContext.locateNodes` in a child frame (M179).
    pub async fn bidi_locate_nodes_frame(
        &self,
        frame_id: u64,
        locator: BidiLocator,
        max_node_count: Option<usize>,
        max_dom_depth: u32,
        start_nodes: Vec<BidiStartNode>,
    ) -> Option<Result<Vec<serde_json::Value>, BidiNodeError>> {
        self.call(|reply| EngineCommand::BidiLocateNodesFrame {
            frame_id,
            locator,
            max_node_count,
            max_dom_depth,
            start_nodes,
            reply,
        })
        .await
    }

    /// BiDi `script.disown` in a child frame realm (M179).
    pub async fn bidi_disown_frame(
        &self,
        frame_id: u64,
        handles: Vec<BidiDisownHandle>,
    ) -> Option<Result<(), BidiNodeError>> {
        self.call(|reply| EngineCommand::BidiDisownFrame {
            frame_id,
            handles,
            reply,
        })
        .await
    }

    /// BiDi Tier 2 node shape for a frame-realm result (M179).
    pub async fn bidi_node_for_object_frame(
        &self,
        frame_id: u64,
        object_id: JsObjectId,
    ) -> Option<Option<serde_json::Value>> {
        self.call(|reply| EngineCommand::BidiNodeForObjectFrame {
            frame_id,
            object_id,
            reply,
        })
        .await
    }

    /// Serialize a JS object in a child frame realm (M179).
    pub async fn serialize_object_frame(
        &self,
        frame_id: u64,
        id: JsObjectId,
        max_depth: u32,
    ) -> Option<Option<veyra_engine_api::SerializedValue>> {
        self.serialize_object_frame_world(frame_id, None, id, max_depth)
            .await
    }

    /// M204 H13: serialize in a frame isolated world.
    pub async fn serialize_object_frame_world(
        &self,
        frame_id: u64,
        world: Option<String>,
        id: JsObjectId,
        max_depth: u32,
    ) -> Option<Option<veyra_engine_api::SerializedValue>> {
        self.call(|reply| EngineCommand::SerializeObjectFrame {
            frame_id,
            world,
            id,
            max_depth,
            reply,
        })
        .await
    }

    /// M204 H13: get-or-create a top-document isolated world.
    pub async fn ensure_world(
        &self,
        target_id: u64,
        name: String,
    ) -> Option<Result<(), String>> {
        self.call(|reply| EngineCommand::EnsureWorld {
            target_id,
            name,
            reply,
        })
        .await
    }

    /// M204 H13: get-or-create a child frame isolated world;
    /// the reply is the world key.
    pub async fn ensure_frame_world(
        &self,
        frame_id: u64,
        name: String,
    ) -> Option<Result<String, String>> {
        self.call(|reply| EngineCommand::EnsureFrameWorld {
            frame_id,
            name,
            reply,
        })
        .await
    }

    /// M204 M13: CDP `Performance.getMetrics` real subset.
    pub async fn performance_metrics(
        &self,
        target_id: u64,
    ) -> Option<Vec<(String, f64)>> {
        self.call(|reply| EngineCommand::PerformanceMetrics { target_id, reply })
            .await
    }

    /// M275: performance metrics for the active tab.
    pub async fn performance_metrics_active(&self) -> Option<Vec<(String, f64)>> {
        self.call(|reply| EngineCommand::PerformanceMetricsActive { reply })
            .await
    }

    /// All live child frames of a tab (M179).
    pub async fn get_frames(&self, target_id: u64) -> Option<Vec<FrameInfo>> {
        self.call(|reply| EngineCommand::GetFrames { target_id, reply })
            .await
    }

    /// Route a frame id to its owning tab (M179).
    pub async fn resolve_frame(&self, frame_id: u64) -> Option<Option<u64>> {
        self.call(|reply| EngineCommand::ResolveFrame { frame_id, reply })
            .await
    }

    /// Navigate a child frame (M179).
    pub async fn navigate_frame(
        &self,
        frame_id: u64,
        url: String,
    ) -> Option<Result<FrameInfo, String>> {
        self.call(|reply| EngineCommand::NavigateFrame {
            frame_id,
            url,
            reply,
        })
        .await
    }

    /// `subtype: "node"` check in a frame realm (M179).
    pub async fn object_subtype_frame(
        &self,
        frame_id: u64,
        world: Option<String>,
        id: JsObjectId,
    ) -> Option<bool> {
        self.call(|reply| EngineCommand::ObjectSubtypeFrame {
            frame_id,
            world,
            id,
            reply,
        })
        .await
    }

    /// CDP `Runtime.getProperties` in a frame realm (M179).
    pub async fn get_properties_frame(
        &self,
        frame_id: u64,
        world: Option<String>,
        id: JsObjectId,
        own_only: bool,
    ) -> Option<Result<Vec<ObjectProperty>, String>> {
        self.call(|reply| EngineCommand::GetPropertiesFrame {
            frame_id,
            world,
            id,
            own_only,
            reply,
        })
        .await
    }

    /// CDP `Runtime.releaseObject` in a frame realm (M179).
    pub async fn release_object_frame(
        &self,
        frame_id: u64,
        world: Option<String>,
        id: JsObjectId,
    ) -> Option<()> {
        self.call(|reply| EngineCommand::ReleaseObjectFrame {
            frame_id,
            world,
            id,
            reply,
        })
        .await
    }

    pub async fn screenshot(
        &self,
        target_id: u64,
        clip: Option<ClipRect>,
    ) -> Option<Result<Option<Vec<u8>>, String>> {
        self.call(|reply| EngineCommand::Screenshot {
            target_id,
            clip,
            reply,
        })
        .await
    }

    pub async fn screencast_frame(
        &self,
        target_id: u64,
        max_width: Option<u32>,
        max_height: Option<u32>,
    ) -> Option<Result<Option<(Vec<u8>, u32, u32, f32, f32, f32, f32)>, String>> {
        self.call(|reply| EngineCommand::ScreencastFrame {
            target_id,
            max_width,
            max_height,
            reply,
        })
        .await
    }

    pub async fn layout_metrics(&self, target_id: u64) -> Option<Result<LayoutMetrics, String>> {
        self.call(|reply| EngineCommand::LayoutMetrics { target_id, reply })
            .await
    }

    /// CDP `Network.getResponseBody` (M39).
    pub async fn get_response_body(
        &self,
        target_id: u64,
        request_id: String,
    ) -> Option<Option<Result<(String, bool), String>>> {
        self.call(|reply| EngineCommand::GetResponseBody {
            target_id,
            request_id,
            reply,
        })
        .await
    }

    /// BiDi `network.getData` with `dataType: "request"` (M65).
    pub async fn get_request_body(
        &self,
        target_id: u64,
        request_id: String,
    ) -> Option<Option<Result<(String, bool), String>>> {
        self.call(|reply| EngineCommand::GetRequestBody {
            target_id,
            request_id,
            reply,
        })
        .await
    }

    /// CDP `Network.setCacheDisabled` (M50).
    pub async fn set_cache_disabled(&self, target_id: u64, disabled: bool) -> Option<()> {
        self.call(|reply| EngineCommand::SetCacheDisabled {
            target_id,
            disabled,
            reply,
        })
        .await
    }

    pub async fn set_bypass_csp(&self, target_id: u64, bypass: bool) -> Option<()> {
        self.call(|reply| EngineCommand::SetBypassCsp {
            target_id,
            bypass,
            reply,
        })
        .await
    }

    pub async fn print_pdf(
        &self,
        target_id: u64,
        page_w_cm: f64,
        page_h_cm: f64,
        margin_cm: f64,
        scale: f64,
    ) -> Option<Result<Option<Vec<u8>>, String>> {
        self.call(|reply| EngineCommand::PrintPdf {
            target_id,
            page_w_cm,
            page_h_cm,
            margin_cm,
            scale,
            reply,
        })
        .await
    }

    /// Read-only view of one tab's cache flag (M62).
    pub async fn is_cache_disabled(&self, target_id: u64) -> Option<bool> {
        self.call(|reply| EngineCommand::IsCacheDisabled {
            target_id,
            reply,
        })
        .await
    }

    pub async fn set_offline(&self, target_id: u64, offline: bool) -> Option<()> {
        self.call(|reply| EngineCommand::SetOffline { target_id, offline, reply }).await
    }

    /// CDP `Network.clearBrowserCache` (M50).
    pub async fn clear_browser_cache(&self, target_id: u64) -> Option<()> {
        self.call(|reply| EngineCommand::ClearBrowserCache {
            target_id,
            reply,
        })
        .await
    }

    /// CDP `DOM.getDocument` (M27).
    pub async fn dom_get_document(
        &self,
        target_id: u64,
        depth: i32,
    ) -> Option<Result<serde_json::Value, String>> {
        self.call(|reply| EngineCommand::DomGetDocument {
            target_id,
            depth,
            reply,
        })
        .await
    }

    /// CDP `DOM.requestNode` (M27): the nodeId plus the
    /// `DOM.setChildNodes` payloads for the ancestor path.
    pub async fn dom_request_node(
        &self,
        target_id: u64,
        frame_id: Option<u64>,
        world: Option<String>,
        object_id: JsObjectId,
    ) -> Option<Result<(u64, Vec<(u64, serde_json::Value)>), String>> {
        self.call(|reply| EngineCommand::DomRequestNode {
            target_id,
            frame_id,
            world,
            object_id,
            reply,
        })
        .await
    }

    /// CDP `Accessibility.getPartialAXTree` (M153).
    pub async fn ax_get_partial_tree(
        &self,
        target_id: u64,
        frame_id: Option<u64>,
        world: Option<String>,
        node_id: Option<u64>,
        backend_node_id: Option<u64>,
        object_id: Option<JsObjectId>,
        fetch_relatives: bool,
    ) -> Option<Result<serde_json::Value, String>> {
        self.call(|reply| EngineCommand::AxGetPartialTree {
            target_id,
            frame_id,
            world,
            node_id,
            backend_node_id,
            object_id,
            fetch_relatives,
            reply,
        })
        .await
    }

    /// CDP `Accessibility.getFullAXTree` (M153).
    pub async fn ax_get_full_tree(
        &self,
        target_id: u64,
        depth: Option<i32>,
    ) -> Option<Result<serde_json::Value, String>> {
        self.call(|reply| EngineCommand::AxGetFullTree {
            target_id,
            depth,
            reply,
        })
        .await
    }

    /// CDP `Accessibility.getRootAXNode` (M153).
    pub async fn ax_get_root_node(
        &self,
        target_id: u64,
    ) -> Option<Result<serde_json::Value, String>> {
        self.call(|reply| EngineCommand::AxGetRootNode { target_id, reply })
            .await
    }

    /// CDP `Accessibility.getAXNodeAndAncestors` (M153).
    pub async fn ax_get_node_and_ancestors(
        &self,
        target_id: u64,
        frame_id: Option<u64>,
        world: Option<String>,
        node_id: Option<u64>,
        backend_node_id: Option<u64>,
        object_id: Option<JsObjectId>,
    ) -> Option<Result<serde_json::Value, String>> {
        self.call(|reply| EngineCommand::AxGetNodeAndAncestors {
            target_id,
            frame_id,
            world,
            node_id,
            backend_node_id,
            object_id,
            reply,
        })
        .await
    }

    /// CDP `Accessibility.getChildAXNodes` (M153).
    pub async fn ax_get_child_nodes(
        &self,
        target_id: u64,
        ax_node_id: String,
    ) -> Option<Result<serde_json::Value, String>> {
        self.call(|reply| EngineCommand::AxGetChildNodes {
            target_id,
            ax_node_id,
            reply,
        })
        .await
    }

    /// CDP `Accessibility.queryAXTree` (M153).
    pub async fn ax_query_tree(
        &self,
        target_id: u64,
        frame_id: Option<u64>,
        world: Option<String>,
        node_id: Option<u64>,
        backend_node_id: Option<u64>,
        object_id: Option<JsObjectId>,
        accessible_name: Option<String>,
        role: Option<String>,
    ) -> Option<Result<serde_json::Value, String>> {
        self.call(|reply| EngineCommand::AxQueryTree {
            target_id,
            frame_id,
            world,
            node_id,
            backend_node_id,
            object_id,
            accessible_name,
            role,
            reply,
        })
        .await
    }

    /// M163 D3: DOM mutations since the last AX drain for
    /// `target_id` (advances the AX cursor). `None` = the
    /// engine thread is gone OR the tab has no runtime —
    /// either way the caller treats it as "no mutation".
    pub async fn ax_mutation_count(&self, target_id: u64) -> Option<Option<usize>> {
        self.call(|reply| EngineCommand::AxMutationCount { target_id, reply })
            .await
    }

    /// CDP `DOM.getFrameOwner` (M184).
    pub async fn dom_get_frame_owner(
        &self,
        target_id: u64,
        frame_id: u64,
    ) -> Option<Result<(u64, u64), String>> {
        self.call(|reply| EngineCommand::DomGetFrameOwner {
            target_id,
            frame_id,
            reply,
        })
        .await
    }

    /// CDP `DOM.describeNode` (M27).
    pub async fn dom_describe_node(
        &self,
        target_id: u64,
        frame_id: Option<u64>,
        world: Option<String>,
        node_id: Option<u64>,
        backend_node_id: Option<u64>,
        object_id: Option<JsObjectId>,
        depth: Option<i32>,
    ) -> Option<Result<serde_json::Value, String>> {
        self.call(|reply| EngineCommand::DomDescribeNode {
            target_id,
            frame_id,
            world,
            node_id,
            backend_node_id,
            object_id,
            depth,
            reply,
        })
        .await
    }

    /// CDP `DOM.resolveNode` (M27): the `__veyra_refs` id of the
    /// node's JS wrapper.
    pub async fn dom_resolve_node(
        &self,
        target_id: u64,
        frame_id: Option<u64>,
        world: Option<String>,
        node_id: Option<u64>,
        backend_node_id: Option<u64>,
        object_id: Option<JsObjectId>,
    ) -> Option<Result<(JsObjectId, Option<u64>), String>> {
        self.call(|reply| EngineCommand::DomResolveNode {
            target_id,
            frame_id,
            world,
            node_id,
            backend_node_id,
            object_id,
            reply,
        })
        .await
    }

    /// CDP `DOM.getContentQuads` (M27).
    pub async fn dom_get_content_quads(
        &self,
        target_id: u64,
        frame_id: Option<u64>,
        world: Option<String>,
        node_id: Option<u64>,
        backend_node_id: Option<u64>,
        object_id: Option<JsObjectId>,
    ) -> Option<Result<Vec<[f64; 8]>, String>> {
        self.call(|reply| EngineCommand::DomGetContentQuads {
            target_id,
            frame_id,
            world,
            node_id,
            backend_node_id,
            object_id,
            reply,
        })
        .await
    }

    /// CDP `DOM.getBoxModel` (M27).
    pub async fn dom_get_box_model(
        &self,
        target_id: u64,
        frame_id: Option<u64>,
        world: Option<String>,
        node_id: Option<u64>,
        backend_node_id: Option<u64>,
        object_id: Option<JsObjectId>,
    ) -> Option<Result<serde_json::Value, String>> {
        self.call(|reply| EngineCommand::DomGetBoxModel {
            target_id,
            frame_id,
            world,
            node_id,
            backend_node_id,
            object_id,
            reply,
        })
        .await
    }

    /// CDP `DOM.scrollIntoViewIfNeeded` (M27).
    pub async fn dom_scroll_into_view(
        &self,
        target_id: u64,
        frame_id: Option<u64>,
        world: Option<String>,
        node_id: Option<u64>,
        backend_node_id: Option<u64>,
        object_id: Option<JsObjectId>,
    ) -> Option<Result<(), String>> {
        self.call(|reply| EngineCommand::DomScrollIntoView {
            target_id,
            frame_id,
            world,
            node_id,
            backend_node_id,
            object_id,
            reply,
        })
        .await
    }

    /// CDP `DOM.setFileInputFiles` (M195).
    pub async fn dom_set_file_input_files(
        &self,
        target_id: u64,
        frame_id: Option<u64>,
        world: Option<String>,
        node_id: Option<u64>,
        backend_node_id: Option<u64>,
        object_id: Option<JsObjectId>,
        files: Vec<SelectedFile>,
    ) -> Option<Result<(), String>> {
        self.call(|reply| EngineCommand::DomSetFileInputFiles {
            target_id,
            frame_id,
            world,
            node_id,
            backend_node_id,
            object_id,
            files,
            reply,
        })
        .await
    }

    /// BiDi `input.setFiles` (M195).
    pub async fn bidi_set_files(
        &self,
        target_id: u64,
        shared_id: String,
        files: Vec<SelectedFile>,
    ) -> Option<Result<(), (&'static str, String)>> {
        self.call(|reply| EngineCommand::BidiSetFiles {
            target_id,
            shared_id,
            files,
            reply,
        })
        .await
    }

    /// CDP `Input.dispatchMouseEvent` (M37).
    pub async fn dispatch_mouse_event(
        &self,
        target_id: u64,
        kind: MouseEventKind,
        x: f64,
        y: f64,
        button: i32,
        buttons: i32,
        click_count: i32,
        modifiers: u32,
    ) -> Option<()> {
        self.call(|reply| EngineCommand::DispatchMouseEvent {
            target_id,
            kind,
            x,
            y,
            button,
            buttons,
            click_count,
            modifiers,
            reply,
        })
        .await
    }

    /// CDP `Input.dispatchMouseEvent` `mouseWheel` (M88).
    pub async fn wheel_scroll(
        &self,
        target_id: u64,
        x: f32,
        y: f32,
        delta_x: f32,
        delta_y: f32,
    ) -> Option<()> {
        self.call(|reply| EngineCommand::WheelScroll {
            target_id,
            x,
            y,
            delta_x,
            delta_y,
            reply,
        })
        .await
    }

    /// CDP `Input.dispatchTouchEvent` (M40).
    pub async fn dispatch_touch_event(
        &self,
        target_id: u64,
        kind: TouchEventKind,
        points: Vec<TouchPointInput>,
    ) -> Option<()> {
        self.call(|reply| EngineCommand::DispatchTouchEvent {
            target_id,
            kind,
            points,
            reply,
        })
        .await
    }

    /// CDP `Emulation.setTouchEmulationEnabled` (M40).
    /// M41: per tab — the caller passes the session's target,
    /// so the emulation lands on that tab's `TabJs` only.
    pub async fn set_touch_emulation(
        &self,
        target_id: u64,
        enabled: bool,
        max_touch_points: Option<u32>,
    ) -> Option<()> {
        self.call(|reply| EngineCommand::SetTouchEmulation {
            target_id,
            enabled,
            max_touch_points,
            reply,
        })
        .await
    }

    /// CDP `Emulation.setTimezoneOverride` (M147).
    /// M147: per tab — the caller passes the session's target,
    /// so the override lands on that tab's `TabJs` only.
    pub async fn set_timezone_override(
        &self,
        target_id: u64,
        timezone: Option<String>,
    ) -> Option<()> {
        self.call(|reply| EngineCommand::SetTimezoneOverride {
            target_id,
            timezone,
            reply,
        })
        .await
    }

    /// CDP `Input.dispatchKeyEvent` (M38).
    pub async fn dispatch_key_event(
        &self,
        target_id: u64,
        kind: KeyEventKind,
        key: String,
        code: String,
        text: String,
        vk_code: i32,
        location: i32,
        modifiers: u32,
    ) -> Option<()> {
        self.call(|reply| EngineCommand::DispatchKeyEvent {
            target_id,
            kind,
            key,
            code,
            text,
            vk_code,
            location,
            modifiers,
            reply,
        })
        .await
    }

    /// CDP `Input.insertText` (M38).
    pub async fn insert_text(&self, target_id: u64, text: String) -> Option<bool> {
        self.call(|reply| EngineCommand::InsertText {
            target_id,
            text,
            reply,
        })
        .await
    }

    /// Is the `__veyra_refs` object `id` a DOM node wrapper?
    /// (M27 baseline — `subtype: "node"` for Playwright.)
    pub async fn object_subtype(
        &self,
        target_id: u64,
        world: Option<String>,
        id: JsObjectId,
    ) -> Option<bool> {
        self.call(|reply| EngineCommand::ObjectSubtype {
            target_id,
            world,
            id,
            reply,
        })
        .await
    }

    /// CDP `Runtime.getProperties` (M27 baseline).
    pub async fn get_properties(
        &self,
        target_id: u64,
        world: Option<String>,
        id: JsObjectId,
        own_only: bool,
    ) -> Option<Result<Vec<ObjectProperty>, String>> {
        self.call(|reply| EngineCommand::GetProperties {
            target_id,
            world,
            id,
            own_only,
            reply,
        })
        .await
    }

    /// CDP `Runtime.releaseObject` (M27 baseline).
    pub async fn release_object(
        &self,
        target_id: u64,
        world: Option<String>,
        id: JsObjectId,
    ) -> Option<()> {
        self.call(|reply| EngineCommand::ReleaseObject {
            target_id,
            world,
            id,
            reply,
        })
        .await
    }

    pub async fn bring_to_front(&self, target_id: u64) -> Option<bool> {
        self.call(|reply| EngineCommand::BringToFront { target_id, reply })
            .await
    }

    pub async fn add_init_script(
        &self,
        source: String,
        contexts: Option<Vec<u64>>,
        from_bidi: bool,
        sandbox: Option<String>,
        owner: InitScriptOwner,
    ) -> Option<String> {
        self.call(|reply| EngineCommand::AddInitScript {
            source,
            contexts,
            user_contexts: None,
            from_bidi,
            sandbox,
            owner,
            channel: None,
            reply,
        })
        .await
    }

    /// M204 A200-M17: `add_init_script` with a BiDi
    /// `userContexts` scope.
    pub async fn add_init_script_with_user_contexts(
        &self,
        source: String,
        user_contexts: Option<Vec<String>>,
        from_bidi: bool,
        sandbox: Option<String>,
        owner: InitScriptOwner,
    ) -> Option<String> {
        self.call(|reply| EngineCommand::AddInitScript {
            source,
            contexts: None,
            user_contexts,
            from_bidi,
            sandbox,
            owner,
            channel: None,
            reply,
        })
        .await
    }

    pub async fn remove_init_script(&self, identifier: String) -> Option<bool> {
        self.call(|reply| EngineCommand::RemoveInitScript {
            identifier,
            reply,
        })
        .await
    }

    /// M117: remove a preload script only when its owner
    /// matches (BiDi `script.removePreloadScript`).
    pub async fn remove_init_script_owned(
        &self,
        identifier: String,
        owner: InitScriptOwner,
    ) -> Option<bool> {
        self.call(|reply| EngineCommand::RemoveInitScriptOwned {
            identifier,
            owner,
            reply,
        })
        .await
    }

    /// M117: prune every script owned by one BiDi session
    /// (`session.end` / connection close). Returns how many
    /// scripts were removed.
    pub async fn remove_init_scripts_of_session(&self, session_id: String) -> Option<usize> {
        self.call(|reply| EngineCommand::RemoveInitScriptsOfSession {
            session_id,
            reply,
        })
        .await
    }

    /// M202 H14: claim a tab for an automation session.
    pub async fn claim_tab_for_session(&self, tab_id: u64, session_id: String) -> Option<()> {
        self.call(|reply| EngineCommand::ClaimTabForSession {
            tab_id,
            session_id,
            reply,
        })
        .await
    }

    pub async fn resize(&self, width: f32, height: f32) -> Option<()> {
        self.call(|reply| EngineCommand::Resize {
            width,
            height,
            reply,
        })
        .await
    }

    pub async fn set_device_pixel_ratio(&self, dpr: f32) -> Option<()> {
        self.call(|reply| EngineCommand::SetDevicePixelRatio { dpr, reply }).await
    }

    pub async fn set_color_scheme(&self, scheme: ColorScheme) -> Option<()> {
        self.call(|reply| EngineCommand::SetColorScheme { scheme, reply })
            .await
    }

    pub async fn set_reduced_motion(&self, preference: ReducedMotion) -> Option<()> {
        self.call(|reply| EngineCommand::SetReducedMotion {
            preference,
            reply,
        })
        .await
    }

    pub async fn ping(&self) -> Option<ThreadId> {
        self.call(|reply| EngineCommand::Ping { reply }).await
    }
}

/// Read the active tab's title/URL from the browser without
/// switching tabs (the tab list carries both).
/// Read upload files from disk (M195 — shared by CDP
/// `DOM.setFileInputFiles` and BiDi `input.setFiles`): name
/// is the basename, `lastModified` the mtime in ms, `type`
/// guessed from the extension (a small table; unknown →
/// `""`, never invented). A missing/unreadable path is an
/// honest error naming the path.
pub fn read_selected_files(paths: &[String]) -> Result<Vec<SelectedFile>, String> {
    fn one(path: &str) -> Result<SelectedFile, String> {
        let bytes = std::fs::read(path)
            .map_err(|e| format!("Failed to load file: {path}: {e}"))?;
        let name = std::path::Path::new(path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string());
        let last_modified = std::fs::metadata(path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as f64)
            .unwrap_or(0.0);
        Ok(SelectedFile {
            type_: mime_guess(&name).to_string(),
            name,
            last_modified,
            bytes: std::sync::Arc::new(bytes),
            path: Some(path.to_string()),
        })
    }
    // M229: a directory path expands recursively (sorted) —
    // the `webkitdirectory` / `showDirectoryPicker` shape.
    // Each file keeps its real path, so the picker glue can
    // reconstruct the chosen root. Symlinks are not followed
    // into directories (cycle safety); unreadable entries
    // are honest errors.
    fn expand(dir: &std::path::Path, out: &mut Vec<SelectedFile>) -> Result<(), String> {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .map_err(|e| format!("Failed to load file: {}: {e}", dir.display()))?
            .collect::<Result<_, _>>()
            .map_err(|e| format!("Failed to load file: {}: {e}", dir.display()))?;
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let path = entry.path();
            let ft = entry
                .file_type()
                .map_err(|e| format!("Failed to load file: {}: {e}", path.display()))?;
            if ft.is_dir() {
                expand(&path, out)?;
            } else if ft.is_file() {
                out.push(one(&path.to_string_lossy())?);
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    for path in paths {
        if std::fs::metadata(path).map(|m| m.is_dir()).unwrap_or(false) {
            expand(std::path::Path::new(path), &mut out)?;
        } else {
            out.push(one(path)?);
        }
    }
    Ok(out)
}

/// Extension → MIME for upload `File.type` (M195). The common
/// web/upload types only; anything else is `""` (Chrome's
/// table is OS-backed and far larger — pinned deviation).
fn mime_guess(name: &str) -> &'static str {
    let ext = name
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "txt" => "text/plain",
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "js" | "mjs" => "text/javascript",
        "json" => "application/json",
        "xml" => "text/xml",
        "csv" => "text/csv",
        "md" => "text/markdown",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "gz" => "application/gzip",
        "mp3" => "audio/mpeg",
        "mp4" => "video/mp4",
        "wav" => "audio/wav",
        _ => "",
    }
}

fn target_info_for(engine: &Engine, target_id: u64, attached: bool) -> Option<TargetInfo> {
    // M120: worker targets first — their ids live in a
    // separate space from tab ids, so a tab lookup would miss
    // them (and a worker id can never collide with a tab id).
    if let Some((tab_id, worker_id)) = engine.resolve_worker_target(target_id) {
        return engine
            .workers()
            .into_iter()
            .find(|w| w.tab_id == tab_id && w.worker_id == worker_id)
            .map(|w| TargetInfo::worker(target_id, w.url, attached, &w.browser_context_id));
    }
    engine
        .browser()
        .tabs()
        .iter()
        .find(|tab| tab.id == target_id)
        .map(|tab| {
            let mut info = TargetInfo::page_in_context(
                target_id,
                tab.title.clone(),
                tab.url.clone(),
                attached,
                &tab.browser_context_id,
            );
            // M214: popup opener (CDP openerId = opener TAB).
            info.opener_id = engine.opener_tab_of(target_id).map(|t| t.to_string());
            info.opener_context_id = engine.opener_context_of(target_id);
            info
        })
}

/// M155: the owning user-context id for `target_id` — the
/// `browser_context_id` the tab (or worker) lives in,
/// `"default"` when the target has none or is gone. The BiDi
/// converter is sync and must never await an actor round-trip
/// (M141), so the id travels inside `TargetEvent`.
fn browser_context_id_for(engine: &Engine, target_id: u64) -> String {
    target_info_for(engine, target_id, false)
        .and_then(|info| info.browser_context_id)
        .unwrap_or_else(|| "default".to_string())
}

/// M204 H15: console entries not yet delivered to this
/// consumer — the exact mirror of `script_errors_new`. The
/// old per-command `before` count swallowed console output
/// a timer produced BETWEEN commands on the main frame (the
/// next command's fresh count already included it, so the
/// tail was empty — the console twin of the M96 H2 case,
/// left open then). The delivered watermark survives across
/// commands, so the next command from the same consumer
/// delivers it; keyed per consumer, so CDP and BiDi each
/// observe every entry exactly once instead of racing for
/// one shared diff. `recreated` (navigation replaced the
/// runtime) makes the whole post-command list new, like
/// `script_errors_new`.
/// M111: the realm matters — console output is per-realm, so
/// the diff comes from the realm runtime that ran, not the
/// main one.
fn console_new(
    engine: &Engine,
    target_id: u64,
    sandbox: Option<&str>,
    delivered: usize,
    recreated: bool,
) -> Vec<ConsoleEntry> {
    let logs = engine.console_logs_in_realm(target_id, sandbox);
    if recreated || logs.len() < delivered {
        logs.to_vec()
    } else {
        logs[delivered..].to_vec()
    }
}

/// M204 H15: delivered watermarks keyed by (tab, realm,
/// consumer) — one map shape for console and script errors.
type Watermarks = HashMap<(u64, Option<String>, Consumer), usize>;

/// M96: script errors recorded since `delivered` — the
/// per-tab watermark of how many of the tab's `script_errors()`
/// have already been handed to a command (kept in
/// `engine_thread_main`, one entry per tab). The exact mirror
/// of `console_new` in shape, with two deliberate differences
/// (see below): the tail of `script_errors()` after the
/// watermark, or ALL of them when the runtime was recreated
/// during the command. Dedup is structural: an error delivered
/// once can never be delivered again, because the watermark
/// advances past it the moment it is delivered — the next
/// command sees an empty tail.
///
/// Difference 1 — the watermark, not a fresh count. The plan's
/// per-command `before` cannot see errors a timer records
/// during the idle tick BETWEEN commands (the M32 tick fires
/// while the actor waits): the next command's fresh count
/// already includes them, so the tail is empty and the timer
/// throw stays silent — the M89 H2 case, which M96 exists to
/// close. The watermark survives across commands, so a
/// between-commands error is delivered by the next command
/// that runs on the tab. (M204 H15: the console diff got the
/// same watermark treatment, and both watermarks are keyed
/// per consumer so CDP and BiDi no longer race.)
///
/// Difference 2 — recreation-aware. The plan's model —
/// "recreated ⟺ the list is shorter than `before`" — is wrong
/// when the new document records at least as many errors as
/// the old one had (old = 1, new = 1 → the tail is empty and
/// the new error is lost; the actor test below pins it).
/// `recreated` is a reliable signal instead: true when the
/// command navigated — every successful navigation recreates
/// the runtime (`setup_js_for` → `release_document` clears
/// the list; all navigation paths funnel through
/// `load_html_impl`), and the navigate site only reaches the
/// diff on success, so it is always recreated there; the
/// evaluate sites use the M57 loader-id check
/// (`navigated.is_some()`). When recreated, the WHOLE
/// post-command list is new; otherwise the tail. The `len <
/// delivered` arm stays as belt-and-braces for any future
/// clear path.
/// M111: as `console_new` — the error diff comes from the
/// realm runtime that ran.
fn script_errors_new(engine: &Engine, target_id: u64, sandbox: Option<&str>, delivered: usize, recreated: bool) -> Vec<JsError> {
    let errors = engine.script_errors_in_realm(target_id, sandbox);
    if recreated || errors.len() < delivered {
        errors.to_vec()
    } else {
        errors[delivered..].to_vec()
    }
}

/// How long the engine thread waits for a command before firing
/// due JS timers (M32). 10 ms: `setTimeout(300)` fires within
/// ~300–310 ms, far inside Playwright's 5 s `waitForSelector`
/// budget, and the idle cost of one tick (empty timer scan +
/// empty job drain) is negligible — measured in
/// `docs/TIMER_TICK_EVALUATION.md` §2.4.
const TICK_INTERVAL: Duration = Duration::from_millis(10);

/// The engine thread: owns the `Engine`, runs commands serially
/// until every `EngineActor` clone is dropped.
fn engine_thread_main(
    rx: Receiver<EngineCommand>,
    events: broadcast::Sender<TargetEvent>,
    browser_ws_url: String,
    interception_enabled: Arc<Mutex<HashMap<u64, usize>>>,
    automation_broker: Arc<AutomationBroker>,
) {
    let mut engine = Engine::new(Config::default());
    // M245: broker sink -> TargetEvent broadcast.
    {
        let events = events.clone();
        automation_broker.set_sink(Arc::new(move |event| {
            let target = match event {
                BrokerEvent::PromptOpened { tab_id, context_id, kind, message, default_value } => {
                    TargetEvent::UserPromptOpened {
                        target_id: tab_id,
                        browser_context_id: context_id,
                        kind,
                        message,
                        default_value,
                    }
                }
                BrokerEvent::PromptClosed { tab_id, context_id, accepted, user_text } => {
                    TargetEvent::UserPromptClosed {
                        target_id: tab_id,
                        browser_context_id: context_id,
                        accepted,
                        user_text,
                    }
                }
                BrokerEvent::ScriptMessage { tab_id, context_id, channel, data } => {
                    TargetEvent::ScriptMessage {
                        target_id: tab_id,
                        browser_context_id: context_id,
                        channel,
                        data,
                    }
                }
            };
            let _ = events.send(target);
        }));
    }
    engine.set_automation_broker(automation_broker);
    // M96: per-tab delivered watermark for script errors — how
    // many of each tab's `script_errors()` have already been
    // handed to a command as `script_errors_new` (see the
    // helper). Tab ids are minted monotonically and never
    // reused, so a stale entry can never collide with a new
    // tab; CloseTarget still drops it.
    let mut errors_delivered: Watermarks = HashMap::new();
    // M204 H15: the console twin of `errors_delivered`.
    let mut console_delivered: Watermarks = HashMap::new();
    // M120: per-worker delivered watermarks for script errors
    // and console entries — how many of each worker's
    // `script_errors()` / `console_logs()` have already been
    // handed to a command / broadcast (see
    // `broadcast_worker_events`). Worker ids are engine-
    // monotonic and never reused, so a stale entry can never
    // collide with a new worker.
    let mut worker_errors_delivered: HashMap<u64, usize> = HashMap::new();
    let mut worker_console_delivered: HashMap<u64, usize> = HashMap::new();
    // M179: per-frame delivered watermarks, same shape.
    // M204 H13: keyed (frame, world) — an isolated world's
    // console/error lists are its own; `None` is the frame
    // realm the broadcast drain reads.
    let mut frame_errors_delivered: HashMap<(u64, Option<String>), usize> = HashMap::new();
    let mut frame_console_delivered: HashMap<(u64, Option<String>), usize> = HashMap::new();
    // One blank page at startup, so the server always has a target
    // even before any client connects (and so `page.evaluate`
    // works on the blank page: `load_html` creates the runtime).
    // M52: NO-PUSH — `Browser::new` already pushed the blank
    // entry for tab 1, so this load only creates the runtime;
    // pushing again would record a duplicate about:blank entry
    // (a fresh tab honestly has `history.length` 1, Chrome-like).
    engine.load_html_no_push("about:blank", "");
    loop {
        match rx.recv_timeout(TICK_INTERVAL) {
            Ok(cmd) => {
                // M114: refresh every tab's JS clock at command
                // start — the single choke point for BiDi + CDP
                // (every command from both servers funnels through
                // this loop). A blocking command starves the idle
                // tick, so without this a timer created by the
                // NEXT command would get `due = stale_now + delay`
                // and fire almost immediately (M111 §2.7). The
                // refresh is a pure clock set — it fires no timers
                // and drains nothing — and it runs on the engine
                // thread before the command's JS, so the
                // driven-clock contract of the runtime unit tests
                // (which never go through this loop) is untouched.
                engine.refresh_js_clocks();
                // M268: queued page tasks (MessageChannel /
                // scheduler work, due timers, popstate-driven
                // React updates) run BEFORE the next automation
                // command, like a browser task queue — without
                // this they waited for the 10ms idle tick and a
                // Playwright evaluate right after a click read
                // pre-update DOM (React hash-filter bench).
                let _ = engine.tick_js(Instant::now());
                match cmd {
            EngineCommand::GetVersion { reply } => {
                let _ = reply.send(VersionInfo {
                    browser: format!("Veyra/{}", Engine::version()),
                    // Read from the RUNNING engine's config, not a
                    // static — the server's engine is the authority.
                    user_agent: engine.browser().config.user_agent.clone(),
                    ws_url: browser_ws_url.clone(),
                });
            }
            EngineCommand::ListTargets { reply } => {
                let mut targets: Vec<TargetInfo> = engine
                    .browser()
                    .tabs()
                    .iter()
                    .map(|tab| {
                        TargetInfo::page_in_context(
                            tab.id,
                            tab.title.clone(),
                            tab.url.clone(),
                            false,
                            &tab.browser_context_id,
                        )
                    })
                    .collect();
                // M120: worker targets after the pages.
                for w in engine.workers() {
                    targets.push(TargetInfo::worker(
                        w.target_id,
                        w.url,
                        false,
                        &w.browser_context_id,
                    ));
                }
                let _ = reply.send(targets);
            }
            EngineCommand::GetTarget { target_id, reply } => {
                let _ = reply.send(target_info_for(&engine, target_id, false));
            }
            EngineCommand::ResolveWorkerTarget { target_id, reply } => {
                let _ = reply.send(engine.resolve_worker_target(target_id));
            }
            EngineCommand::CreateTarget {
                url,
                background,
                browser_context_id,
                reply,
            } => {
                // M42: the engine is the single choke point for
                // the context check — an unknown id errors here
                // for CDP and BiDi alike, instead of each caller
                // keeping its own list.
                let context_id = browser_context_id.as_deref().unwrap_or("default");
                if !engine.context_exists(context_id) {
                    let _ = reply.send(Err(format!(
                        "no such browser context: {context_id}"
                    )));
                    continue;
                }
                let prev_foreground = engine.browser().foreground_tab_id();
                let id = engine.browser_mut().new_tab_in_context(context_id);
                if background {
                    // M192: restore foreground BEFORE navigating
                    // so load scripts already read "hidden".
                    engine.browser_mut().set_foreground_tab(prev_foreground);
                }
                engine.sync_visibility();
                // A new tab starts at about:blank; navigate when a
                // URL was given. A failed navigation leaves the tab
                // at about:blank — the TARGET was still created, so
                // the command succeeds with the real post-attempt
                // state (Chrome creates the target regardless of
                // the load outcome).
                if let Some(url) = &url {
                    let _ = engine.navigate(url);
                    // M39: a `createTarget` navigation fetched —
                    // broadcast its network events for the new tab.
                    broadcast_network_events(&mut engine, &events, id);
                }
                let info = target_info_for(&engine, id, false)
                    .expect("a tab just created by new_tab() exists");
                let _ = events.send(TargetEvent::Created {
                    target: info.clone(),
                });
                let _ = reply.send(Ok(info));
            }
            EngineCommand::CreateBrowserContext { mode, reply } => {
                let _ = reply.send(engine.create_browser_context_with_mode(mode));
            }
            EngineCommand::SetRenderingMode { browser_context_id, mode, reply } => {
                let _ = reply.send(engine.set_rendering_mode(&browser_context_id, mode));
            }
            EngineCommand::DisposeBrowserContext {
                browser_context_id,
                reply,
            } => {
                // M42: the default context can never be disposed
                // — check BEFORE closing any tab, or the close
                // loop below would destroy the default tabs and
                // then error anyway.
                if browser_context_id == "default" {
                    let _ = reply.send(Err(
                        "the default browser context cannot be disposed".to_string(),
                    ));
                    continue;
                }
                // Close the context's tabs through the engine
                // entry point (`close_tab` drops the runtime
                // too), broadcasting `Destroyed` for exactly the
                // tabs that actually closed. A tab that cannot
                // close (the last-tab guard) aborts the dispose:
                // the context stays listed (the M40 behaviour).
                let tab_ids: Vec<u64> = engine
                    .browser()
                    .tabs()
                    .iter()
                    .filter(|t| t.browser_context_id == browser_context_id)
                    .map(|t| t.id)
                    .collect();
                let mut closed: Vec<u64> = Vec::new();
                let mut failed = false;
                for tab_id in tab_ids {
                    if engine.close_tab(tab_id) {
                        closed.push(tab_id);
                        let _ = events.send(TargetEvent::Destroyed { target_id: tab_id });
                    } else {
                        failed = true;
                        break;
                    }
                }
                if failed {
                    let _ = reply.send(Err(format!(
                        "browser context {browser_context_id} still has targets"
                    )));
                    continue;
                }
                // The engine forgets the id and drops the jar +
                // cache; its own close loop is a no-op now (the
                // tabs are already closed above).
                match engine.dispose_browser_context(&browser_context_id) {
                    Ok(()) => {
                        let _ = reply.send(Ok(closed));
                    }
                    Err(message) => {
                        let _ = reply.send(Err(message));
                    }
                }
            }
            EngineCommand::ListBrowserContexts { reply } => {
                let _ = reply.send(engine.list_browser_contexts());
            }
            EngineCommand::GetCookies {
                browser_context_id,
                reply,
            } => {
                let _ = reply.send(engine.cookies_for_context(&browser_context_id));
            }
            EngineCommand::SetCookies {
                browser_context_id,
                cookies,
                reply,
            } => {
                let _ = reply
                    .send(engine.set_cookies_for_context(&browser_context_id, cookies));
            }
            EngineCommand::ClearCookies {
                browser_context_id,
                reply,
            } => {
                let _ = reply.send(engine.clear_cookies_for_context(&browser_context_id));
            }
            EngineCommand::GrantPermissions {
                browser_context_id,
                origin,
                permissions,
                reply,
            } => {
                let _ = reply.send(engine.grant_permissions(
                    &browser_context_id,
                    origin.as_deref(),
                    &permissions,
                ));
            }
            EngineCommand::ResetPermissions {
                browser_context_id,
                reply,
            } => {
                let _ = reply.send(engine.reset_permissions(&browser_context_id));
            }
            EngineCommand::SetPermission {
                browser_context_id,
                origin,
                name,
                state,
                reply,
            } => {
                let _ = reply.send(engine.set_permission(
                    &browser_context_id,
                    &origin,
                    &name,
                    &state,
                ));
            }
            EngineCommand::SetExtraHeaders {
                headers,
                browser_context_id,
                target_id,
                reply,
            } => {
                engine.set_extra_headers(
                    headers,
                    browser_context_id.as_deref(),
                    target_id,
                );
                let _ = reply.send(());
            }
            EngineCommand::SetEmulation {
                feature,
                value,
                contexts,
                user_contexts,
                owner,
                reply,
            } => {
                let _ = reply.send(engine.set_emulation(
                    feature,
                    value,
                    contexts,
                    user_contexts,
                    owner,
                ));
            }
            EngineCommand::ClearEmulationSession { session, reply } => {
                engine.clear_emulation_session(&session);
                let _ = reply.send(());
            }
            EngineCommand::SetDownloadBehavior {
                behavior,
                destination_folder,
                user_contexts,
                reply,
            } => {
                engine.set_download_behavior(behavior, destination_folder, user_contexts);
                let _ = reply.send(());
            }
            EngineCommand::DeleteCookies {
                browser_context_id,
                name,
                domain,
                path,
                reply,
            } => {
                let _ = reply.send(engine.delete_cookies_for_context(
                    &browser_context_id,
                    name.as_deref(),
                    domain.as_deref(),
                    path.as_deref(),
                ));
            }
            EngineCommand::CloseTarget { target_id, reply } => {
                // M41: `Engine::close_tab` closes the tab AND
                // drops its runtime, listeners, timers and DOM
                // registry — a background timer on the closed
                // tab must not fire again.
                let closed = engine.close_tab(target_id);
                if closed {
                    errors_delivered.retain(|(id, _, _), _| *id != target_id);
                    console_delivered.retain(|(id, _, _), _| *id != target_id);
                    let _ = events.send(TargetEvent::Destroyed { target_id });
                }
                let _ = reply.send(closed);
            }
            EngineCommand::Navigate {
                target_id,
                url,
                consumer,
                reply,
            } => {
                let out = navigate_on_tab(
                    &mut engine,
                    &events,
                    &interception_enabled,
                    &mut errors_delivered,
                    &mut console_delivered,
                    consumer,
                    target_id,
                    &url,
                );
                if out.is_err() {
                    let _ = events.send(TargetEvent::NavigationFailed {
                        target_id,
                        browser_context_id: browser_context_id_for(&engine, target_id),
                        url: url.clone(),
                    });
                }
                let _ = reply.send(out);
            }
            EngineCommand::Reload {
                target_id,
                consumer,
                reply,
            } => {
                // M52: reload is a REPLACE, never a push — the
                // old arm re-navigated to the tab's URL with
                // push, so a reload after a back silently
                // truncated the forward stack (Gate 1 step 8).
                // `reload_with_loader` keeps the re-fetch for
                // `http(s)` and re-runs the stored HTML for
                // local schemes, through the same
                // `navigate_on_tab_with` hook + lifecycle shape
                // as every other navigation.
                let out = if engine
                    .browser()
                    .tabs()
                    .iter()
                    .any(|t| t.id == target_id)
                {
                    navigate_on_tab_with(
                        &mut engine,
                        &events,
                        &interception_enabled,
                        &mut errors_delivered,
                        &mut console_delivered,
                        consumer,
                        target_id,
                        |engine, loader_id| engine.reload_with_loader(loader_id),
                    )
                } else {
                    Err(format!("no such target: {target_id}"))
                };
                let _ = reply.send(out);
            }
            EngineCommand::SetDocumentContent {
                target_id,
                html,
                consumer,
                reply,
            } => {
                // M161: same shape as `Reload` — the engine
                // method replaces the document (same URL, no
                // history push) through `navigate_on_tab_with`,
                // so the caller gets the new loader id + the
                // console/script-error delta.
                let out = if engine
                    .browser()
                    .tabs()
                    .iter()
                    .any(|t| t.id == target_id)
                {
                    navigate_on_tab_with(
                        &mut engine,
                        &events,
                        &interception_enabled,
                        &mut errors_delivered,
                        &mut console_delivered,
                        consumer,
                        target_id,
                        |engine, loader_id| {
                            engine.set_document_content_with_loader(&html, loader_id)
                        },
                    )
                } else {
                    Err(format!("no such target: {target_id}"))
                };
                let _ = reply.send(out);
            }
            EngineCommand::NavigateToHistoryEntry {
                target_id,
                entry_id,
                consumer,
                reply,
            } => {
                let out = navigate_history_on_tab(
                    &mut engine,
                    &events,
                    &interception_enabled,
                    &mut errors_delivered,
                    &mut console_delivered,
                    consumer,
                    target_id,
                    entry_id,
                );
                let _ = reply.send(out);
            }
            EngineCommand::GetNavigationHistory { target_id, reply } => {
                let _ = reply.send(engine.navigation_history(target_id));
            }
            EngineCommand::Evaluate {
                target_id,
                expression,
                sandbox,
                await_promise,
                await_wait,
                consumer,
                reply,
            } => {
                // M68: a navigation drained from this evaluate
                // (form submit, `history` traversal) needs the
                // interception hook installed, or it fetches
                // with no hook at all — no interception, no auth
                // retry. Cleared the moment the call returns.
                install_interception_hook(&mut engine, &events, &interception_enabled, target_id);
                let live_hooked =
                    install_network_live_hook(&mut engine, &events, &interception_enabled, target_id);
                let out = evaluate_on_tab(&mut engine, &mut errors_delivered, &mut console_delivered, consumer, target_id, &expression, await_promise, await_wait, sandbox.as_deref());
                engine.set_interception_hook(None);
                engine.set_navigation_hook(None);
                // M57: a navigation during the evaluate (JS
                // `history` traversal) needs the lifecycle burst,
                // or the driver keeps a pending document and reads
                // the title as `Loading <url>`. `init` before the
                // network drain (request before commit), the rest
                // after it — the Chrome order.
                // M68: when the live hook already streamed
                // `NavigationStarted`, do not send it again here.
                if let Some((url, loader_id)) = &out.navigated {
                    if !live_hooked {
                        broadcast_navigation_started(&events, target_id, url, loader_id, &browser_context_id_for(&engine, target_id));
                    }
                }
                // M39: the evaluation may have fetched — broadcast
                // its network events before replying.
                broadcast_network_events(&mut engine, &events, target_id);
                // M98: the commit — after the network drain
                // (request before commit), before the burst
                // (commit before DCL). Skipped when the live
                // hook already streamed it.
                if let Some((url, loader_id)) = &out.navigated {
                    if !live_hooked {
                        broadcast_navigation_committed(&events, target_id, url, loader_id, &browser_context_id_for(&engine, target_id));
                    }
                }
                if let Some((url, loader_id)) = &out.navigated {
                    broadcast_navigation_burst(&engine, &events, target_id, url, loader_id);
                }
                // M57: a pushState/replaceState inside the call
                // changed the URL without a navigation — tell the
                // drivers, or `page.url()` goes stale (see the
                // `NavigatedWithinDocument` variant's doc). A full
                // navigation and a same-document change cannot
                // co-occur in one call's detection (the loader
                // check above excludes it), so no ordering
                // question arises here.
                if let Some(url) = &out.same_document_url {
                    let _ = events.send(TargetEvent::NavigatedWithinDocument {
                        target_id,
                        url: url.clone(),
                        browser_context_id: browser_context_id_for(&engine, target_id),
                    });
                }
                let _ = reply.send(out);
            }
            EngineCommand::CallFunctionOn {
                target_id,
                function_declaration,
                this,
                args,
                sandbox,
                await_promise,
                await_wait,
                consumer,
                reply,
            } => {
                // M68: same hook as Evaluate — a called function
                // can submit a form or traverse history too.
                install_interception_hook(&mut engine, &events, &interception_enabled, target_id);
                let live_hooked =
                    install_network_live_hook(&mut engine, &events, &interception_enabled, target_id);
                let out = call_function_on_tab(
                    &mut engine,
                    &mut errors_delivered,
                    &mut console_delivered,
                    consumer,
                    target_id,
                    &function_declaration,
                    this,
                    &args,
                    await_promise,
                    await_wait,
                    sandbox.as_deref(),
                );
                engine.set_interception_hook(None);
                engine.set_navigation_hook(None);
                // M57: same burst as Evaluate — a called function
                // can call `history.back()` too.
                // M68: skip the duplicate `NavigationStarted`
                // when the live hook already streamed it.
                if let Some((url, loader_id)) = &out.navigated {
                    if !live_hooked {
                        broadcast_navigation_started(&events, target_id, url, loader_id, &browser_context_id_for(&engine, target_id));
                    }
                }
                // M39: same drain as Evaluate — a called function
                // may have fetched.
                broadcast_network_events(&mut engine, &events, target_id);
                // M98: the commit — after the network drain,
                // before the burst. Skipped when the live hook
                // already streamed it.
                if let Some((url, loader_id)) = &out.navigated {
                    if !live_hooked {
                        broadcast_navigation_committed(&events, target_id, url, loader_id, &browser_context_id_for(&engine, target_id));
                    }
                }
                if let Some((url, loader_id)) = &out.navigated {
                    broadcast_navigation_burst(&engine, &events, target_id, url, loader_id);
                }
                // M57: a pushState/replaceState inside the call
                // changed the URL without a navigation — tell the
                // drivers, or `page.url()` goes stale (see the
                // `NavigatedWithinDocument` variant's doc). A full
                // navigation and a same-document change cannot
                // co-occur in one call's detection (the loader
                // check above excludes it), so no ordering
                // question arises here.
                if let Some(url) = &out.same_document_url {
                    let _ = events.send(TargetEvent::NavigatedWithinDocument {
                        target_id,
                        url: url.clone(),
                        browser_context_id: browser_context_id_for(&engine, target_id),
                    });
                }
                let _ = reply.send(out);
            }
            // M120: worker evaluate / callFunctionOn — the
            // worker analogues of the arms above, without the
            // navigation burst (a worker cannot navigate, so
            // `navigated` is always `None`) and without the
            // interception hooks (a worker cannot fetch or
            // submit). Worker lifecycle / errors / console are
            // broadcast by the post-command
            // `broadcast_worker_events` below.
            EngineCommand::EvaluateWorker {
                target_id,
                worker_id,
                expression,
                await_promise,
                await_wait,
                reply,
            } => {
                let out = evaluate_on_worker(
                    &mut engine,
                    &mut worker_errors_delivered,
                    &mut worker_console_delivered,
                    target_id,
                    worker_id,
                    &expression,
                    await_promise,
                    await_wait,
                );
                let _ = reply.send(out);
            }
            EngineCommand::CallFunctionOnWorker {
                target_id,
                worker_id,
                function_declaration,
                this,
                args,
                await_promise,
                await_wait,
                reply,
            } => {
                let out = call_function_on_worker(
                    &mut engine,
                    &mut worker_errors_delivered,
                    &mut worker_console_delivered,
                    target_id,
                    worker_id,
                    &function_declaration,
                    this,
                    &args,
                    await_promise,
                    await_wait,
                );
                let _ = reply.send(out);
            }
            // BiDi `browsingContext.locateNodes` (M53): the
            // engine method switches to the tab itself; the
            // locate never fetches, so no network drain.
            EngineCommand::BidiLocateNodes {
                target_id,
                locator,
                max_node_count,
                max_dom_depth,
                start_nodes,
                reply,
            } => {
                let out = engine.bidi_locate_nodes(
                    target_id,
                    locator,
                    max_node_count,
                    max_dom_depth,
                    start_nodes,
                );
                let _ = reply.send(out);
            }
            // BiDi `script.disown` (M53): mapping-only release
            // on the engine thread.
            EngineCommand::BidiDisown {
                target_id,
                handles,
                sandbox,
                reply,
            } => {
                let out = engine.bidi_disown_in_realm(target_id, handles, sandbox.as_deref());
                let _ = reply.send(out);
            }
            // BiDi `script.disown` in a worker realm (M120):
            // the worker analogue of the arm above.
            EngineCommand::BidiDisownWorker {
                target_id,
                worker_id,
                handles,
                reply,
            } => {
                let out = engine.bidi_disown_in_worker(target_id, worker_id, handles);
                let _ = reply.send(out);
            }
            // BiDi Tier 2 (M53): the node shape for a result
            // object — read-only, no network drain.
            EngineCommand::BidiNodeForObject {
                target_id,
                object_id,
                sandbox,
                reply,
            } => {
                let out = engine.bidi_node_for_object_in_realm(target_id, object_id, sandbox.as_deref());
                let _ = reply.send(out);
            }
            EngineCommand::SerializeObject {
                target_id,
                id,
                max_depth,
                sandbox,
                reply,
            } => {
                let out = serialize_object_tab(&mut engine, target_id, id, max_depth, sandbox.as_deref());
                let _ = reply.send(out);
            }
            EngineCommand::SerializeObjectWorker {
                target_id,
                worker_id,
                id,
                max_depth,
                reply,
            } => {
                let out = serialize_object_worker_tab(&mut engine, target_id, worker_id, id, max_depth);
                let _ = reply.send(out);
            }
            // M179: child-frame arms — the frame analogues of
            // the worker arms above.
            EngineCommand::EvaluateFrame {
                frame_id,
                world,
                expression,
                await_promise,
                await_wait,
                reply,
            } => {
                let out = evaluate_on_frame(
                    &mut engine,
                    &mut frame_errors_delivered,
                    &mut frame_console_delivered,
                    frame_id,
                    world.as_deref(),
                    &expression,
                    await_promise,
                    await_wait,
                );
                let _ = reply.send(out);
            }
            EngineCommand::CallFunctionOnFrame {
                frame_id,
                world,
                function_declaration,
                this,
                args,
                await_promise,
                await_wait,
                reply,
            } => {
                let out = call_function_on_frame(
                    &mut engine,
                    &mut frame_errors_delivered,
                    &mut frame_console_delivered,
                    frame_id,
                    world.as_deref(),
                    &function_declaration,
                    this,
                    &args,
                    await_promise,
                    await_wait,
                );
                let _ = reply.send(out);
            }
            EngineCommand::BidiLocateNodesFrame {
                frame_id,
                locator,
                max_node_count,
                max_dom_depth,
                start_nodes,
                reply,
            } => {
                let out = engine.bidi_locate_nodes_in_frame(
                    frame_id,
                    locator,
                    max_node_count,
                    max_dom_depth,
                    start_nodes,
                );
                let _ = reply.send(out);
            }
            EngineCommand::BidiDisownFrame {
                frame_id,
                handles,
                reply,
            } => {
                let out = engine.bidi_disown_in_frame(frame_id, handles);
                let _ = reply.send(out);
            }
            EngineCommand::BidiNodeForObjectFrame {
                frame_id,
                object_id,
                reply,
            } => {
                let out = engine.bidi_node_for_object_in_frame(frame_id, object_id);
                let _ = reply.send(out);
            }
            EngineCommand::SerializeObjectFrame {
                frame_id,
                world,
                id,
                max_depth,
                reply,
            } => {
                let out =
                    engine.serialize_object_in_frame(frame_id, world.as_deref(), id, max_depth);
                let _ = reply.send(out);
            }
            EngineCommand::GetFrames { target_id, reply } => {
                let _ = reply.send(engine.list_frames(target_id));
            }
            EngineCommand::EnsureWorld {
                target_id,
                name,
                reply,
            } => {
                let out = if engine.browser_mut().switch_to_tab(target_id) {
                    engine
                        .ensure_sandbox_runtime(target_id, &name)
                        .map_err(|e| e.message)
                } else {
                    Err(format!("no such target: {target_id}"))
                };
                let _ = reply.send(out);
            }
            EngineCommand::EnsureFrameWorld {
                frame_id,
                name,
                reply,
            } => {
                let out = engine
                    .ensure_frame_world(frame_id, &name)
                    .map_err(|e| e.message);
                let _ = reply.send(out);
            }
            EngineCommand::PerformanceMetrics { target_id, reply } => {
                let _ = reply.send(engine.performance_metrics(target_id));
            }
            EngineCommand::PerformanceMetricsActive { reply } => {
                let _ = reply.send(engine.performance_metrics_active());
            }
            EngineCommand::ResolveFrame { frame_id, reply } => {
                let _ = reply.send(engine.frame_tab(frame_id));
            }
            EngineCommand::NavigateFrame {
                frame_id,
                url,
                reply,
            } => {
                let out = match engine.frame_tab(frame_id) {
                    Some(tab_id) => {
                        let _ = engine.browser_mut().switch_to_tab(tab_id);
                        engine
                            .navigate_frame(tab_id, frame_id, &url)
                            .ok_or_else(|| format!("no such frame: {frame_id}"))
                    }
                    None => Err(format!("no such frame: {frame_id}")),
                };
                let _ = reply.send(out);
            }
            EngineCommand::ObjectSubtypeFrame {
                frame_id,
                world,
                id,
                reply,
            } => {
                let _ = reply.send(
                    engine.object_is_node_in_frame(frame_id, world.as_deref(), id),
                );
            }
            EngineCommand::GetPropertiesFrame {
                frame_id,
                world,
                id,
                own_only,
                reply,
            } => {
                let out = engine
                    .object_properties_in_frame(frame_id, world.as_deref(), id, own_only)
                    .map_err(|e| e.message);
                let _ = reply.send(out);
            }
            EngineCommand::ReleaseObjectFrame {
                frame_id,
                world,
                id,
                reply,
            } => {
                let _ = engine.release_object_in_frame(frame_id, world.as_deref(), id);
                let _ = reply.send(());
            }
            EngineCommand::Screenshot {
                target_id,
                clip,
                reply,
            } => {
                let out = if engine.browser_mut().switch_to_tab(target_id) {
                    // Current viewport: no Emulation domain in M21,
                    // so the screenshot is the engine's viewport
                    // (800x600 by default — puppeteer's default too).
                    let vp = engine.viewport();
                    match clip {
                        Some(clip) => engine.composite_png_clipped(vp.width, vp.height, clip),
                        None => Ok(engine.composite_png(vp.width, vp.height)),
                    }
                } else {
                    Err(format!("no such target: {target_id}"))
                };
                let _ = reply.send(out);
            }
            EngineCommand::ScreencastFrame {
                target_id,
                max_width,
                max_height,
                reply,
            } => {
                let out = if engine.browser_mut().switch_to_tab(target_id) {
                    let m = engine.layout_metrics();
                    Ok(engine.screencast_png(max_width, max_height).map(
                        |(png, w, h)| {
                            (png, w, h, m.scroll.x, m.scroll.y, m.viewport.width, m.viewport.height)
                        },
                    ))
                } else {
                    Err(format!("no such target: {target_id}"))
                };
                let _ = reply.send(out);
            }
            EngineCommand::LayoutMetrics { target_id, reply } => {
                let out = if engine.browser_mut().switch_to_tab(target_id) {
                    Ok(engine.layout_metrics())
                } else {
                    Err(format!("no such target: {target_id}"))
                };
                let _ = reply.send(out);
            }
            EngineCommand::GetResponseBody {
                target_id,
                request_id,
                reply,
            } => {
                let out = if engine.browser_mut().switch_to_tab(target_id) {
                    Some(engine.get_response_body(&request_id))
                } else {
                    None
                };
                let _ = reply.send(out);
            }
            EngineCommand::GetRequestBody {
                target_id,
                request_id,
                reply,
            } => {
                let out = if engine.browser_mut().switch_to_tab(target_id) {
                    Some(engine.get_request_body(&request_id))
                } else {
                    None
                };
                let _ = reply.send(out);
            }
            EngineCommand::SetCacheDisabled {
                target_id,
                disabled,
                reply,
            } => {
                // M50: no target validation here — the server
                // validated the session; an unknown tab is a
                // harmless no-op in the engine (the flag is
                // per-tab, keyed by id).
                engine.set_cache_disabled_for_tab(target_id, disabled);
                let _ = reply.send(());
            }
            EngineCommand::IsCacheDisabled { target_id, reply } => {
                // M62: read-only — the BiDi cache test asserts
                // the flag flips through the actor.
                let _ = reply.send(engine.is_cache_disabled_for_tab(target_id));
            }
            EngineCommand::SetBypassCsp {
                target_id,
                bypass,
                reply,
            } => {
                engine.set_bypass_csp_for_tab(target_id, bypass);
                let _ = reply.send(());
            }
            EngineCommand::PrintPdf {
                target_id,
                page_w_cm,
                page_h_cm,
                margin_cm,
                scale,
                reply,
            } => {
                let out = if engine.browser_mut().switch_to_tab(target_id) {
                    Ok(engine.print_pdf(page_w_cm, page_h_cm, margin_cm, scale))
                } else {
                    Err(format!("no such target: {target_id}"))
                };
                let _ = reply.send(out);
            }
            EngineCommand::SetOffline { target_id, offline, reply } => {
                engine.set_offline_for_tab(target_id, offline);
                let _ = reply.send(());
            }
            EngineCommand::ClearBrowserCache { target_id, reply } => {
                engine.clear_cache_for_tab(target_id);
                let _ = reply.send(());
            }
            EngineCommand::DomGetDocument {
                target_id,
                depth,
                reply,
            } => {
                let out = if engine.browser_mut().switch_to_tab(target_id) {
                    engine.dom_get_document(depth)
                } else {
                    Err(format!("no such target: {target_id}"))
                };
                let _ = reply.send(out);
            }
            EngineCommand::DomRequestNode {
                target_id,
                frame_id,
                world,
                object_id,
                reply,
            } => {
                let out = if engine.browser_mut().switch_to_tab(target_id) {
                    engine.dom_request_node(frame_id, world.as_deref(), object_id)
                } else {
                    Err(format!("no such target: {target_id}"))
                };
                let _ = reply.send(out);
            }
            EngineCommand::DomGetFrameOwner {
                target_id,
                frame_id,
                reply,
            } => {
                let out = if engine.browser_mut().switch_to_tab(target_id) {
                    engine.dom_get_frame_owner(frame_id)
                } else {
                    Err(format!("no such target: {target_id}"))
                };
                let _ = reply.send(out);
            }
            EngineCommand::DomDescribeNode {
                target_id,
                frame_id,
                world,
                node_id,
                backend_node_id,
                object_id,
                depth,
                reply,
            } => {
                let out = if engine.browser_mut().switch_to_tab(target_id) {
                    engine.dom_describe_node(frame_id, world.as_deref(), node_id, backend_node_id, object_id, depth)
                } else {
                    Err(format!("no such target: {target_id}"))
                };
                let _ = reply.send(out);
            }
            EngineCommand::DomResolveNode {
                target_id,
                frame_id,
                world,
                node_id,
                backend_node_id,
                object_id,
                reply,
            } => {
                let out = if engine.browser_mut().switch_to_tab(target_id) {
                    engine.dom_resolve_node(frame_id, world.as_deref(), node_id, backend_node_id, object_id)
                } else {
                    Err(format!("no such target: {target_id}"))
                };
                let _ = reply.send(out);
            }
            EngineCommand::AxGetPartialTree {
                target_id,
                frame_id,
                world,
                node_id,
                backend_node_id,
                object_id,
                fetch_relatives,
                reply,
            } => {
                let out = if engine.browser_mut().switch_to_tab(target_id) {
                    engine.ax_get_partial_tree(frame_id, world.as_deref(), node_id, backend_node_id, object_id, fetch_relatives)
                } else {
                    Err(format!("no such target: {target_id}"))
                };
                let _ = reply.send(out);
            }
            EngineCommand::AxGetFullTree {
                target_id,
                depth,
                reply,
            } => {
                let out = if engine.browser_mut().switch_to_tab(target_id) {
                    engine.ax_get_full_tree(depth)
                } else {
                    Err(format!("no such target: {target_id}"))
                };
                let _ = reply.send(out);
            }
            EngineCommand::AxGetRootNode { target_id, reply } => {
                let out = if engine.browser_mut().switch_to_tab(target_id) {
                    engine.ax_get_root_node()
                } else {
                    Err(format!("no such target: {target_id}"))
                };
                let _ = reply.send(out);
            }
            EngineCommand::AxGetNodeAndAncestors {
                target_id,
                frame_id,
                world,
                node_id,
                backend_node_id,
                object_id,
                reply,
            } => {
                let out = if engine.browser_mut().switch_to_tab(target_id) {
                    engine.ax_get_node_and_ancestors(frame_id, world.as_deref(), node_id, backend_node_id, object_id)
                } else {
                    Err(format!("no such target: {target_id}"))
                };
                let _ = reply.send(out);
            }
            EngineCommand::AxGetChildNodes {
                target_id,
                ax_node_id,
                reply,
            } => {
                let out = if engine.browser_mut().switch_to_tab(target_id) {
                    engine.ax_get_child_nodes(&ax_node_id)
                } else {
                    Err(format!("no such target: {target_id}"))
                };
                let _ = reply.send(out);
            }
            EngineCommand::AxQueryTree {
                target_id,
                frame_id,
                world,
                node_id,
                backend_node_id,
                object_id,
                accessible_name,
                role,
                reply,
            } => {
                let out = if engine.browser_mut().switch_to_tab(target_id) {
                    engine.ax_query_tree(frame_id, world.as_deref(), node_id, backend_node_id, object_id, accessible_name, role)
                } else {
                    Err(format!("no such target: {target_id}"))
                };
                let _ = reply.send(out);
            }
            EngineCommand::AxMutationCount { target_id, reply } => {
                let out = engine.ax_mutation_count(target_id);
                let _ = reply.send(out);
            }
            EngineCommand::DomGetContentQuads {
                target_id,
                frame_id,
                world,
                node_id,
                backend_node_id,
                object_id,
                reply,
            } => {
                let out = if engine.browser_mut().switch_to_tab(target_id) {
                    engine.dom_get_content_quads(frame_id, world.as_deref(), node_id, backend_node_id, object_id)
                } else {
                    Err(format!("no such target: {target_id}"))
                };
                let _ = reply.send(out);
            }
            EngineCommand::DomGetBoxModel {
                target_id,
                frame_id,
                world,
                node_id,
                backend_node_id,
                object_id,
                reply,
            } => {
                let out = if engine.browser_mut().switch_to_tab(target_id) {
                    engine.dom_get_box_model(frame_id, world.as_deref(), node_id, backend_node_id, object_id)
                } else {
                    Err(format!("no such target: {target_id}"))
                };
                let _ = reply.send(out);
            }
            EngineCommand::DomScrollIntoView {
                target_id,
                frame_id,
                world,
                node_id,
                backend_node_id,
                object_id,
                reply,
            } => {
                let out = if engine.browser_mut().switch_to_tab(target_id) {
                    engine.dom_scroll_into_view(frame_id, world.as_deref(), node_id, backend_node_id, object_id)
                } else {
                    Err(format!("no such target: {target_id}"))
                };
                let _ = reply.send(out);
            }
            EngineCommand::DomSetFileInputFiles {
                target_id,
                frame_id,
                world,
                node_id,
                backend_node_id,
                object_id,
                files,
                reply,
            } => {
                let out = if engine.browser_mut().switch_to_tab(target_id) {
                    engine.dom_set_file_input_files(
                        frame_id,
                        world.as_deref(),
                        node_id,
                        backend_node_id,
                        object_id,
                        files,
                    )
                } else {
                    Err(format!("no such target: {target_id}"))
                };
                let _ = reply.send(out);
            }
            EngineCommand::BidiSetFiles {
                target_id,
                shared_id,
                files,
                reply,
            } => {
                // M214: context may be a child frame id
                // (file chooser accept from an iframe).
                let tab_id = engine.frame_tab(target_id).unwrap_or(target_id);
                let out = if engine.browser_mut().switch_to_tab(tab_id) {
                    engine.bidi_set_files(&shared_id, files)
                } else {
                    Err(("no such browsing context", format!("no such target: {target_id}")))
                };
                let _ = reply.send(out);
            }
            EngineCommand::DispatchMouseEvent {
                target_id,
                kind,
                x,
                y,
                button,
                buttons,
                click_count,
                modifiers,
                reply,
            } => {
                // M184: target may be a child frame id (BiDi
                // input on a child context): switch to its tab
                // and dispatch frame-local.
                let frame = engine.frame_tab(target_id).map(|_| target_id);
                let tab_id = engine.frame_tab(target_id).unwrap_or(target_id);
                if engine.browser_mut().switch_to_tab(tab_id) {
                    // M66: the M57 evaluate pattern — a click can
                    // submit a form (or a click handler can call
                    // `history.back()`), and the navigation it
                    // triggers through the deferred drain needs
                    // the lifecycle burst, or the driver keeps a
                    // pending document and `page.url()` goes stale.
                    let loader_before = engine.current_loader_id().to_string();
                    let url_before = engine.browser().active_tab().url.clone();
                    // M68: same hook as Evaluate — the click's
                    // navigation must be interceptable too.
                    install_interception_hook(
                        &mut engine,
                        &events,
                        &interception_enabled,
                        target_id,
                    );
                    let live_hooked = install_network_live_hook(
                        &mut engine,
                        &events,
                        &interception_enabled,
                        target_id,
                    );
                    engine.dispatch_mouse_event_in_frame(frame, kind, x, y, button, buttons, click_count, modifiers);
                    engine.set_interception_hook(None);
                    engine.set_navigation_hook(None);
                    if let Some((url, loader_id)) =
                        navigation_during_call(&engine, &loader_before)
                    {
                        // M68: skip the duplicate
                        // `NavigationStarted` when the live hook
                        // already streamed it.
                        if !live_hooked {
                            broadcast_navigation_started(&events, target_id, &url, &loader_id, &browser_context_id_for(&engine, target_id));
                        }
                        broadcast_network_events(&mut engine, &events, target_id);
                        // M98: the commit — after the network
                        // drain (request before commit), before
                        // the burst (commit before DCL).
                        // Skipped when the live hook already
                        // streamed it.
                        if !live_hooked {
                            broadcast_navigation_committed(&events, target_id, &url, &loader_id, &browser_context_id_for(&engine, target_id));
                        }
                        broadcast_navigation_burst(&engine, &events, target_id, &url, &loader_id);
                    } else if let Some(url) =
                        same_document_url_during_call(&engine, &loader_before, &url_before)
                    {
                        let _ = events.send(TargetEvent::NavigatedWithinDocument {
                            target_id,
                            url,
                            browser_context_id: browser_context_id_for(&engine, target_id),
                        });
                    }
                }
                let _ = reply.send(());
            }
            EngineCommand::WheelScroll {
                target_id,
                x,
                y,
                delta_x,
                delta_y,
                reply,
            } => {
                if engine.browser_mut().switch_to_tab(target_id) {
                    engine.wheel_scroll(x, y, delta_x, delta_y);
                }
                let _ = reply.send(());
            }
            EngineCommand::DispatchTouchEvent {
                target_id,
                kind,
                points,
                reply,
            } => {
                if engine.browser_mut().switch_to_tab(target_id) {
                    // M66: same as DispatchMouseEvent — the
                    // compatibility mouse sequence of a tap can
                    // submit a form.
                    let loader_before = engine.current_loader_id().to_string();
                    let url_before = engine.browser().active_tab().url.clone();
                    // M68: same hook as Evaluate.
                    install_interception_hook(
                        &mut engine,
                        &events,
                        &interception_enabled,
                        target_id,
                    );
                    let live_hooked = install_network_live_hook(
                        &mut engine,
                        &events,
                        &interception_enabled,
                        target_id,
                    );
                    engine.dispatch_touch_event(kind, &points);
                    engine.set_interception_hook(None);
                    engine.set_navigation_hook(None);
                    if let Some((url, loader_id)) =
                        navigation_during_call(&engine, &loader_before)
                    {
                        // M68: skip the duplicate
                        // `NavigationStarted` when the live hook
                        // already streamed it.
                        if !live_hooked {
                            broadcast_navigation_started(&events, target_id, &url, &loader_id, &browser_context_id_for(&engine, target_id));
                        }
                        broadcast_network_events(&mut engine, &events, target_id);
                        // M98: the commit — after the network
                        // drain (request before commit), before
                        // the burst (commit before DCL).
                        // Skipped when the live hook already
                        // streamed it.
                        if !live_hooked {
                            broadcast_navigation_committed(&events, target_id, &url, &loader_id, &browser_context_id_for(&engine, target_id));
                        }
                        broadcast_navigation_burst(&engine, &events, target_id, &url, &loader_id);
                    } else if let Some(url) =
                        same_document_url_during_call(&engine, &loader_before, &url_before)
                    {
                        let _ = events.send(TargetEvent::NavigatedWithinDocument {
                            target_id,
                            url,
                            browser_context_id: browser_context_id_for(&engine, target_id),
                        });
                    }
                }
                let _ = reply.send(());
            }
            EngineCommand::SetTouchEmulation {
                target_id,
                enabled,
                max_touch_points,
                reply,
            } => {
                // M41: per tab — the emulation lands on this
                // target's `TabJs` only, never on the active tab
                // when the session belongs to another target.
                engine.set_touch_emulation_for(target_id, enabled, max_touch_points);
                let _ = reply.send(());
            }
            EngineCommand::SetTimezoneOverride {
                target_id,
                timezone,
                reply,
            } => {
                // M147: per tab — the override lands on this
                // target's `TabJs` only.
                engine.set_timezone_override_for(target_id, timezone);
                let _ = reply.send(());
            }
            EngineCommand::DispatchKeyEvent {
                target_id,
                kind,
                key,
                code,
                text,
                vk_code,
                location,
                modifiers,
                reply,
            } => {
                let frame = engine.frame_tab(target_id).map(|_| target_id);
                let tab_id = engine.frame_tab(target_id).unwrap_or(target_id);
                if engine.browser_mut().switch_to_tab(tab_id) {
                    // M66: same as DispatchMouseEvent — Enter in a
                    // single-line input submits a form.
                    let loader_before = engine.current_loader_id().to_string();
                    let url_before = engine.browser().active_tab().url.clone();
                    // M68: same hook as Evaluate.
                    install_interception_hook(
                        &mut engine,
                        &events,
                        &interception_enabled,
                        target_id,
                    );
                    let live_hooked = install_network_live_hook(
                        &mut engine,
                        &events,
                        &interception_enabled,
                        target_id,
                    );
                    engine.dispatch_key_event_in_frame(
                        frame, kind, &key, &code, &text, vk_code, location, modifiers,
                    );
                    engine.set_interception_hook(None);
                    engine.set_navigation_hook(None);
                    if let Some((url, loader_id)) =
                        navigation_during_call(&engine, &loader_before)
                    {
                        // M68: skip the duplicate
                        // `NavigationStarted` when the live hook
                        // already streamed it.
                        if !live_hooked {
                            broadcast_navigation_started(&events, target_id, &url, &loader_id, &browser_context_id_for(&engine, target_id));
                        }
                        broadcast_network_events(&mut engine, &events, target_id);
                        // M98: the commit — after the network
                        // drain (request before commit), before
                        // the burst (commit before DCL).
                        // Skipped when the live hook already
                        // streamed it.
                        if !live_hooked {
                            broadcast_navigation_committed(&events, target_id, &url, &loader_id, &browser_context_id_for(&engine, target_id));
                        }
                        broadcast_navigation_burst(&engine, &events, target_id, &url, &loader_id);
                    } else if let Some(url) =
                        same_document_url_during_call(&engine, &loader_before, &url_before)
                    {
                        let _ = events.send(TargetEvent::NavigatedWithinDocument {
                            target_id,
                            url,
                            browser_context_id: browser_context_id_for(&engine, target_id),
                        });
                    }
                }
                let _ = reply.send(());
            }
            EngineCommand::InsertText {
                target_id,
                text,
                reply,
            } => {
                let frame = engine.frame_tab(target_id).map(|_| target_id);
                let tab_id = engine.frame_tab(target_id).unwrap_or(target_id);
                let inserted = if engine.browser_mut().switch_to_tab(tab_id) {
                    engine.insert_text_in_frame(frame, &text)
                } else {
                    false
                };
                let _ = reply.send(inserted);
            }
            EngineCommand::ObjectSubtype {
                target_id,
                world,
                id,
                reply,
            } => {
                let out = if engine.browser_mut().switch_to_tab(target_id) {
                    engine.object_is_node_in_realm(world.as_deref(), id)
                } else {
                    false
                };
                let _ = reply.send(out);
            }
            EngineCommand::GetProperties {
                target_id,
                world,
                id,
                own_only,
                reply,
            } => {
                let out = if engine.browser_mut().switch_to_tab(target_id) {
                    engine.object_properties_in_realm(world.as_deref(), id, own_only)
                } else {
                    Err(format!("no such target: {target_id}"))
                };
                let _ = reply.send(out);
            }
            EngineCommand::ReleaseObject {
                target_id,
                world,
                id,
                reply,
            } => {
                if engine.browser_mut().switch_to_tab(target_id) {
                    engine.release_object_in_realm(world.as_deref(), id);
                }
                let _ = reply.send(());
            }
            EngineCommand::AddInitScript {
                source,
                contexts,
                user_contexts,
                from_bidi,
                sandbox,
                owner,
                channel,
                reply,
            } => {
                let _ = reply.send(engine.add_init_script_channel(
                    source,
                    contexts,
                    user_contexts,
                    from_bidi,
                    sandbox,
                    owner,
                    channel,
                ));
            }
            EngineCommand::RemoveInitScript {
                identifier,
                reply,
            } => {
                let _ = reply.send(engine.remove_init_script(&identifier));
            }
            EngineCommand::RemoveInitScriptOwned {
                identifier,
                owner,
                reply,
            } => {
                let _ = reply.send(engine.remove_init_script_for_owner(&identifier, &owner));
            }
            EngineCommand::RemoveInitScriptsOfSession {
                session_id,
                reply,
            } => {
                let _ = reply.send(engine.remove_init_scripts_of_session(&session_id));
            }
            EngineCommand::ClaimTabForSession {
                tab_id,
                session_id,
                reply,
            } => {
                engine.claim_tab_for_session(tab_id, &session_id);
                let _ = reply.send(());
            }
            EngineCommand::Resize {
                width,
                height,
                reply,
            } => {
                engine.resize(width, height);
                let _ = reply.send(());
            }
            EngineCommand::SetDevicePixelRatio { dpr, reply } => {
                engine.set_device_pixel_ratio(dpr);
                let _ = reply.send(());
            }
            EngineCommand::SetColorScheme { scheme, reply } => {
                engine.set_color_scheme(scheme);
                let _ = reply.send(());
            }
            EngineCommand::SetReducedMotion {
                preference,
                reply,
            } => {
                engine.set_reduced_motion(preference);
                let _ = reply.send(());
            }
            EngineCommand::BringToFront { target_id, reply } => {
                let switched = engine.browser_mut().switch_to_tab(target_id);
                if switched {
                    engine.browser_mut().set_foreground_tab(target_id);
                    engine.sync_visibility();
                }
                let _ = reply.send(switched);
            }
            EngineCommand::Ping { reply } => {
                let _ = reply.send(thread::current().id());
            }
            }
            // M120: drain worker lifecycle / error / console
            // events after EVERY command — a worker created by
            // this command (its `Created` event), a worker
            // that threw at load (its errors), a worker
            // `postMessage` that arrived during the command
            // all surface here, even when the command itself
            // was not a worker command.
            broadcast_worker_events(
                &mut engine,
                &events,
                &mut worker_errors_delivered,
                &mut worker_console_delivered,
            );
            // M179: frame lifecycle / error / console drain,
            // same points as the worker drain.
            broadcast_frame_events(
                &mut engine,
                &events,
                &mut frame_errors_delivered,
                &mut frame_console_delivered,
            );
            broadcast_automation_events(&mut engine, &events);
            },
            Err(RecvTimeoutError::Timeout) => {
                // No command arrived within TICK_INTERVAL: fire due
                // JS timers (M32). This is what makes setTimeout /
                // setInterval callbacks run while a client waits
                // (e.g. Playwright's waitForSelector polling for an
                // element a timer adds). M41: EVERY live runtime
                // ticks — a background tab's timer keeps firing
                // while another tab is active; a long-running
                // script still blocks ticks (the engine is
                // synchronous, Boa has no preemption) — timers
                // that fall due during a long evaluate fire
                // after it returns.
                let _ = engine.tick_js(Instant::now());
                // M39: a timer callback may have fetched (a
                // `fetch()` in a `setTimeout`) — broadcast its
                // network events now, instead of leaving them
                // for the next command's drain. M41: per tab —
                // collect the tab ids first (the broadcast
                // borrows the engine mutably), then drain each
                // tab's pending events under its own id.
                let tab_ids: Vec<u64> = engine
                    .browser()
                    .tabs()
                    .iter()
                    .map(|t| t.id)
                    .collect();
                for id in tab_ids {
                    broadcast_network_events(&mut engine, &events, id);
                }
                // M120: a timer callback may have created a
                // worker, killed one, or made one throw — drain
                // the worker events now, like the network drain
                // above, instead of leaving them for the next
                // command.
                broadcast_worker_events(
                    &mut engine,
                    &events,
                    &mut worker_errors_delivered,
                    &mut worker_console_delivered,
                );
                broadcast_frame_events(
                    &mut engine,
                    &events,
                    &mut frame_errors_delivered,
                    &mut frame_console_delivered,
                );
                broadcast_automation_events(&mut engine, &events);
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    // Channel closed: every actor clone is dropped, the server is
    // shutting down. The engine drops here, on its own thread.
}

/// Navigate `target_id` to `url` (switching the active tab first:
/// the engine has a single active tab, so a CDP command on a
/// non-active target switches it — there is no user-visible UI,
/// so this is unobservable except via `active_tab()`). Emits
/// Drain the engine's pending CDP Network events (M39) and
/// broadcast them for `target_id`. No-op when empty. Called
/// after every engine call that can fetch (navigate, evaluate,
/// callFunctionOn, timer ticks) — and after a FAILED navigate
/// too, because a refused host still produced events.
fn broadcast_network_events(
    engine: &mut Engine,
    events: &broadcast::Sender<TargetEvent>,
    target_id: u64,
) {
    // M41: drain THAT tab's pending events — the old
    // `take_network_events()` (active tab) would broadcast
    // another tab's events under this target's id.
    let pending = engine.take_network_events_for(target_id);
    if !pending.is_empty() {
        let _ = events.send(TargetEvent::NetworkEvents {
            target_id,
            events: pending,
            browser_context_id: browser_context_id_for(&engine, target_id),
        });
    }
}

/// Drain the engine's pending worker lifecycle events and
/// the per-worker error / console diffs (M120) — the worker
/// analogue of `broadcast_network_events` + the M96 error
/// diff, in one place. Lifecycle first: a worker created by
/// this command must exist before its errors / console are
/// reported. Then, for every LIVE worker, the error and
/// console tails since the per-worker watermarks (worker ids
/// are engine-monotonic and never reused, so a stale
/// watermark entry can never collide with a new worker —
/// the same safety as `errors_delivered` for tabs).
/// A worker's load throw happens inside a drain, not inside
/// an evaluate the actor diffs — without this drain it would
/// never surface. The console diff uses the same watermark
/// shape as the error diff (unlike the main-realm console
/// diff, which has the M21 between-commands hole — the
/// worker diff closes it for workers).
fn broadcast_worker_events(
    engine: &mut Engine,
    events: &broadcast::Sender<TargetEvent>,
    worker_errors_delivered: &mut HashMap<u64, usize>,
    worker_console_delivered: &mut HashMap<u64, usize>,
) {
    for event in engine.take_worker_events() {
        match event {
            WorkerEvent::Created {
                tab_id,
                worker_id,
                target_id,
                url,
                owner_realm,
            } => {
                // The context comes from the live worker row
                // (created by this event, so it must exist).
                let browser_context_id = engine
                    .workers()
                    .into_iter()
                    .find(|w| w.worker_id == worker_id)
                    .map(|w| w.browser_context_id)
                    .unwrap_or_else(|| "default".to_string());
                let _ = events.send(TargetEvent::WorkerCreated {
                    target_id,
                    tab_id,
                    worker_id,
                    url,
                    owner_realm,
                    browser_context_id,
                });
            }
            WorkerEvent::Destroyed {
                tab_id: _,
                worker_id: _,
                target_id,
            } => {
                let _ = events.send(TargetEvent::WorkerDestroyed { target_id });
            }
        }
    }
    for info in engine.workers() {
        let errors = engine.script_errors_in_worker(info.tab_id, info.worker_id);
        let delivered = worker_errors_delivered
            .get(&info.worker_id)
            .copied()
            .unwrap_or(0);
        let new: Vec<JsError> = if errors.len() < delivered {
            errors.to_vec()
        } else {
            errors[delivered..].to_vec()
        };
        if !new.is_empty() {
            let _ = events.send(TargetEvent::WorkerScriptErrors {
                target_id: info.target_id,
                tab_id: info.tab_id,
                worker_id: info.worker_id,
                errors: new,
                url: info.url.clone(),
            });
        }
        worker_errors_delivered.insert(info.worker_id, errors.len());
        let logs = engine.console_logs_in_worker(info.tab_id, info.worker_id);
        let delivered = worker_console_delivered
            .get(&info.worker_id)
            .copied()
            .unwrap_or(0);
        let new: Vec<ConsoleEntry> = if logs.len() < delivered {
            logs.to_vec()
        } else {
            logs[delivered..].to_vec()
        };
        if !new.is_empty() {
            let _ = events.send(TargetEvent::WorkerConsole {
                target_id: info.target_id,
                tab_id: info.tab_id,
                worker_id: info.worker_id,
                entries: new,
            });
        }
        worker_console_delivered.insert(info.worker_id, logs.len());
    }
}

/// M57: `Page.lifecycleEvent "init"` for a navigation that
/// happened inside an evaluate / callFunctionOn (a JS
/// `history` traversal via the deferred drain). Sent BEFORE
/// the network drain, so the document `requestWillBeSent`
/// still precedes the commit (the M44 ordering rule).
fn broadcast_navigation_started(
    events: &broadcast::Sender<TargetEvent>,
    target_id: u64,
    url: &str,
    loader_id: &str,
    browser_context_id: &str,
) {
    let _ = events.send(TargetEvent::NavigationStarted {
        target_id,
        url: url.to_string(),
        loader_id: loader_id.to_string(),
        browser_context_id: browser_context_id.to_string(),
    });
}

/// M98: the commit for the same navigation — sent wherever
/// `broadcast_navigation_started` is sent in the deferred
/// drain, after the network drain (request before commit)
/// and before the burst (commit before DCL).
fn broadcast_navigation_committed(
    events: &broadcast::Sender<TargetEvent>,
    target_id: u64,
    url: &str,
    loader_id: &str,
    browser_context_id: &str,
) {
    let _ = events.send(TargetEvent::NavigationCommitted {
        target_id,
        url: url.to_string(),
        loader_id: loader_id.to_string(),
        browser_context_id: browser_context_id.to_string(),
    });
}

/// M57: the commit + load burst for the same navigation, sent
/// AFTER the network drain: `frameNavigated` +
/// `DOMContentLoaded` (via `DomContentLoaded`), then
/// `InfoChanged`, `ContextsRecreated`, `LoadFired` — the exact
/// tail of `navigate_on_tab_with`.
fn broadcast_navigation_burst(
    engine: &Engine,
    events: &broadcast::Sender<TargetEvent>,
    target_id: u64,
    url: &str,
    loader_id: &str,
) {
    let browser_context_id = browser_context_id_for(&engine, target_id);
    let _ = events.send(TargetEvent::DomContentLoaded {
        target_id,
        url: url.to_string(),
        loader_id: loader_id.to_string(),
        browser_context_id: browser_context_id.clone(),
    });
    if let Some(info) = target_info_for(engine, target_id, false) {
        let _ = events.send(TargetEvent::InfoChanged { target: info });
    }
    let _ = events.send(TargetEvent::ContextsRecreated {
        target_id,
        url: url.to_string(),
        browser_context_id: browser_context_id.clone(),
        loader_id: loader_id.to_string(),
    });
    let _ = events.send(TargetEvent::LoadFired {
        target_id,
        url: url.to_string(),
        loader_id: loader_id.to_string(),
        browser_context_id,
    });
}

/// `InfoChanged` + `LoadFired` after a successful load.
#[allow(clippy::too_many_arguments)]
fn navigate_on_tab(
    engine: &mut Engine,
    events: &broadcast::Sender<TargetEvent>,
    interception_enabled: &Arc<Mutex<HashMap<u64, usize>>>,
    errors_delivered: &mut Watermarks,
    console_delivered: &mut Watermarks,
    consumer: Consumer,
    target_id: u64,
    url: &str,
) -> Result<NavigateReply, String> {
    navigate_on_tab_with(
        engine,
        events,
        interception_enabled,
        errors_delivered,
        console_delivered,
        consumer,
        target_id,
        |engine, loader_id| {
        engine
            .navigate_with_loader(url, loader_id)
            .map_err(|e| e.to_string())
    })
}

/// M52: history traversal through the SAME hook + lifecycle
/// shape as a navigate — the milestone hook, the interception
/// hook, the live network drain and the final
/// `InfoChanged` / `ContextsRecreated` / `LoadFired` burst
/// are identical; only the engine call differs.
#[allow(clippy::too_many_arguments)]
fn navigate_history_on_tab(
    engine: &mut Engine,
    events: &broadcast::Sender<TargetEvent>,
    interception_enabled: &Arc<Mutex<HashMap<u64, usize>>>,
    errors_delivered: &mut Watermarks,
    console_delivered: &mut Watermarks,
    consumer: Consumer,
    target_id: u64,
    entry_id: u64,
) -> Result<NavigateReply, String> {
    navigate_on_tab_with(
        engine,
        events,
        interception_enabled,
        errors_delivered,
        console_delivered,
        consumer,
        target_id,
        |engine, loader_id| {
        engine.navigate_to_history_entry_with_loader(target_id, entry_id, Some(loader_id))
    })
}

// One Fetch interception id per pause (M50), process-wide.
    static NEXT_INTERCEPT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// M68: install the interception hook for `target_id` when
/// any session armed interception on it — the hook sends one
/// pause event per consult (request / response / auth phase)
/// and BLOCKS on the decision channel until the server
/// resolves it (continue / fulfill / fail). A closed channel
/// (session gone / server shut down) is Continue — fail-open,
/// never hang the call. Returns whether a hook was installed;
/// the caller clears it with `engine.set_interception_hook(None)`
/// the moment the call returns.
///
/// The hook used to live only in `navigate_on_tab_with`, so
/// engine-side navigations — a form submit drained from an
/// evaluate, an anchor click from a mouse dispatch, Enter
/// from a key dispatch — ran with NO hook at all: no
/// interception, no auth retry (M68 Gate 1 step 9a: a POST
/// form submit behind Digest auth loaded the 401 instead of
/// retrying). The same install now wraps every actor entry
/// point whose engine call can drain a navigation
/// (evaluate / callFunctionOn / mouse / touch / key). No
/// actor command is involved: the engine thread blocks in
/// the hook, so a command could never reach it in time — the
/// shared refcount set (read here, written by the server) is
/// the whole mechanism.
fn install_interception_hook(
    engine: &mut Engine,
    events: &broadcast::Sender<TargetEvent>,
    interception_enabled: &Arc<Mutex<HashMap<u64, usize>>>,
    target_id: u64,
) -> bool {
    let armed = interception_enabled
        .lock()
        .map(|m| m.contains_key(&target_id))
        .unwrap_or(false);
    if !armed {
        return false;
    }
    let events_hook = events.clone();
    // M155: resolve the context id NOW — the `move` closure
    // blocks the engine thread later, after install returns.
    let browser_context_id = browser_context_id_for(&engine, target_id);
    engine.set_interception_hook(Some(Box::new(move |query| {
        let (decision_tx, decision_rx) = mpsc::channel();
        // M165 D3: the hook's answer channel is first-send-wins
        // — the PauseDecision wrapper makes the claim visible,
        // so a losing side reports an honest error instead of
        // `{}` for an answer that never applied.
        let decision_tx = PauseDecision::new(decision_tx);
        let interception_id = format!(
            "intercept-{}",
            NEXT_INTERCEPT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        );
        // M61: one hook, consulted twice — the query's phase
        // picks the event. A response-phase query without a
        // response payload can only come from a bug in the
        // engine (the response exists by construction at
        // both consult sites): fail open, do not send a
        // pause the server cannot build. M64 adds the third
        // consult: an auth-phase query without challenges
        // fails open the same way (the engine only consults
        // when at least one challenge parsed).
        match query.phase {
            InterceptPhase::Request => {
                let _ = events_hook.send(TargetEvent::FetchPaused {
                    target_id,
                    interception_id,
                    url: query.url.clone(),
                    method: query.method.clone(),
                    headers: query.headers.clone(),
                    resource_type: query.resource_type.clone(),
                    network_request_id: query.network_request_id.clone(),
                    decision_tx,
                    browser_context_id: browser_context_id.clone(),
                });
            }
            InterceptPhase::Response => {
                let Some(resp) = query.response.clone() else {
                    return InterceptDecision::cont();
                };
                let _ = events_hook.send(TargetEvent::ResponsePaused {
                    target_id,
                    interception_id,
                    url: query.url.clone(),
                    method: query.method.clone(),
                    resource_type: query.resource_type.clone(),
                    network_request_id: query.network_request_id.clone(),
                    status: resp.status,
                    headers: resp.headers.clone(),
                    from_cache: resp.from_cache,
                    version: resp.version.clone(),
                    redirect_count: resp.redirect_count,
                    body_len: resp.body_len,
                    decision_tx,
                    browser_context_id: browser_context_id.clone(),
                });
            }
            InterceptPhase::Auth => {
                // The Auth consult carries the 401's response
                // payload (M64: the query's `response` is
                // Some at Auth too) AND the parsed
                // challenges; either missing fails open
                // without sending — a pause the server cannot
                // build must never block the engine thread.
                let Some(resp) = query.response.clone() else {
                    return InterceptDecision::cont();
                };
                if query.auth_challenges.is_empty() {
                    return InterceptDecision::cont();
                }
                let _ = events_hook.send(TargetEvent::AuthPaused {
                    target_id,
                    interception_id,
                    url: query.url.clone(),
                    method: query.method.clone(),
                    resource_type: query.resource_type.clone(),
                    network_request_id: query.network_request_id.clone(),
                    status: resp.status,
                    headers: resp.headers.clone(),
                    challenges: query.auth_challenges.clone(),
                    from_cache: resp.from_cache,
                    version: resp.version.clone(),
                    redirect_count: resp.redirect_count,
                    body_len: resp.body_len,
                    decision_tx,
                    browser_context_id: browser_context_id.clone(),
                });
            }
        }
        decision_rx.recv().unwrap_or_else(|_| InterceptDecision::cont())
    })));
    true
}

/// M68: install a NETWORK-ONLY live hook for `target_id` when
/// interception is armed on it. The engine fires the
/// document's `requestWillBeSent` (and subresource starts)
/// as milestones only while a navigation hook is live
/// (`navigate_network_impl`'s `live` flag) — and the
/// dispatcher can only pair a blocked pause with its
/// `beforeRequestSent` when that event arrived FIRST
/// (Puppeteer drops an `authRequired` for a request it has
/// never seen, so the decision never comes and the engine
/// waits forever). The navigate path installs the FULL
/// hook; the evaluate / input arms install this filtered
/// one instead: `NavigationStarted` streams live (Puppeteer
/// builds the `Navigation` the response attaches to from
/// it, so it must precede the network events too), but
/// `DomContentLoaded` stays with the arm's post-call burst
/// (M57), or the driver would see it twice. Returns whether
/// a hook was installed; the caller clears it with
/// `engine.set_navigation_hook(None)` — and skips its own
/// `broadcast_navigation_started` when one was installed.
fn install_network_live_hook(
    engine: &mut Engine,
    events: &broadcast::Sender<TargetEvent>,
    interception_enabled: &Arc<Mutex<HashMap<u64, usize>>>,
    target_id: u64,
) -> bool {
    let armed = interception_enabled
        .lock()
        .map(|m| m.contains_key(&target_id))
        .unwrap_or(false);
    if !armed {
        return false;
    }
    let events_hook = events.clone();
    // M155: resolve the context id NOW — the `move` closure
    // runs later, after the call that installed it returns.
    let browser_context_id = browser_context_id_for(&engine, target_id);
    engine.set_navigation_hook(Some(Box::new(move |milestone| {
        let event = match milestone {
            NavigationMilestone::Started { loader_id, url } => {
                TargetEvent::NavigationStarted {
                    target_id,
                    url,
                    loader_id,
                    browser_context_id: browser_context_id.clone(),
                }
            }
            // M98: the commit, streamed live like Started.
            NavigationMilestone::Committed { loader_id, url } => {
                TargetEvent::NavigationCommitted {
                    target_id,
                    url,
                    loader_id,
                    browser_context_id: browser_context_id.clone(),
                }
            }
            NavigationMilestone::DocumentNetwork { events } => {
                TargetEvent::NetworkEvents {
                    target_id,
                    events,
                    browser_context_id: browser_context_id.clone(),
                }
            }
            NavigationMilestone::NetworkEvents { events } => {
                TargetEvent::NetworkEvents {
                    target_id,
                    events,
                    browser_context_id: browser_context_id.clone(),
                }
            }
            // DomContentLoaded: the arm's post-call burst
            // sends it once.
            _ => return,
        };
        let _ = events_hook.send(event);
    })));
    true
}

#[allow(clippy::too_many_arguments)]
fn navigate_on_tab_with(
    engine: &mut Engine,
    events: &broadcast::Sender<TargetEvent>,
    interception_enabled: &Arc<Mutex<HashMap<u64, usize>>>,
    errors_delivered: &mut Watermarks,
    console_delivered: &mut Watermarks,
    consumer: Consumer,
    target_id: u64,
    run: impl FnOnce(&mut Engine, String) -> Result<String, String>,
) -> Result<NavigateReply, String> {
    if !engine.browser_mut().switch_to_tab(target_id) {
        return Err(format!("no such target: {target_id}"));
    }
    // M96/M204 H15: the delivered watermarks for this tab and
    // consumer (see `script_errors_new` / `console_new`) —
    // NOT fresh counts: a timer can record during the idle
    // tick between commands, and a fresh count would swallow
    // it. Console entries the OLD document produced after
    // this consumer's last command are delivered with the
    // navigation reply, before the new document's entries.
    let delivered = errors_delivered
        .get(&(target_id, None, consumer))
        .copied()
        .unwrap_or(0);
    let console_before = console_delivered
        .get(&(target_id, None, consumer))
        .copied()
        .unwrap_or(0);
    let console_old = console_new(engine, target_id, None, console_before, false);
    // M111: navigation recreates every runtime of the tab, so
    // the sandbox watermarks die with them — drop them now, or
    // a post-navigation sandbox error list of the SAME length
    // as the old one would read as "already delivered" (the
    // `len < delivered` belt-and-braces arm only catches the
    // shorter case). The main-realm watermark survives: it is
    // re-inserted after the navigation below.
    errors_delivered.retain(|(id, sb, _), _| !(*id == target_id && sb.is_some()));
    console_delivered.retain(|(id, sb, _), _| !(*id == target_id && sb.is_some()));
    // One loader id per navigation; the server stores it for
    // `Page.getFrameTree`. Minted BEFORE the fetch and passed
    // to the engine, so the document request's requestId IS
    // this loader id (M39). M163: mint from the ENGINE's
    // single counter (`mint_loader_id`) — an actor-local
    // counter collided with engine mints and made
    // `navigation_during_call` miss write-rewrite navigations.
    let loader_id = mint_loader_id();
    // M44: install the milestone hook so the engine reports
    // navigation START + early DCL as they happen (the server
    // forwards them live while the navigate is still in
    // flight). Cleared the moment navigate_with_loader
    // returns — both paths — so no milestone leaks into a
    // later navigation.
    let events_hook = events.clone();
    // M155: the hook closure is `move` and runs later — the
    // context id is resolved NOW, while the tab exists.
    let browser_context_id = browser_context_id_for(&engine, target_id);
    engine.set_navigation_hook(Some(Box::new(move |milestone| {
        let event = match milestone {
            NavigationMilestone::Started { loader_id, url } => TargetEvent::NavigationStarted {
                target_id,
                url,
                loader_id,
                browser_context_id: browser_context_id.clone(),
            },
            // M98: the commit, live like Started.
            NavigationMilestone::Committed { loader_id, url } => {
                TargetEvent::NavigationCommitted {
                    target_id,
                    url,
                    loader_id,
                    browser_context_id: browser_context_id.clone(),
                }
            }
            NavigationMilestone::DomContentLoaded { loader_id, url } => {
                TargetEvent::DomContentLoaded {
                    target_id,
                    url,
                    loader_id,
                    browser_context_id: browser_context_id.clone(),
                }
            }
            // M44: the document triplet, fired live when the
            // fetch completes (before the commit) — forwarded
            // as the plain network-events broadcast; the
            // server's live forwarder sends it immediately.
            NavigationMilestone::DocumentNetwork { events } => TargetEvent::NetworkEvents {
                target_id,
                events,
                browser_context_id: browser_context_id.clone(),
            },
            // M50: subresource `requestWillBeSent` events, fired
            // live before the loader consults the hook — same
            // forwarding as the document triplet.
            NavigationMilestone::NetworkEvents { events } => TargetEvent::NetworkEvents {
                target_id,
                events,
                browser_context_id: browser_context_id.clone(),
            },
            NavigationMilestone::DownloadWillBegin { url, filename } => {
                // The document navigation is aborted by the
                // download diversion.
                let _ = events_hook.send(TargetEvent::NavigationAborted {
                    target_id,
                    browser_context_id: browser_context_id.clone(),
                    url: url.clone(),
                });
                TargetEvent::DownloadWillBegin {
                    target_id,
                    browser_context_id: browser_context_id.clone(),
                    url,
                    filename,
                }
            }
            NavigationMilestone::DownloadEnd { url, filename, filepath, complete } => {
                TargetEvent::DownloadEnd {
                    target_id,
                    browser_context_id: browser_context_id.clone(),
                    url,
                    filename,
                    filepath,
                    complete,
                }
            }
        };
        let _ = events_hook.send(event);
    })));
    install_interception_hook(engine, events, interception_enabled, target_id);
    let result = run(engine, loader_id.clone());
    engine.set_navigation_hook(None);
    engine.set_interception_hook(None);
    // Network events first: they describe the load — including
    // a failed one — and Chrome sends them before `loadEventFired`.
    broadcast_network_events(engine, events, target_id);
    let title = result?;
    let url = engine.browser().active_tab().url.clone();
    // M204 H15: old-document tail first, then the whole
    // post-load list (recreated). A FAILED navigation never
    // reaches here (`result?` above): the watermarks stay
    // put, so the old entries deliver with the next command
    // instead of being consumed by a reply that errored.
    let mut console_entries = console_old;
    console_entries.extend(console_new(engine, target_id, None, 0, true));
    console_delivered.insert(
        (target_id, None, consumer),
        engine.console_logs().len(),
    );
    // M96: a successful navigation always recreates the
    // runtime (`setup_js_for`), so the whole post-load list
    // is new — the tail would lose errors when the new
    // document records as many as the old one had.
    let script_errors_new = script_errors_new(engine, target_id, None, delivered, true);
    errors_delivered.insert((target_id, None, consumer), engine.script_errors().len());
    if let Some(info) = target_info_for(engine, target_id, false) {
        let _ = events.send(TargetEvent::InfoChanged {
            target: info,
        });
    }
    let _ = events.send(TargetEvent::ContextsRecreated {
        target_id,
        url: url.clone(),
        browser_context_id: browser_context_id_for(&engine, target_id),
        loader_id: loader_id.clone(),
    });
    let _ = events.send(TargetEvent::LoadFired {
        target_id,
        url: url.clone(),
        loader_id: loader_id.clone(),
        browser_context_id: browser_context_id_for(&engine, target_id),
    });
    Ok(NavigateReply {
        title,
        url,
        loader_id,
        console_new: console_entries,
        script_errors_new,
    })
}

/// Evaluate `expression` on `target_id` (switching the active tab
/// first, as in `navigate_on_tab`). A throwing expression is
/// returned as `Err` inside the outcome — the server maps it to
/// `exceptionDetails`, not a transport error.
#[allow(clippy::too_many_arguments)]
fn evaluate_on_tab(
    engine: &mut Engine,
    errors_delivered: &mut Watermarks,
    console_delivered: &mut Watermarks,
    consumer: Consumer,
    target_id: u64,
    expression: &str,
    await_promise: bool,
    await_wait: Option<Duration>,
    sandbox: Option<&str>,
) -> EvaluateOutcome {
    if !engine.browser_mut().switch_to_tab(target_id) {
        return EvaluateOutcome {
            result: Err(JsError::new(format!("no such target: {target_id}"))),
            url: String::new(),
            console_new: Vec::new(),
            script_errors_new: Vec::new(),
            navigated: None,
            same_document_url: None,
        };
    }
    // M96/M204 H15: the delivered watermarks for this tab,
    // realm and consumer (see `script_errors_new` /
    // `console_new`) — NOT fresh counts: a timer can record
    // during the idle tick between commands, and a fresh
    // count would swallow it.
    let realm_key = sandbox.map(|s| s.to_string());
    let delivered = errors_delivered
        .get(&(target_id, realm_key.clone(), consumer))
        .copied()
        .unwrap_or(0);
    let console_before = console_delivered
        .get(&(target_id, realm_key.clone(), consumer))
        .copied()
        .unwrap_or(0);
    let url = engine.browser().active_tab().url.clone();
    // M57: snapshot the loader id — a navigation during the call
    // (a JS `history` traversal via the deferred drain) mints a
    // new one; the caller emits the lifecycle burst for it.
    let loader_before = engine.current_loader_id().to_string();
    let result = if await_promise {
        engine.evaluate_js_awaited_in_realm(expression, await_wait, sandbox)
    } else {
        engine.evaluate_js_in_realm(expression, sandbox)
    };
    let navigated = navigation_during_call(engine, &loader_before);
    // M204 H15: a navigation during the call recreates the
    // runtime — the whole post-call console list is new,
    // exactly like the script-error diff below. (Entries the
    // old document produced before the navigation inside
    // this same call are lost with its runtime; the
    // navigation reply path preserves them, an evaluate
    // that navigates mid-call cannot — the runtime is gone
    // before the diff runs. Recorded deviation.)
    let console_new = console_new(
        engine,
        target_id,
        sandbox,
        console_before,
        navigated.is_some(),
    );
    console_delivered.insert(
        (target_id, realm_key.clone(), consumer),
        engine.console_logs_in_realm(target_id, sandbox).len(),
    );
    // M96: `navigated` is the recreation signal — a navigation
    // during the call replaces the runtime, so the whole
    // post-call list is new; otherwise the tail after the
    // delivered watermark.
    let script_errors_new = script_errors_new(
        engine,
        target_id,
        sandbox,
        delivered,
        navigated.is_some(),
    );
    errors_delivered.insert(
        (target_id, realm_key, consumer),
        engine.script_errors_in_realm(target_id, sandbox).len(),
    );
    let same_document_url = same_document_url_during_call(engine, &loader_before, &url);
    EvaluateOutcome {
        result,
        url,
        console_new,
        script_errors_new,
        navigated,
        same_document_url,
    }
}

/// M57: did the engine call navigate? Compare the active tab's
/// loader id with the snapshot from before the call. Returns
/// `(final url, loader id)` when a navigation happened.
fn navigation_during_call(engine: &Engine, loader_before: &str) -> Option<(String, String)> {
    let loader_after = engine.current_loader_id().to_string();
    if loader_after.is_empty() || loader_after == loader_before {
        return None;
    }
    let url = engine.browser().active_tab().url.clone();
    Some((url, loader_after))
}

/// M57: did the call change the URL WITHOUT navigating? A
/// `pushState` / `replaceState` inside the evaluate mutates
/// the entry URL but mints no loader id — compare the active
/// tab's URL with the pre-call snapshot. `None` when unchanged,
/// or when a full navigation happened (the burst covers that
/// case: its `frameNavigated` carries the final URL).
fn same_document_url_during_call(
    engine: &Engine,
    loader_before: &str,
    url_before: &str,
) -> Option<String> {
    if engine.current_loader_id() != loader_before {
        return None;
    }
    let url_after = engine.browser().active_tab().url.clone();
    if url_after == url_before {
        return None;
    }
    Some(url_after)
}

/// Call a function on `target_id` (same tab-switching and
/// console accounting as `evaluate_on_tab`). A throw inside the
/// called function — or a host error such as a stale object id
/// — is `Err` inside the outcome; the server distinguishes the
/// host errors (transport error) from a JS throw
/// (`exceptionDetails`) by their exact messages.
#[allow(clippy::too_many_arguments)]
fn call_function_on_tab(
    engine: &mut Engine,
    errors_delivered: &mut Watermarks,
    console_delivered: &mut Watermarks,
    consumer: Consumer,
    target_id: u64,
    function_declaration: &str,
    this: Option<CallArgument>,
    args: &[CallArgument],
    await_promise: bool,
    await_wait: Option<Duration>,
    sandbox: Option<&str>,
) -> EvaluateOutcome {
    if !engine.browser_mut().switch_to_tab(target_id) {
        return EvaluateOutcome {
            result: Err(JsError::new(format!("no such target: {target_id}"))),
            url: String::new(),
            console_new: Vec::new(),
            script_errors_new: Vec::new(),
            navigated: None,
            same_document_url: None,
        };
    }
    // M96/M204 H15: the delivered watermarks for this tab,
    // realm and consumer (see `script_errors_new` /
    // `console_new`) — NOT fresh counts: a timer can record
    // during the idle tick between commands, and a fresh
    // count would swallow it.
    let realm_key = sandbox.map(|s| s.to_string());
    let delivered = errors_delivered
        .get(&(target_id, realm_key.clone(), consumer))
        .copied()
        .unwrap_or(0);
    let console_before = console_delivered
        .get(&(target_id, realm_key.clone(), consumer))
        .copied()
        .unwrap_or(0);
    let url = engine.browser().active_tab().url.clone();
    // M57: same loader-id snapshot as `evaluate_on_tab` — a
    // called function can call `history.back()` too (Playwright
    // sends `page.evaluate(fn)` as `callFunctionOn`).
    let loader_before = engine.current_loader_id().to_string();
    let result = engine.call_function_on_in_realm(
        function_declaration,
        this,
        args,
        await_promise,
        await_wait,
        sandbox,
    );
    let navigated = navigation_during_call(engine, &loader_before);
    // M204 H15: a navigation during the call recreates the
    // runtime — the whole post-call console list is new,
    // exactly like the script-error diff below. (Entries the
    // old document produced before the navigation inside
    // this same call are lost with its runtime; the
    // navigation reply path preserves them, an evaluate
    // that navigates mid-call cannot — the runtime is gone
    // before the diff runs. Recorded deviation.)
    let console_new = console_new(
        engine,
        target_id,
        sandbox,
        console_before,
        navigated.is_some(),
    );
    console_delivered.insert(
        (target_id, realm_key.clone(), consumer),
        engine.console_logs_in_realm(target_id, sandbox).len(),
    );
    // M96: `navigated` is the recreation signal — a navigation
    // during the call replaces the runtime, so the whole
    // post-call list is new; otherwise the tail after the
    // delivered watermark.
    let script_errors_new = script_errors_new(
        engine,
        target_id,
        sandbox,
        delivered,
        navigated.is_some(),
    );
    errors_delivered.insert(
        (target_id, realm_key, consumer),
        engine.script_errors_in_realm(target_id, sandbox).len(),
    );
    let same_document_url = same_document_url_during_call(engine, &loader_before, &url);
    EvaluateOutcome {
        result,
        url,
        console_new,
        script_errors_new,
        navigated,
        same_document_url,
    }
}

/// Evaluate in a worker realm (M120): the worker analogue of
/// `evaluate_on_tab` — same tab-switching and console/error
/// accounting, keyed by worker id. No navigation snapshot (a
/// worker cannot navigate, so `navigated` and
/// `same_document_url` are always `None`) and no recreation
/// signal (a navigation KILLS the worker instead of
/// recreating it — the post-call lists are then empty and the
/// `len < delivered` arm covers it). The watermarks are the
/// SAME maps `broadcast_worker_events` reads, so an error
/// consumed here is never re-broadcast after the command.
fn evaluate_on_worker(
    engine: &mut Engine,
    worker_errors_delivered: &mut HashMap<u64, usize>,
    worker_console_delivered: &mut HashMap<u64, usize>,
    target_id: u64,
    worker_id: u64,
    expression: &str,
    await_promise: bool,
    await_wait: Option<Duration>,
) -> EvaluateOutcome {
    if !engine.browser_mut().switch_to_tab(target_id) {
        return EvaluateOutcome {
            result: Err(JsError::new(format!("no such target: {target_id}"))),
            url: String::new(),
            console_new: Vec::new(),
            script_errors_new: Vec::new(),
            navigated: None,
            same_document_url: None,
        };
    }
    // M204 H15: watermark diff (see evaluate_on_frame).
    let console_before = worker_console_delivered
        .get(&worker_id)
        .copied()
        .unwrap_or(0);
    let delivered = worker_errors_delivered
        .get(&worker_id)
        .copied()
        .unwrap_or(0);
    let url = engine.browser().active_tab().url.clone();
    let result = if await_promise {
        engine.evaluate_js_awaited_in_worker(target_id, worker_id, expression, await_wait)
    } else {
        engine.evaluate_js_in_worker(target_id, worker_id, expression)
    };
    let logs = engine.console_logs_in_worker(target_id, worker_id);
    let console_new = if logs.len() < console_before {
        logs.to_vec()
    } else {
        logs[console_before..].to_vec()
    };
    let errors = engine.script_errors_in_worker(target_id, worker_id);
    let script_errors_new = if errors.len() < delivered {
        errors.to_vec()
    } else {
        errors[delivered..].to_vec()
    };
    worker_errors_delivered.insert(worker_id, errors.len());
    worker_console_delivered.insert(worker_id, logs.len());
    EvaluateOutcome {
        result,
        url,
        console_new,
        script_errors_new,
        navigated: None,
        same_document_url: None,
    }
}

/// Call a function in a worker realm (M120): the worker
/// analogue of `call_function_on_tab` (same accounting as
/// `evaluate_on_worker`).
fn call_function_on_worker(
    engine: &mut Engine,
    worker_errors_delivered: &mut HashMap<u64, usize>,
    worker_console_delivered: &mut HashMap<u64, usize>,
    target_id: u64,
    worker_id: u64,
    function_declaration: &str,
    this: Option<CallArgument>,
    args: &[CallArgument],
    await_promise: bool,
    await_wait: Option<Duration>,
) -> EvaluateOutcome {
    if !engine.browser_mut().switch_to_tab(target_id) {
        return EvaluateOutcome {
            result: Err(JsError::new(format!("no such target: {target_id}"))),
            url: String::new(),
            console_new: Vec::new(),
            script_errors_new: Vec::new(),
            navigated: None,
            same_document_url: None,
        };
    }
    // M204 H15: watermark diff (see evaluate_on_frame).
    let console_before = worker_console_delivered
        .get(&worker_id)
        .copied()
        .unwrap_or(0);
    let delivered = worker_errors_delivered
        .get(&worker_id)
        .copied()
        .unwrap_or(0);
    let url = engine.browser().active_tab().url.clone();
    let result = engine.call_function_in_worker(
        target_id,
        worker_id,
        function_declaration,
        this,
        args,
        await_promise,
        await_wait,
    );
    let logs = engine.console_logs_in_worker(target_id, worker_id);
    let console_new = if logs.len() < console_before {
        logs.to_vec()
    } else {
        logs[console_before..].to_vec()
    };
    let errors = engine.script_errors_in_worker(target_id, worker_id);
    let script_errors_new = if errors.len() < delivered {
        errors.to_vec()
    } else {
        errors[delivered..].to_vec()
    };
    worker_errors_delivered.insert(worker_id, errors.len());
    worker_console_delivered.insert(worker_id, logs.len());
    EvaluateOutcome {
        result,
        url,
        console_new,
        script_errors_new,
        navigated: None,
        same_document_url: None,
    }
}

/// Drain the engine's pending frame lifecycle events and the
/// per-frame error / console diffs (M179) — the frame analogue
/// of `broadcast_worker_events`. Lifecycle first, then the
/// diffs for every live frame of every tab.
/// M214: drain popup/file-chooser automation events after
/// every command and tick (same points as worker/frame).
/// Popup creation reuses `Created` (opener on TargetInfo) so
/// auto-attach + intercept auto-arm apply; a `LoadFired`
/// follows so load waits on the popup resolve (the popup
/// navigation already completed synchronously in the drain).
fn broadcast_automation_events(
    engine: &mut Engine,
    events: &broadcast::Sender<TargetEvent>,
) {
    for event in engine.take_automation_events() {
        match event {
            AutomationEvent::PopupCreated { tab_id } => {
                if let Some(target) = target_info_for(engine, tab_id, false) {
                    let browser_context_id = target
                        .browser_context_id
                        .clone()
                        .unwrap_or_else(|| "default".to_string());
                    let url = target.url.clone();
                    let _ = events.send(TargetEvent::Created { target });
                    let _ = events.send(TargetEvent::ContextsRecreated {
                        target_id: tab_id,
                        url: url.clone(),
                        browser_context_id: browser_context_id.clone(),
                        loader_id: mint_loader_id(),
                    });
                    let _ = events.send(TargetEvent::LoadFired {
                        target_id: tab_id,
                        url,
                        loader_id: mint_loader_id(),
                        browser_context_id,
                    });
                }
            }
            AutomationEvent::FileChooserOpened {
                tab_id,
                frame_id,
                node,
                multiple,
            } => {
                if let Some((object_id, backend_node_id, element)) =
                    engine.file_chooser_element(tab_id, frame_id, &node)
                {
                    let _ = events.send(TargetEvent::FileChooserOpened {
                        target_id: tab_id,
                        frame_id,
                        object_id,
                        backend_node_id,
                        element,
                        multiple,
                        browser_context_id: browser_context_id_for(engine, tab_id),
                    });
                }
            }
        }
    }
}

fn broadcast_frame_events(
    engine: &mut Engine,
    events: &broadcast::Sender<TargetEvent>,
    frame_errors_delivered: &mut HashMap<(u64, Option<String>), usize>,
    frame_console_delivered: &mut HashMap<(u64, Option<String>), usize>,
) {
    for event in engine.take_frame_events() {
        match event {
            FrameEvent::Created(info) => {
                let browser_context_id = browser_context_id_for(engine, info.tab_id);
                let _ = events.send(TargetEvent::FrameCreated {
                    info,
                    browser_context_id,
                });
            }
            FrameEvent::Navigated { info, initial } => {
                let _ = events.send(TargetEvent::FrameNavigated { info, initial });
            }
            FrameEvent::Destroyed { frame_id, tab_id } => {
                let _ = events.send(TargetEvent::FrameDestroyed { frame_id, tab_id });
            }
        }
    }
    let tab_ids: Vec<u64> = engine.browser().tabs().iter().map(|t| t.id).collect();
    for tab_id in tab_ids {
        for info in engine.list_frames(tab_id) {
            let errors = engine.script_errors_in_frame(info.frame_id, None);
            let delivered = frame_errors_delivered
                .get(&(info.frame_id, None))
                .copied()
                .unwrap_or(0);
            let new: Vec<JsError> = if errors.len() < delivered {
                errors.to_vec()
            } else {
                errors[delivered..].to_vec()
            };
            if !new.is_empty() {
                let _ = events.send(TargetEvent::FrameScriptErrors {
                    frame_id: info.frame_id,
                    tab_id,
                    errors: new,
                    url: info.url.clone(),
                });
            }
            frame_errors_delivered.insert((info.frame_id, None), errors.len());
            let logs = engine.console_logs_in_frame(info.frame_id, None);
            let delivered = frame_console_delivered
                .get(&(info.frame_id, None))
                .copied()
                .unwrap_or(0);
            let new: Vec<ConsoleEntry> = if logs.len() < delivered {
                logs.to_vec()
            } else {
                logs[delivered..].to_vec()
            };
            if !new.is_empty() {
                let _ = events.send(TargetEvent::FrameConsole {
                    frame_id: info.frame_id,
                    tab_id,
                    entries: new,
                });
            }
            frame_console_delivered.insert((info.frame_id, None), logs.len());
        }
    }
}

/// Evaluate in a child frame realm (M179): the frame analogue
/// of `evaluate_on_worker` (same watermark accounting; the
/// outcome URL is the frame's).
#[allow(clippy::too_many_arguments)]
fn evaluate_on_frame(
    engine: &mut Engine,
    frame_errors_delivered: &mut HashMap<(u64, Option<String>), usize>,
    frame_console_delivered: &mut HashMap<(u64, Option<String>), usize>,
    frame_id: u64,
    world: Option<&str>,
    expression: &str,
    await_promise: bool,
    await_wait: Option<Duration>,
) -> EvaluateOutcome {
    let Some(tab_id) = engine.frame_tab(frame_id) else {
        return EvaluateOutcome {
            result: Err(JsError::new(format!("no such frame: {frame_id}"))),
            url: String::new(),
            console_new: Vec::new(),
            script_errors_new: Vec::new(),
            navigated: None,
            same_document_url: None,
        };
    };
    let _ = engine.browser_mut().switch_to_tab(tab_id);
    // M204 H15: console diff from the delivered watermark,
    // not a per-command count — a frame timer's console
    // between commands was swallowed by the fresh count and
    // then marked delivered, so the broadcast never sent it
    // either. Same fix as the worker helpers below.
    let world_key = world.map(|w| w.to_string());
    let console_before = frame_console_delivered
        .get(&(frame_id, world_key.clone()))
        .copied()
        .unwrap_or(0);
    let delivered = frame_errors_delivered
        .get(&(frame_id, world_key.clone()))
        .copied()
        .unwrap_or(0);
    let url = engine
        .list_frames(tab_id)
        .into_iter()
        .find(|info| info.frame_id == frame_id)
        .map(|info| info.url)
        .unwrap_or_default();
    let result = if await_promise {
        engine.evaluate_awaited_in_frame(frame_id, world, expression, await_wait)
    } else {
        engine.evaluate_in_frame(frame_id, world, expression)
    };
    let logs = engine.console_logs_in_frame(frame_id, world);
    let console_new = if logs.len() < console_before {
        logs.to_vec()
    } else {
        logs[console_before..].to_vec()
    };
    let errors = engine.script_errors_in_frame(frame_id, world);
    let script_errors_new = if errors.len() < delivered {
        errors.to_vec()
    } else {
        errors[delivered..].to_vec()
    };
    frame_errors_delivered.insert((frame_id, world_key.clone()), errors.len());
    frame_console_delivered.insert((frame_id, world_key), logs.len());
    EvaluateOutcome {
        result,
        url,
        console_new,
        script_errors_new,
        navigated: None,
        same_document_url: None,
    }
}

/// Call a function in a child frame realm (M179): the frame
/// analogue of `call_function_on_worker`.
#[allow(clippy::too_many_arguments)]
fn call_function_on_frame(
    engine: &mut Engine,
    frame_errors_delivered: &mut HashMap<(u64, Option<String>), usize>,
    frame_console_delivered: &mut HashMap<(u64, Option<String>), usize>,
    frame_id: u64,
    world: Option<&str>,
    function_declaration: &str,
    this: Option<CallArgument>,
    args: &[CallArgument],
    await_promise: bool,
    await_wait: Option<Duration>,
) -> EvaluateOutcome {
    let Some(tab_id) = engine.frame_tab(frame_id) else {
        return EvaluateOutcome {
            result: Err(JsError::new(format!("no such frame: {frame_id}"))),
            url: String::new(),
            console_new: Vec::new(),
            script_errors_new: Vec::new(),
            navigated: None,
            same_document_url: None,
        };
    };
    let _ = engine.browser_mut().switch_to_tab(tab_id);
    // M204 H15: console diff from the delivered watermark,
    // not a per-command count — a frame timer's console
    // between commands was swallowed by the fresh count and
    // then marked delivered, so the broadcast never sent it
    // either. Same fix as the worker helpers below.
    let world_key = world.map(|w| w.to_string());
    let console_before = frame_console_delivered
        .get(&(frame_id, world_key.clone()))
        .copied()
        .unwrap_or(0);
    let delivered = frame_errors_delivered
        .get(&(frame_id, world_key.clone()))
        .copied()
        .unwrap_or(0);
    let url = engine
        .list_frames(tab_id)
        .into_iter()
        .find(|info| info.frame_id == frame_id)
        .map(|info| info.url)
        .unwrap_or_default();
    let result = engine.call_function_in_frame(
        frame_id,
        world,
        function_declaration,
        this,
        args,
        await_promise,
        await_wait,
    );
    let logs = engine.console_logs_in_frame(frame_id, world);
    let console_new = if logs.len() < console_before {
        logs.to_vec()
    } else {
        logs[console_before..].to_vec()
    };
    let errors = engine.script_errors_in_frame(frame_id, world);
    let script_errors_new = if errors.len() < delivered {
        errors.to_vec()
    } else {
        errors[delivered..].to_vec()
    };
    frame_errors_delivered.insert((frame_id, world_key.clone()), errors.len());
    frame_console_delivered.insert((frame_id, world_key), logs.len());
    EvaluateOutcome {
        result,
        url,
        console_new,
        script_errors_new,
        navigated: None,
        same_document_url: None,
    }
}

/// Serialize a JS object on `target_id` (M23). `None` when the
/// target does not exist (same shape as the other tab helpers:
/// the caller cannot distinguish "no such target" from "not
/// serializable" here, and does not need to — both fall back to
/// the handle-only RemoteValue).
fn serialize_object_tab(
    engine: &mut Engine,
    target_id: u64,
    id: JsObjectId,
    max_depth: u32,
    sandbox: Option<&str>,
) -> Option<veyra_engine_api::SerializedValue> {
    if !engine.browser_mut().switch_to_tab(target_id) {
        return None;
    }
    engine.serialize_object_in_realm(id, max_depth, sandbox)
}

/// Serialize a JS object in a worker realm (M120): the worker
/// analogue of `serialize_object_tab`.
fn serialize_object_worker_tab(
    engine: &mut Engine,
    target_id: u64,
    worker_id: u64,
    id: JsObjectId,
    max_depth: u32,
) -> Option<veyra_engine_api::SerializedValue> {
    if !engine.browser_mut().switch_to_tab(target_id) {
        return None;
    }
    engine.serialize_object_in_worker(target_id, worker_id, id, max_depth)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// F0d: the engine thread skeleton. A command runs on the
    /// engine thread (its `ThreadId` equals the actor's recorded
    /// engine thread id and differs from the caller's), and the
    /// result comes back to the caller.
    #[tokio::test]
    async fn ping_runs_on_the_engine_thread() {
        let (events_tx, _) = broadcast::channel::<TargetEvent>(16);
        let (actor, handle) = EngineActor::start(
            "ws://127.0.0.1:0/devtools/browser/test".to_string(),
            events_tx,
        );
        let caller = std::thread::current().id();
        let engine_thread = actor.ping().await.expect("engine thread answers");
        assert_eq!(engine_thread, actor.engine_thread_id());
        assert_ne!(engine_thread, caller);
        // The engine starts with one blank page.
        let targets = actor.list_targets().await.expect("engine thread answers");
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].url, "about:blank");
        assert_eq!(targets[0].kind, "page");
        // The version comes from the running engine's config.
        let version = actor.get_version().await.expect("engine thread answers");
        assert_eq!(version.browser, format!("Veyra/{}", Engine::version()));
        assert!(version.user_agent.starts_with("Veyra/"));
        // Dropping the last actor clone closes the channel and the
        // engine thread exits; joining proves it.
        drop(actor);
        handle.join().expect("engine thread exits cleanly");
    }

    /// M96: the actor diff hands each new script error to exactly
    /// one command. A throwing evaluate records one error, the
    /// next clean evaluate sees none (dedup is structural), a
    /// throwing navigation records its load-time error even
    /// though the old document already had one (the diff is
    /// recreation-aware — a tail here would lose it), and a
    /// clean evaluate after that navigation sees nothing (the
    /// old document's errors were cleared with the document,
    /// never re-delivered).
    #[tokio::test]
    async fn script_errors_new_diffs_by_count() {
        let (events_tx, _) = broadcast::channel::<TargetEvent>(16);
        let (actor, handle) = EngineActor::start(
            "ws://127.0.0.1:0/devtools/browser/test".to_string(),
            events_tx,
        );
        let targets = actor.list_targets().await.expect("engine thread answers");
        let target_id: u64 = targets[0]
            .target_id
            .parse()
            .expect("target id is numeric");
        // A throwing evaluate: the error is in the outcome AND
        // in the diff — the server reports it once as
        // `exceptionDetails` and emits it once as an event.
        let outcome = actor
            .evaluate(target_id, "throw new Error('actor-boom')".to_string(), false, None, None)
            .await
            .expect("engine thread answers");
        assert!(outcome.result.is_err());
        assert_eq!(outcome.script_errors_new.len(), 1, "{outcome:?}");
        assert!(
            outcome.script_errors_new[0].message.contains("actor-boom"),
            "{}",
            outcome.script_errors_new[0].message
        );
        // The next command sees nothing new.
        let outcome = actor
            .evaluate(target_id, "1 + 1".to_string(), false, None, None)
            .await
            .expect("engine thread answers");
        assert!(outcome.result.is_ok());
        assert!(outcome.script_errors_new.is_empty(), "{outcome:?}");
        // A throwing navigation records its load-time error —
        // one new error against one old one: a plain tail-diff
        // would return empty here.
        let reply = actor
            .navigate(
                target_id,
                "data:text/html,<script>throw new Error('nav-boom');</script>".to_string(),
            )
            .await
            .expect("engine thread answers")
            .expect("navigation succeeds");
        assert_eq!(reply.script_errors_new.len(), 1, "{reply:?}");
        assert!(
            reply.script_errors_new[0].message.contains("nav-boom"),
            "{}",
            reply.script_errors_new[0].message
        );
        // And the document after it is clean: the per-document
        // list was cleared by the navigation itself.
        let outcome = actor
            .evaluate(target_id, "1 + 1".to_string(), false, None, None)
            .await
            .expect("engine thread answers");
        assert!(outcome.script_errors_new.is_empty(), "{outcome:?}");
        drop(actor);
        handle.join().expect("engine thread exits cleanly");
    }

    /// M204 H15: CDP and BiDi each see a console entry and a
    /// script error exactly once — per-consumer watermarks, no
    /// stealing across protocols on the shared actor.
    #[tokio::test]
    async fn console_and_errors_not_stolen_across_consumers() {
        let (events_tx, _) = broadcast::channel::<TargetEvent>(16);
        let (actor, handle) = EngineActor::start(
            "ws://127.0.0.1:0/devtools/browser/test".to_string(),
            events_tx,
        );
        let targets = actor.list_targets().await.expect("engine thread answers");
        let target_id: u64 = targets[0]
            .target_id
            .parse()
            .expect("target id is numeric");
        // CDP command produces a console entry + a throw.
        let outcome = actor
            .evaluate_for(
                Consumer::Cdp,
                target_id,
                "console.log('shared-log'); throw new Error('shared-boom')".to_string(),
                false,
                None,
                None,
            )
            .await
            .expect("engine thread answers");
        assert_eq!(outcome.console_new.len(), 1, "{outcome:?}");
        assert_eq!(outcome.script_errors_new.len(), 1, "{outcome:?}");
        // The BiDi consumer still sees both, exactly once.
        let outcome = actor
            .evaluate(target_id, "1".to_string(), false, None, None)
            .await
            .expect("engine thread answers");
        assert_eq!(outcome.console_new.len(), 1, "{outcome:?}");
        assert_eq!(outcome.script_errors_new.len(), 1, "{outcome:?}");
        // And neither consumer sees them again.
        let outcome = actor
            .evaluate_for(Consumer::Cdp, target_id, "2".to_string(), false, None, None)
            .await
            .expect("engine thread answers");
        assert!(outcome.console_new.is_empty(), "{outcome:?}");
        assert!(outcome.script_errors_new.is_empty(), "{outcome:?}");
        let outcome = actor
            .evaluate(target_id, "3".to_string(), false, None, None)
            .await
            .expect("engine thread answers");
        assert!(outcome.console_new.is_empty(), "{outcome:?}");
        assert!(outcome.script_errors_new.is_empty(), "{outcome:?}");
        drop(actor);
        handle.join().expect("engine thread exits cleanly");
    }

    /// M96: the watermark — a timer throw recorded during the
    /// idle tick BETWEEN commands is delivered by the next
    /// command on the tab. (A fresh per-command count would
    /// swallow it: the count is taken after the tick already
    /// recorded the error. This is the M89 H2 shape, which M96
    /// exists to close.)
    #[tokio::test]
    async fn timer_throw_between_commands_is_delivered() {
        let (events_tx, _) = broadcast::channel::<TargetEvent>(16);
        let (actor, handle) = EngineActor::start(
            "ws://127.0.0.1:0/devtools/browser/test".to_string(),
            events_tx,
        );
        let targets = actor.list_targets().await.expect("engine thread answers");
        let target_id: u64 = targets[0]
            .target_id
            .parse()
            .expect("target id is numeric");
        // Navigate to a page whose timer throws after writing
        // its marker. The navigate itself delivers nothing —
        // the timer has not fired yet.
        let reply = actor
            .navigate(
                target_id,
                "data:text/html,<div id=\"t\">ok</div><script>setTimeout(function () { document.getElementById('t').textContent = 'fired'; throw new Error('tick-boom'); }, 0);</script>"
                    .to_string(),
            )
            .await
            .expect("engine thread answers")
            .expect("navigation succeeds");
        assert!(reply.script_errors_new.is_empty(), "{reply:?}");
        // Poll with clean evaluates until the between-commands
        // error is delivered (the tick fires within ~10 ms of
        // the navigate returning; 5 s is belt-and-braces).
        let mut delivered = vec![];
        for _ in 0..50 {
            let outcome = actor
                .evaluate(target_id, "1 + 1".to_string(), false, None, None)
                .await
                .expect("engine thread answers");
            if !outcome.script_errors_new.is_empty() {
                delivered = outcome.script_errors_new;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        assert_eq!(delivered.len(), 1, "{delivered:?}");
        assert!(
            delivered[0].message.contains("tick-boom"),
            "{}",
            delivered[0].message
        );
        // And only once.
        let outcome = actor
            .evaluate(target_id, "1 + 1".to_string(), false, None, None)
            .await
            .expect("engine thread answers");
        assert!(outcome.script_errors_new.is_empty(), "{outcome:?}");
        drop(actor);
        handle.join().expect("engine thread exits cleanly");
    }

    /// M165 D1: the arbitration registry answers
    /// `would_emit` from the matchers both sides registered.
    /// A CDP matcher for one URL pattern and a BiDi matcher
    /// for one phase, on the same target: a request pause for
    /// the CDP pattern is emitted by CDP only; a response
    /// pause is emitted by BiDi only; an auth pause for a
    /// URL the CDP matcher does not cover is emitted by
    /// NEITHER side (the deadlock guard's input: both arms
    /// auto-continue exactly then). Unregistering one side
    /// leaves the other's answers intact.
    #[test]
    fn pause_registry_would_emit_matrix() {
        let registry = PauseMatcherRegistry::new();
        let target = 7u64;
        // CDP: request phase, one URL pattern.
        let cdp: PauseMatcher = Arc::new(|q: &PauseQuery| {
            q.phase == InterceptPhase::Request && q.url.contains("/plain")
        });
        registry.register(target, PauseSide::Cdp, "ctx-1", cdp);
        // BiDi: response phase only (any URL).
        let bidi: PauseMatcher =
            Arc::new(|q: &PauseQuery| q.phase == InterceptPhase::Response);
        registry.register(target, PauseSide::Bidi, "sess-1", bidi);
        let req = InterceptPhase::Request;
        let resp = InterceptPhase::Response;
        let auth = InterceptPhase::Auth;
        let plain = "http://127.0.0.1:9/plain";
        let other = "http://127.0.0.1:9/other";
        let basic = "http://127.0.0.1:9/basic";
        assert!(registry.would_emit(target, req, plain), "CDP pattern matches");
        assert!(!registry.would_emit(target, req, other), "no matcher for /other");
        assert!(registry.would_emit(target, resp, plain), "BiDi response matcher");
        assert!(!registry.would_emit(target, auth, basic), "neither side arms auth");
        // A pause on another target matches nothing.
        assert!(
            !registry.would_emit(target + 1, req, plain),
            "target-scoped"
        );
        // Unregistering the CDP side leaves BiDi intact.
        registry.unregister(target, PauseSide::Cdp, "ctx-1");
        assert!(!registry.would_emit(target, req, plain), "CDP matcher gone");
        assert!(registry.would_emit(target, resp, plain), "BiDi matcher survives");
        // Dropping the whole session leaves nothing.
        registry.unregister_session(PauseSide::Bidi, "sess-1");
        assert!(!registry.would_emit(target, resp, plain), "BiDi session gone");
    }

    /// M165 D1: re-registering the same (target, side,
    /// session) REPLACES the matcher, never stacks it — a
    /// `Fetch.enable` with different patterns must not leave
    /// the old pattern answering pauses.
    #[test]
    fn pause_registry_register_replaces() {
        let registry = PauseMatcherRegistry::new();
        let target = 3u64;
        let old: PauseMatcher =
            Arc::new(|q: &PauseQuery| q.url.contains("/old"));
        registry.register(target, PauseSide::Cdp, "ctx-9", old);
        let new: PauseMatcher =
            Arc::new(|q: &PauseQuery| q.url.contains("/new"));
        registry.register(target, PauseSide::Cdp, "ctx-9", new);
        let req = InterceptPhase::Request;
        let old_url = "http://127.0.0.1:9/old";
        let new_url = "http://127.0.0.1:9/new";
        assert!(!registry.would_emit(target, req, old_url), "old pattern replaced");
        assert!(registry.would_emit(target, req, new_url), "new pattern answers");
    }

    /// M165 D3: the first decision sent wins; the second
    /// send returns `false` WITHOUT sending, and the
    /// receiver gets exactly the first decision.
    #[test]
    fn pause_decision_first_send_wins() {
        let (tx, rx) = std::sync::mpsc::channel::<InterceptDecision>();
        let decision = PauseDecision::new(tx);
        let first = decision.send(InterceptDecision::Continue {
            url: None,
            method: None,
            headers: None,
            post_data: None,
        });
        assert!(first, "first send claims the pause");
        let second = decision.send(InterceptDecision::Fail {
            error_reason: "Aborted".to_string(),
        });
        assert!(!second, "second send loses");
        // A CLONE of the decision shares the claim flag —
        // the loser's send is the clone's, not a fresh claim.
        let clone = decision.clone();
        assert!(!clone.send(InterceptDecision::cont()), "clone loses too");
        let got = rx.recv().expect("one decision arrives");
        assert!(
            matches!(got, InterceptDecision::Continue { .. }),
            "receiver got the first decision, not the loser: {got:?}"
        );
        // Drop both senders first: `recv()` only errors once
        // NO sender is alive — with `decision` still in scope
        // it would block forever waiting for a second decision.
        drop(decision);
        drop(clone);
        assert!(rx.recv().is_err(), "exactly one decision, no second");
    }

    /// M165 D3: dropping the decision without sending
    /// closes the channel — the hook's fail-open `cont()`
    /// is what the engine sees (the `recv()` error path).
    #[test]
    fn pause_decision_drop_closes_channel() {
        let (tx, rx) = std::sync::mpsc::channel::<InterceptDecision>();
        let decision = PauseDecision::new(tx);
        drop(decision);
        assert!(rx.recv().is_err(), "no sender left, channel closed");
    }
}
