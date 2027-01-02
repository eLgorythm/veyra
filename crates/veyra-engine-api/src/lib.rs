//! `veyra-engine-api` — the public Veyra Core facade.
//!
//! This is the **only** crate platform shells (Android, Linux, Veyra
//! DevTools) program against. It re-exports the engine types and wraps
//! `Browser` in an `Engine` with a stable, minimal surface.

mod ax;
mod bfcache;
mod bidi_nodes;
mod capped;
mod dom;
pub mod embed;
mod frames;
mod network;
mod rendering;

pub use crate::bidi_nodes::{
    BidiDisownHandle, BidiLocator, BidiNodeError, BidiStartNode, InnerTextMatch,
};

pub use crate::dom::DomRegistry;
pub use crate::rendering::RenderingMode;
pub use crate::frames::{FrameEvent, FrameInfo, FRAME_ID_BASE};
pub use crate::network::{
    content_type_of, epoch_now, next_request_id, status_text, NetworkEvent, NetworkFetchRecord,
    NetworkKind, NetworkLog, NetworkRecord, ResponseBodyError, NETWORK_STORE_CAP_BYTES,
};

pub use veyra_compositor::{
    build_layers, Compositor, CompositorBackend, DamageTracker, FrameOutput, FrameReason,
    FrameScheduler, Layer, LayerId, NullBackend, ScrollState, DEFAULT_FRAME_BUDGET,
};
#[cfg(feature = "skia")]
pub use veyra_compositor::SoftwareBackend;
pub use veyra_core::{
    Bookmark, BookmarkStore, Browser, Config, History, HistoryEntry,
    NavigationError, SearchEngine, Tab, BROWSER_NAME, BRANDING, ENGINE_NAME, TAGLINE,
};
pub use veyra_net::{
    default_cookie_path, CookieInput, CookieView, FetchCredentials, HttpClient, HttpResponse,
    NetConfig, NetError, NullClient,
};
#[cfg(feature = "network")]
pub use veyra_net::HyperClient;
pub use veyra_css::{
    tokenize, CssError, CssRule, CssStyleDeclaration, CssValue, Color,
    ComplexSelector, Declaration, SelectorList, StyleRule, Stylesheet, Token,
};
pub use veyra_dom::{Document, Node, NodeKind, NodeRef};
pub use veyra_html::{parse_document, parse_fragment, ParseOutput};
pub use veyra_layout::{
    BoxModel, Display, EdgeSizes, FallbackMeasurer, FixedMeasurer, LayoutBox, LayoutEngine,
    LayoutNode, LayoutPoint, LayoutRect, LayoutSize, LayoutTree, Overflow, Position,
    TextMeasurer,
};
pub use veyra_paint::{
    BorderStyle, CornerRadii, DisplayItem, DisplayList, FallbackShaper, PaintColor, PaintEngine,
    Pixmap, Rasterizer, NullRasterizer, Shadow, ShapedGlyph, TextRun, TextShaper, Transform,
};
#[cfg(feature = "skia")]
pub use veyra_paint::{encode_png, TinySkiaRasterizer};
pub use veyra_js::{
    collect_scripts, collect_scripts_with_sources, count_skipped_scripts, run_scripts,
    BoaRuntime, CallArgument, ConsoleEntry, ConsoleLevel, CredentialsMode, FetchHook, FetchResult,
    CacheHook, CacheMaps, HitTestHook, SwStore, HistoryAction, IdbHook, IdbMaps, IdbOrigin, IdbValue, ImageHook, ImageState,
    JsError, JsObjectId, JsRuntime, JsValue, KeyEventKind, LayoutHook, ModuleFetchHook,
    MouseEventInit, ObjectProperty, ReadyState, SerializedValue, ScriptEntry, ScriptKind, ScriptRunOutcome,
    ScrollHook, SelectedFile, SkippedCounts, StorageHook, StorageKind, StorageMaps, StyleHook, TouchEventInit,
    TouchPoint, AwaitedStart, ClipboardStore, DEFAULT_MAX_SCRIPT_BYTES, WorkerAction,
    WindowEntry, WindowRegistry, WindowRequest,
};
pub use veyra_resource::{
    basic_auth_header, cache_loaded_image, collect_background_images, collect_resources,
    decode_base64, decode_data_image, decode_image, digest_auth_header, encode_base64,
    new_cnonce, parse_auth_challenges, parse_digest_challenges, request_target, scan_resources,
    url_pattern_matches, ApiFetch, DecodedImage, DigestAlgorithm, DigestChallenge, ImageCache,
    InterceptDecision, InterceptPhase, InterceptQuery, InterceptResponse, InterceptionHook,
    LoadedResource, ResourceError, ResourceKind, ResourceLoader, ResourceRequest, ResourceStats,
    MAX_DECODED_PIXELS, IMAGE_CACHE_MAX_BYTES,
};
pub use veyra_style::{
    collect_author_stylesheets, collect_author_stylesheets_ordered, media_applies,
    user_agent_stylesheet, AuthorSheet, ColorScheme, ComputedStyle, ExternalStylesheet,
    supports_condition, PropertyId, ReducedMotion, StyleEngine, StyleMap, Viewport,
};

use crate::capped::{
    CappedMap, MAX_CACHED_BYTES_PER_CONTEXT, MAX_CACHED_ENTRIES_PER_CONTEXT,
};
use std::cell::{Cell, Ref, RefCell, RefMut};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use veyra_core::{document_base_url, img_element_source_url, parse_url};
use veyra_net::{FetchRequest, RequestContext, RequestKind};
use veyra_core::Browser as CoreBrowser;
#[cfg(feature = "resources")]
use veyra_dom::descendants_inclusive;

/// Monotonic loader ids (`"loader-N"`), for navigations the
/// caller did not mint one for (M39). The DevTools actor mints
/// its own ids and passes them in via `navigate_with_loader`;
/// the engine mints here only for direct `navigate()` calls
/// (tests, CLI, shells).
static NEXT_LOADER_ID: AtomicU64 = AtomicU64::new(1);

/// M203 (A200-H8): live dedicated workers per tab. Each is
/// a full Boa runtime; 64 is far above real pages.
const MAX_WORKERS_PER_TAB: usize = 64;
/// M203 (A200-H8): live child frames per tab (see
/// `frames::sync_frames_once`).
const MAX_FRAMES_PER_TAB: usize = 128;
/// M203 (A200-H8): frame nesting depth (ancestor chain
/// length) — self-embedding recursion stops here.
const MAX_FRAME_DEPTH: usize = 16;

/// Mint a fresh loader id. M163: THE single loader-id counter
/// for the whole process — the DevTools actor's navigate mint
/// and every engine-side load (TabJs creation, write rewrites,
/// reloads) all call this. Two independent "loader-N" counters
/// (actor-local `NEXT_LOADER` + this one, both starting at 1)
/// collided: a write rewrite's fresh mint equalled the current
/// loader, so `navigation_during_call` saw no change and the
/// `LoadFired` burst was never sent — `page.setContent` hung
/// while the title had already changed. Never mint "loader-N"
/// anywhere else.
/// M201 H3: merge <meta http-equiv> CSP / referrer-policy
/// from a parsed document into `policy`.
pub(crate) fn merge_meta_policy(
    root: &NodeRef,
    policy: &mut veyra_core::DocumentPolicy,
) {
    #[cfg(feature = "resources")]
    for node in veyra_dom::descendants_inclusive(root) {
        let borrowed = node.borrow();
        if borrowed.tag_name() != Some("meta") {
            continue;
        }
        let Some(equiv) = borrowed.get_attribute("http-equiv") else {
            continue;
        };
        let Some(content) = borrowed.get_attribute("content") else {
            continue;
        };
        match equiv.to_ascii_lowercase().as_str() {
            "content-security-policy" => policy.merge_meta_csp(&content),
            "referrer-policy" | "referrer" => {
                let token = content.trim().to_ascii_lowercase();
                if veyra_core::policy::is_referrer_policy(&token) {
                    policy.referrer_policy = Some(token);
                }
            }
            _ => {}
        }
    }
    #[cfg(not(feature = "resources"))]
    let _ = (root, policy);
}

/// M202: extract `<meta http-equiv="content-security-
/// policy" content="…">` values from raw HTML (preload
/// path, pre-parse). Deliberately small scanner: finds
/// `<meta` tags, reads http-equiv/content attributes in
/// either order, double or single quotes.
pub(crate) fn scan_meta_csp(html: &str) -> Vec<String> {
    let lower = html.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut search_from = 0usize;
    while let Some(rel) = lower[search_from..].find("<meta") {
        let start = search_from + rel;
        let Some(end_rel) = lower[start..].find('>') else {
            break;
        };
        let tag = &html[start..start + end_rel];
        let tag_lower = &lower[start..start + end_rel];
        search_from = start + end_rel + 1;
        let attr = |name: &str| -> Option<String> {
            // Leading space so `content` does not match inside
            // the http-equiv value "content-security-policy".
            let pos = tag_lower.find(&format!(" {name}"))? + 1;
            let rest = &tag[pos + name.len()..];
            let rest = rest.trim_start();
            let rest = rest.strip_prefix('=')?.trim_start();
            let quote = rest.chars().next()?;
            if quote == '"' || quote == '\'' {
                let inner = &rest[1..];
                let end = inner.find(quote)?;
                Some(inner[..end].to_string())
            } else {
                Some(
                    rest.split_ascii_whitespace()
                        .next()
                        .unwrap_or("")
                        .to_string(),
                )
            }
        };
        if attr("http-equiv")
            .is_some_and(|v| v.eq_ignore_ascii_case("content-security-policy"))
        {
            if let Some(content) = attr("content") {
                out.push(content);
            }
        }
    }
    out
}

pub fn mint_loader_id() -> String {
    // M202 H12: random per-process seed offset.
    static SEED: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    let seed = *SEED.get_or_init(|| (veyra_core::random_u64() & ((1u64 << 39) - 1)) | (1u64 << 38));
    format!("loader-{}", seed + NEXT_LOADER_ID.fetch_add(1, Ordering::SeqCst))
}

/// Handle of a running preload thread (M46): the thread fetches
/// the scanner's requests on a forked HTTP client while the
/// engine parses. `join` waits for it (called at the start of
/// `load_subresources`); `Drop` joins too, so the thread can
/// never outlive the navigation that spawned it — if the caller
/// never joins (navigation error, early return), dropping the
/// handle still waits for the fetch batch to finish.
struct PreloadHandle {
    handle: Option<std::thread::JoinHandle<()>>,
}

impl PreloadHandle {
    fn join(&mut self) {
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for PreloadHandle {
    fn drop(&mut self) {
        self.join();
    }
}

/// Engine + branding information.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineInfo {
    pub browser_name: &'static str,
    pub engine_name: &'static str,
    pub version: &'static str,
    pub branding: &'static str,
    pub tagline: &'static str,
}

/// A JS runtime shared by the engine and the cross-realm merged
/// walk (M121 Step 1): `TabJs` holds `Rc` handles so a sandbox
/// walk can borrow the MAIN runtime mid-walk (Step 2); the
/// `RefCell` is single-threaded interior mutability — the engine
/// runs on one EngineActor thread, so a `SharedRuntime` never
/// crosses threads. `BoaRuntime` itself stays `&mut`-based; only
/// the HOLDERS changed (this step is behavior-identical).
pub(crate) type SharedRuntime = Rc<RefCell<BoaRuntime>>;

/// Per-tab JS state (M41): everything that used to be one
/// engine-global "current document" slot is now one entry per
/// tab, keyed by tab id in `Engine::js_runtimes`. All JS-side
/// state already lived inside `BoaRuntime` / `HostState`
/// (listeners, timers, observers, wrapper cache, input state,
/// time origin — see `crates/veyra-js/src/runtime.rs`); the
/// fields here are the ENGINE-side per-document state that
/// must move with it.
///
/// `runtime` is `Option` (not a bare `BoaRuntime`, unlike the
/// plan's sketch): a tab with no document yet, or whose
/// runtime construction failed, has no runtime — the old
/// `js_runtime: None` behaviour, with the construction error
/// in `js_setup_errors`.
///
/// `network_log`, `current_loader_id` and `max_touch_points`
/// SURVIVE a reload (a fresh `setup_js_for` preserves them):
/// the loader id was minted by `begin_navigation` BEFORE
/// setup runs, the touch state was set by the session before
/// navigation, and the log was already emptied by the caller.
/// Everything else is reset on every document load.
/// M211: one queued dynamic subresource load (img/script/link
/// created or re-pointed by JS after the initial load).
#[cfg(feature = "resources")]
pub(crate) struct DynLoad {
    node: NodeRef,
    /// 0 img, 1 script, 2 stylesheet, 3 inline script.
    kind: u8,
    url: String,
    inline: Option<String>,
    module: bool,
}

pub(crate) struct TabJs {
    /// The tab's JS runtime (`None` = no document yet, or
    /// construction failed — see `js_setup_errors`). Held as an
    /// `Rc` handle (M121): the merged walk borrows it while a
    /// sandbox runtime runs.
    pub(crate) runtime: Option<SharedRuntime>,
    /// M111: one Boa runtime per sandbox realm, keyed by
    /// sandbox NAME (the realm id lives in the BiDi registry
    /// server-side; the engine never needs it). Each holds its
    /// own global object but shares the tab's document state
    /// with the main runtime (`SharedDocState`); created lazily
    /// by `ensure_sandbox_runtime`, dropped with the tab.
    /// `Rc` handles (M121), same reason as `runtime` above.
    pub(crate) sandbox_runtimes: HashMap<String, SharedRuntime>,
    /// M120: one Boa runtime per dedicated worker of this
    /// tab, keyed by the engine-assigned worker id. Each holds
    /// its own global object (the worker scope) but shares the
    /// tab's document state with the main runtime
    /// (`SharedDocState`) — the same shape as `sandbox_runtimes`,
    /// keyed by id rather than name. Created by the engine from
    /// a drained `WorkerAction::Create`, dropped on
    /// `terminate()` / `close()` / navigation / tab close.
    pub(crate) worker_runtimes: HashMap<u64, WorkerRuntime>,
    /// CDP DOM node registry (M27): monotonic node ids, reset
    /// on every document load.
    pub(crate) dom_registry: DomRegistry,
    /// BiDi node store (M53): sharedId ↔ node (weak), reset on
    /// every document load — a fresh `TabJs` is built per load,
    /// so no explicit invalidation code exists.
    pub(crate) bidi_node_store: crate::bidi_nodes::BidiNodeStore,
    /// M35 geometry map: DOM node pointer → final border box
    /// in CSS px. Refreshed on every layout REBUILD by
    /// `layout_with_measurer`; shared (`Rc<RefCell>`) with
    /// the `getBoundingClientRect` layout hook installed in
    /// `setup_js_for`.
    pub(crate) geometry_map: Rc<RefCell<HashMap<usize, LayoutRect>>>,
    /// M54 image-state map: resolved image URL → load outcome
    /// for this document's `<img>` elements, populated by
    /// `load_images` (BOTH decode success AND decode/fetch
    /// failure — a failed URL is `complete`, with natural size
    /// 0). Shared (`Rc<RefCell>`) with the `complete` /
    /// `naturalWidth` / `naturalHeight` image hook installed in
    /// `setup_js_for`. Reset on every document load (a fresh
    /// `TabJs` is built per load); a `src` set AFTER load is
    /// never in the map, so its `complete` stays `false`.
    pub(crate) image_states: Rc<RefCell<HashMap<String, ImageState>>>,
    /// M37 style snapshot: DOM node pointer → computed style
    /// (`Rc`, shared with the style map). Backs the
    /// `getComputedStyle` / `checkVisibility` style hook.
    pub(crate) style_snapshot: Rc<RefCell<HashMap<usize, Rc<ComputedStyle>>>>,
    /// M219: live-style state shared with the style hook so a
    /// `<style>` inserted/updated mid-script restyles
    /// synchronously on the next `getComputedStyle` read.
    pub(crate) style_live: Rc<LiveStyle>,
    /// Active touches (M40): touch id → tracked touch,
    /// cleared on every document load.
    pub(crate) active_touches: HashMap<i64, ActiveTouch>,
    /// Run-once guard: `run_scripts` does nothing twice for
    /// the same document load. Reset by `setup_js_for`.
    pub(crate) scripts_run: bool,
    /// CDP Network log (M39): per-document records + the
    /// pending event queue, emptied on every navigation.
    pub(crate) network_log: NetworkLog,
    /// Loader id of the current document: the document
    /// request's requestId AND the loaderId of every Network
    /// event of this navigation.
    pub(crate) current_loader_id: String,
    /// Network records the JS hooks observed (`fetch()` +
    /// module imports), pushed because the hooks cannot borrow
    /// the engine; drained into `network_log` by `after_js_for`
    /// after every JS entry point (M39).
    #[cfg_attr(not(feature = "resources"), allow(dead_code))]
    pub(crate) network_sink: Rc<RefCell<Vec<NetworkFetchRecord>>>,
    /// Emulated touch-point count for
    /// `navigator.maxTouchPoints` (CDP
    /// `Emulation.setTouchEmulationEnabled`, M40). `0` =
    /// emulation off (default); `N` = on. Forwarded to the
    /// runtime in `setup_js_for` and on every toggle.
    pub(crate) max_touch_points: u32,
    /// M215: device pixel ratio (CDP deviceScaleFactor), preserved across navigations.
    pub(crate) device_pixel_ratio: f32,
    /// `Emulation.setTimezoneOverride` zone NAME (M147):
    /// `Some("America/New_York")` overrides `Date` for the
    /// tab, `None` = system local time. Preserved across
    /// runtime rebuilds (like `max_touch_points`) and
    /// forwarded in `install_runtime_hooks`.
    pub(crate) timezone_override: Option<String>,
    /// M249: the BiDi emulation store currently owns this
    /// tab's timezone / touch values (vs CDP-set), so a
    /// store reset clears them while an untouched CDP value
    /// survives setup re-apply.
    pub(crate) emulation_tz_owned: bool,
    pub(crate) emulation_touch_owned: bool,
    /// Runtime-construction failures (empty in the normal case).
    pub(crate) js_setup_errors: Vec<JsError>,
    /// M181: console log carried by a bfcache placeholder
    /// (the parked runtime kept its own; the placeholder has
    /// no runtime, so `setup_js_for` reads the preserved log
    /// from here — the M161 watermark rule).
    pub(crate) preserved_console: Vec<ConsoleEntry>,
    /// M204 H13/H15: per-sandbox console log preserved across
    /// navigation, seeded into the recreated sandbox runtime
    /// (Playwright setContent's console.debug tag is emitted
    /// in the utility world before document.write navigates).
    pub(crate) preserved_sandbox_console: HashMap<String, Vec<ConsoleEntry>>,
    /// M179: the tab's child frames (iframe Tier 1) — the
    /// shared registry + reload-detector keys. Reset on every
    /// document load (a fresh `TabJs`); the old frames are
    /// killed in `setup_js_for` Phase 2 before the old entry
    /// drops, so their `Destroyed` events carry the right ids.
    pub(crate) frames: crate::frames::FrameState,
    /// M201 H3: top document security policy.
    pub(crate) policy: veyra_core::DocumentPolicy,
    /// M211: dynamic-load bookkeeping — (node ptr, kind, url)
    /// already attempted/seeded, nodes kept alive so a ptr is
    /// never reused for a different element, and the FIFO queue
    /// processed on tick (document order = script order).
    #[cfg(feature = "resources")]
    pub(crate) dyn_seen: HashSet<(usize, u8, String)>,
    #[cfg(feature = "resources")]
    pub(crate) dyn_nodes: Vec<NodeRef>,
    #[cfg(feature = "resources")]
    pub(crate) dyn_queue: Vec<DynLoad>,
    #[cfg(feature = "resources")]
    pub(crate) dyn_seeded: bool,
}

impl TabJs {
    /// Borrow the main runtime mutably (M121): the `RefMut`
    /// lives as long as the caller holds it — same shape as
    /// the old `runtime.as_mut()`, so call sites read the same.
    /// Short-lived by construction: never hold one across a
    /// call that can borrow the same runtime again (the merged
    /// walk borrows the OTHER realm's runtime, never this one).
    pub(crate) fn runtime_mut(&self) -> Option<RefMut<'_, BoaRuntime>> {
        self.runtime.as_ref().map(|rc| rc.borrow_mut())
    }

    /// Borrow the main runtime immutably (M121): same shape as
    /// the old `runtime.as_ref()`.
    pub(crate) fn runtime_ref(&self) -> Option<Ref<'_, BoaRuntime>> {
        self.runtime.as_ref().map(|rc| rc.borrow())
    }

    /// Borrow one sandbox runtime mutably (M121).
    pub(crate) fn sandbox_mut(&self, name: &str) -> Option<RefMut<'_, BoaRuntime>> {
        self.sandbox_runtimes.get(name).map(|rc| rc.borrow_mut())
    }

    /// Borrow one sandbox runtime immutably (M121).
    pub(crate) fn sandbox_ref(&self, name: &str) -> Option<Ref<'_, BoaRuntime>> {
        self.sandbox_runtimes.get(name).map(|rc| rc.borrow())
    }
}

/// One live dedicated worker (M120): its own `BoaRuntime`
/// plus the engine-side bookkeeping the actor and the drivers
/// need. The runtime is the worker's global scope; `target_id`
/// is the CDP target id minted for this worker (see
/// `Engine::worker_target_ids`); the page-side `Worker`
/// object's host ref lives in `Engine::worker_hosts`
/// (worker id → (tab, host ref)); `onerror_reported` is the
/// M96 watermark for this runtime's `script_errors()` — how
/// many have already been handed to the worker's `onerror`
/// handler.
pub(crate) struct WorkerRuntime {
    /// `Rc` handle (M121), same reason as `TabJs::runtime`:
    /// the worker runtime is borrowed by the engine while its
    /// own callbacks run.
    pub runtime: SharedRuntime,
    pub url: String,
    pub target_id: u64,
    pub onerror_reported: usize,
}

/// A worker lifecycle / log event for the actor (M120): the
/// engine records these, the actor drains them after every
/// command (and every idle tick) and turns them into
/// `TargetEvent`s. `Created` carries the owning window realm
/// id — the BiDi `owners` value — so the BiDi server never
/// has to compute it.
#[derive(Debug, Clone)]
pub enum WorkerEvent {
    Created {
        tab_id: u64,
        worker_id: u64,
        /// The CDP target id minted for this worker.
        target_id: u64,
        url: String,
        owner_realm: String,
    },
    Destroyed {
        tab_id: u64,
        worker_id: u64,
        /// The CDP target id — carried here because the worker
        /// record (and its target id) is already gone by the
        /// time the actor drains this event.
        target_id: u64,
    },
}

/// The base of the CDP target-id space for dedicated workers
/// (M120): worker target ids are minted from here upward, so
/// they can never collide with tab ids (which the browser
/// mints from 1). The CDP server keys sessions by the raw u64
/// target id, so the partition — not just the separate
/// `worker_target_ids` map — is what keeps a worker session
/// from being mistaken for a tab session.
pub const WORKER_TARGET_ID_BASE: u64 = 1 << 40;

/// One worker as the drivers see it (M120): the engine-side
/// row the actor maps to a CDP `TargetInfo` (`type:
/// "worker"`) and the BiDi server maps to a
/// `DedicatedWorkerRealmInfo`. `browser_context_id` is the
/// OWNING tab's context — a worker target lives in its page's
/// context (Playwright detaches a target whose info lacks it).
#[derive(Debug, Clone)]
pub struct WorkerInfo {
    pub tab_id: u64,
    pub worker_id: u64,
    pub target_id: u64,
    pub url: String,
    pub browser_context_id: String,
}

/// M219: state the style hook needs to recompute styles
/// synchronously when `<style>`/`<link>` elements changed
/// since the engine's last style pass (dynamic style
/// insertion/update inside one script). Populated by
/// `computed_styles`; read by the hook closure.
pub(crate) struct LiveStyle {
    /// Fingerprint of the style/link elements at the last
    /// engine style pass.
    fingerprint: Cell<u64>,
    /// Main document root pointer at the last style pass —
    /// frame realms (different root) keep the snapshot path.
    root_ptr: Cell<usize>,
    /// Resolved URL -> fetched external sheet, as used by
    /// the last style pass.
    external: RefCell<HashMap<String, Stylesheet>>,
    /// @import-expanded inline sheets by node pointer with
    /// the source fingerprint they were expanded from.
    expanded: RefCell<HashMap<usize, (u64, Stylesheet)>>,
    viewport: Cell<(f32, f32)>,
    /// M232: emulated preferences at the last style pass,
    /// for the hook-side recompute + flush.
    scheme: Cell<ColorScheme>,
    motion: Cell<ReducedMotion>,
    /// M232: DOM-mutation generation the geometry map was
    /// last flushed at (forced-reflow bookkeeping).
    flushed_generation: Cell<u64>,
    /// M273: geometry may be stale (never laid out, viewport
    /// moved, or lite deferral) — hook flushes on read.
    layout_pending: Cell<bool>,
    quirks: Cell<bool>,
    /// M260: shared hook-side style cache, keyed by
    /// (style generation, viewport) — checked BEFORE any
    /// fingerprint walk. Holds the StyleMap (layout flush
    /// reuses it) plus a pointer map (style hook lookup).
    /// One restyle per style generation, whichever hook
    /// reads first.
    cache: RefCell<
        Option<(
            (u64, u32, u32),
            StyleMap,
            HashMap<usize, Rc<ComputedStyle>>,
        )>,
    >,
    /// M269: persistent style engine for the live flush —
    /// compiled rules + sharing cache survive across
    /// mutations, so a small DOM change restyles only the
    /// subtrees whose observable inputs changed.
    engine: RefCell<StyleEngine>,
    /// M269: last layout-flush fingerprint (DOM structure/
    /// text/attrs/state + viewport) and style entries, to
    /// skip a full layout when a mutation changed nothing
    /// layout can observe (e.g. data-* attribute writes).
    last_layout: RefCell<Option<(u64, Vec<(usize, Rc<ComputedStyle>)>)>>,
    /// M269: sheet list from the last live flush, keyed by
    /// the style-elements fingerprint — unchanged sheets
    /// skip collect+parse per mutation.
    last_sheets: RefCell<Option<(u64, Vec<(Stylesheet, veyra_style::Origin)>)>>,
}

impl LiveStyle {
    fn new() -> Rc<Self> {
        Rc::new(LiveStyle {
            fingerprint: Cell::new(0),
            root_ptr: Cell::new(0),
            external: RefCell::new(HashMap::new()),
            expanded: RefCell::new(HashMap::new()),
            viewport: Cell::new((1280.0, 720.0)),
            scheme: Cell::new(ColorScheme::Light),
            motion: Cell::new(ReducedMotion::NoPreference),
            flushed_generation: Cell::new(0),
            layout_pending: Cell::new(true),
            quirks: Cell::new(false),
            cache: RefCell::new(None),
            engine: RefCell::new(StyleEngine::new()),
            last_layout: RefCell::new(None),
            last_sheets: RefCell::new(None),
        })
    }
}

/// M219: fingerprint of a parsed sheet (for expanded-import
/// cache validation).
fn sheet_fingerprint(sheet: &Stylesheet) -> u64 {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let mut h = DefaultHasher::new();
    sheet.to_css().hash(&mut h);
    h.finish()
}

/// M219: fingerprint of the document's `<style>`/`<link>`
/// elements (text, href, disabled/media/type) — changes
/// exactly when dynamic style insertion/update/removal
/// would change the author sheets.
fn style_elements_fingerprint(root: &NodeRef) -> u64 {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let mut h = DefaultHasher::new();
    for node in veyra_dom::descendants_inclusive(root) {
        let borrowed = node.borrow();
        if !borrowed.is_element() {
            continue;
        }
        let Some(tag) = borrowed.tag_name().map(|t| t.to_ascii_lowercase()) else {
            continue;
        };
        if tag == "style" {
            "style".hash(&mut h);
            borrowed.get_attribute("disabled").hash(&mut h);
            borrowed.get_attribute("media").hash(&mut h);
            borrowed.get_attribute("type").hash(&mut h);
            drop(borrowed);
            veyra_dom::text_content(&node).hash(&mut h);
            // M269: CSSOM insertRule changes the sheet
            // without changing text — hash materialization.
            if let Some(state) = veyra_style::sheet_state_of(&node) {
                if state.borrow().cssom_mutated {
                    veyra_css::cssom::SheetState::materialize(&state)
                        .to_css()
                        .hash(&mut h);
                }
            }
        } else if tag == "link" {
            let rel = borrowed.get_attribute("rel").unwrap_or("");
            if rel.split_ascii_whitespace().any(|r| r.eq_ignore_ascii_case("stylesheet")) {
                "link".hash(&mut h);
                borrowed.get_attribute("href").hash(&mut h);
                borrowed.get_attribute("disabled").hash(&mut h);
                borrowed.get_attribute("media").hash(&mut h);
            }
        }
    }
    h.finish()
}

/// M232: synchronous style recompute from the live DOM,
/// for the layout flush and (M260) the shared style cache.
fn live_style_map(
    live: &LiveStyle,
    root: &NodeRef,
    doc_url: &str,
    policy: &veyra_core::DocumentPolicy,
    sheets_fp: u64,
) -> StyleMap {
    if let Some((fp, sheets)) = &*live.last_sheets.borrow() {
        if *fp == sheets_fp {
            let doc = veyra_dom::Document {
                root: root.clone(),
                quirks_mode: live.quirks.get(),
                url: Some(doc_url.to_string()),
            };
            let mut engine = live.engine.borrow_mut();
            engine.set_inline_style_attr_allowed(policy.allows_inline_style_attr());
            let (w, h) = live.viewport.get();
            let _ = engine.set_viewport(
                Viewport::new(w, h)
                    .with_color_scheme(live.scheme.get())
                    .with_reduced_motion(live.motion.get()),
            );
            engine.set_stylesheets(sheets.clone());
            engine.mark_dirty();
            return engine.compute(&doc);
        }
    }
    let doc = veyra_dom::Document {
        root: root.clone(),
        quirks_mode: live.quirks.get(),
        url: Some(doc_url.to_string()),
    };
    let mut sheets: Vec<(Stylesheet, veyra_style::Origin)> =
        vec![(user_agent_stylesheet(), veyra_style::Origin::UserAgent)];
    for sheet in collect_author_stylesheets_ordered(&doc) {
        match sheet {
            AuthorSheet::Inline { sheet, nonce, node } => {
                if policy.allows_inline_style_elem(nonce.as_deref()) {
                    let sheet = match live.expanded.borrow().get(&node) {
                        Some((fp, expanded)) if *fp == sheet_fingerprint(&sheet) => {
                            expanded.clone()
                        }
                        _ => sheet,
                    };
                    sheets.push((sheet, veyra_style::Origin::Author));
                }
            }
            AuthorSheet::External(ext) => {
                let (w, h) = live.viewport.get();
                if !media_applies(&ext.media, &Viewport::new(w, h)) {
                    continue;
                }
                let resolved = parse_url(&document_base_url(&doc, doc_url))
                    .ok()
                    .and_then(|b| b.resolve(&ext.href).ok())
                    .map(|u| u.to_display())
                    .or_else(|| parse_url(&ext.href).ok().map(|u| u.to_display()));
                // M239: a CSSOM-mutated link sheet materializes
                // live (its @imports re-expand at the next
                // entry point; this synchronous query may miss
                // imported rules — recorded remainder).
                let mutated_sheet = veyra_dom::descendants_inclusive(root)
                    .into_iter()
                    .find(|n| Rc::as_ptr(n) as usize == ext.node)
                    .and_then(|n| veyra_style::sheet_state_of(&n))
                    .filter(|state| state.borrow().cssom_mutated)
                    .map(|state| {
                        veyra_css::cssom::SheetState::materialize(&state)
                    });
                if let Some(sheet) = mutated_sheet {
                    sheets.push((sheet, veyra_style::Origin::Author));
                } else if let Some(url) = resolved {
                    if let Some(sheet) = live.external.borrow().get(&url) {
                        sheets.push((sheet.clone(), veyra_style::Origin::Author));
                    }
                }
            }
            // M239: adopted constructed sheets (already
            // materialized/media-wrapped by collect).
            AuthorSheet::Adopted(sheet) => {
                sheets.push((sheet, veyra_style::Origin::Author));
            }
        }
    }
    // M269: reuse the persistent engine (sheets fingerprint
    // inside decides recompile vs sharing-cache hits).
    let mut engine = live.engine.borrow_mut();
    engine.set_inline_style_attr_allowed(policy.allows_inline_style_attr());
    let (w, h) = live.viewport.get();
    let _ = engine.set_viewport(
        Viewport::new(w, h)
            .with_color_scheme(live.scheme.get())
            .with_reduced_motion(live.motion.get()),
    );
    *live.last_sheets.borrow_mut() = Some((sheets_fp, sheets.clone()));
    engine.set_stylesheets(sheets);
    engine.mark_dirty();
    engine.compute(&doc)
}

/// M269: layout-observable DOM fingerprint. data-* attrs
/// are excluded (only observable via CSS, which the style
/// comparison covers); everything else layout reads —
/// structure, text, attrs, control state, shadow trees —
/// is hashed.
fn layout_dom_fingerprint(root: &NodeRef, viewport: (f32, f32)) -> u64 {
    // Fx-style multiply-xor: SipHash (DefaultHasher) over
    // every attr/text made the skip check itself a flush
    // cost (M260 check 6 ratio).
    #[inline]
    fn mix(h: u64, v: u64) -> u64 {
        (h.rotate_left(5) ^ v).wrapping_mul(0x517cc1b727220a95)
    }
    fn hash_str(h: u64, s: &str) -> u64 {
        let mut h = mix(h, s.len() as u64);
        for chunk in s.as_bytes().chunks(8) {
            let mut buf = [0u8; 8];
            buf[..chunk.len()].copy_from_slice(chunk);
            h = mix(h, u64::from_le_bytes(buf));
        }
        h
    }
    fn walk(node: &NodeRef, mut h: u64) -> u64 {
        let (n_children, shadow) = {
            let b = node.borrow();
            match &b.kind {
                veyra_dom::NodeKind::Element(data) => {
                    h = hash_str(h, &data.tag);
                    for a in &data.attributes {
                        if a.name.starts_with("data-") {
                            continue;
                        }
                        h = hash_str(h, &a.name);
                        h = hash_str(h, &a.value);
                    }
                    h = mix(h, veyra_dom::validity::pseudo_signature(node) as u64);
                }
                veyra_dom::NodeKind::Text(t) => {
                    h = mix(h, 1);
                    h = hash_str(h, t);
                }
                _ => {
                    h = mix(h, 2);
                }
            }
            (b.children.len(), b.shadow_root.clone())
        };
        h = mix(h, n_children as u64);
        for i in 0..n_children {
            let c = node.borrow().children[i].clone();
            h = walk(&c, h);
        }
        if let Some(sr) = shadow {
            h = mix(h, 3);
            h = walk(&sr, h);
        }
        h
    }
    let h = mix(viewport.0.to_bits() as u64, viewport.1.to_bits() as u64);
    walk(root, h)
}

/// M260: ensure the shared style cache holds the map for
/// `style_generation` + current viewport, recomputing (and
/// only then walking the style-element fingerprint, kept
/// for the engine-pass comparison) on a miss. Returns true
/// when the cache now matches.
fn ensure_style_cache(
    live: &LiveStyle,
    root: &NodeRef,
    doc_url: &str,
    policy: &veyra_core::DocumentPolicy,
    style_generation: u64,
) {
    let (vw, vh) = live.viewport.get();
    let key = (style_generation, vw.to_bits(), vh.to_bits());
    {
        let cache = live.cache.borrow();
        if matches!(&*cache, Some((cached, _, _)) if *cached == key) {
            return;
        }
    }
    // Generation moved: fingerprint walk happens here, once
    // per generation — never on a cache hit (M260).
    let fp = style_elements_fingerprint(root);
    let map = live_style_map(live, root, doc_url, policy, fp);
    let by_ptr = map
        .entries
        .iter()
        .map(|(node, style)| (Rc::as_ptr(node) as usize, Rc::clone(style)))
        .collect();
    *live.cache.borrow_mut() = Some((key, map, by_ptr));
}

impl TabJs {
    /// A fresh entry with no runtime (a tab that was created
    /// but never navigated). The loader id is minted here, as
    /// `Engine::new` used to mint one engine-global id.
    fn new_empty() -> Self {
        TabJs {
            runtime: None,
            sandbox_runtimes: HashMap::new(),
            worker_runtimes: HashMap::new(),
            dom_registry: DomRegistry::new(),
            bidi_node_store: crate::bidi_nodes::BidiNodeStore::new(),
            geometry_map: Rc::new(RefCell::new(HashMap::new())),
            image_states: Rc::new(RefCell::new(HashMap::new())),
            style_snapshot: Rc::new(RefCell::new(HashMap::new())),
            style_live: LiveStyle::new(),
            active_touches: HashMap::new(),
            scripts_run: false,
            network_log: NetworkLog::new(),
            current_loader_id: mint_loader_id(),
            network_sink: Rc::new(RefCell::new(Vec::new())),
            max_touch_points: 0,
            device_pixel_ratio: 1.0,
            timezone_override: None,
            emulation_tz_owned: false,
            emulation_touch_owned: false,
            js_setup_errors: Vec::new(),
            preserved_console: Vec::new(),
            preserved_sandbox_console: HashMap::new(),
            frames: crate::frames::FrameState::new(),
            policy: veyra_core::DocumentPolicy::default(),
            #[cfg(feature = "resources")]
            dyn_seen: HashSet::new(),
            #[cfg(feature = "resources")]
            dyn_nodes: Vec::new(),
            #[cfg(feature = "resources")]
            dyn_queue: Vec::new(),
            #[cfg(feature = "resources")]
            dyn_seeded: false,
        }
    }
}

/// Navigation milestones the engine reports to a shell (M44):
/// coarse lifecycle points, fired synchronously while the
/// navigation is still in flight — the shell (DevTools actor)
/// turns them into CDP/BiDi lifecycle events AS they happen,
/// instead of only in the burst after the navigate reply.
/// `Started` fires at the START of a navigation (the URL is
/// the REQUESTED input, pre-redirect — Chrome-faithful);
/// `DomContentLoaded` fires after the document is parsed and
/// the JS runtime is set up, BEFORE subresources (early DCL —
/// see `load_html`; stylesheets do NOT block it in Veyra).
/// `DocumentNetwork` fires when the document fetch completes
/// — BEFORE `load_html` (and therefore before the commit):
/// Playwright requires the document's `requestWillBeSent`
/// BEFORE the commit. Its `Frame` sets a pending document on
/// the request and clears it on commit; an evaluation started
/// after DCL is killed (`_setPendingDocument` →
/// `invalidateNonStallingEvaluations`) if the request arrives
/// later — without this, `page.title()` right after a
/// `goto(waitUntil: 'domcontentloaded')` falls back to
/// `Loading <url>` (proven by the failing gate run + the
/// driver audit in LOAD_LATENCY_EVALUATION.md §9). The events
/// are DRAINED from the network log when fired (the post-call
/// drain must not re-broadcast them), and the body record is
/// re-stored afterwards (`record_document_body`).
/// The `load` milestone is NOT here: it is emitted by the
/// actor from the navigate reply, exactly as before.

/// M245: one automation-broker event (BiDi user prompt /
/// script channel). The actor installs the sink that maps
/// these onto its `TargetEvent` broadcast; the engine only
/// knows tab + user-context ids.
#[derive(Debug, Clone)]
pub enum BrokerEvent {
    PromptOpened {
        tab_id: u64,
        context_id: String,
        kind: String,
        message: String,
        default_value: Option<String>,
    },
    PromptClosed {
        tab_id: u64,
        context_id: String,
        accepted: bool,
        user_text: Option<String>,
    },
    ScriptMessage {
        tab_id: u64,
        context_id: String,
        channel: String,
        data: serde_json::Value,
    },
}

/// M245: shared broker between the engine thread (JS dialog
/// bindings block here) and the BiDi server tasks
/// (`handleUserPrompt` resolves here — it cannot go through
/// the actor command queue, which is blocked inside the
/// very evaluate that opened the prompt; same reason the
/// network pause decision bypasses the queue). Prompts only
/// block while `enabled` (a BiDi session subscribed to
/// userPromptOpened); otherwise dialogs auto-dismiss as
/// before. The wait is bounded so a prompt with no handler
/// never hangs the session forever.
pub struct AutomationBroker {
    enabled: AtomicBool,
    pending: Mutex<HashMap<u64, mpsc::Sender<(bool, Option<String>)>>>,
    sink: Mutex<Option<Arc<dyn Fn(BrokerEvent) + Send + Sync>>>,
}

impl AutomationBroker {
    pub fn new() -> Self {
        AutomationBroker {
            enabled: AtomicBool::new(false),
            pending: Mutex::new(HashMap::new()),
            sink: Mutex::new(None),
        }
    }

    pub fn set_sink(&self, sink: Arc<dyn Fn(BrokerEvent) + Send + Sync>) {
        *self.sink.lock().unwrap_or_else(|e| e.into_inner()) = Some(sink);
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::SeqCst);
    }

    fn emit(&self, event: BrokerEvent) {
        let sink = self
            .sink
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(sink) = sink {
            sink(event);
        }
    }

    /// Open a prompt on `tab_id` and block for the decision.
    /// `None` = not enabled (auto-dismiss). On timeout the
    /// prompt is dismissed and the closed event still fires.
    pub fn open_prompt(
        &self,
        tab_id: u64,
        context_id: &str,
        kind: &str,
        message: &str,
        default_value: Option<&str>,
    ) -> Option<(bool, Option<String>)> {
        if !self.enabled.load(Ordering::SeqCst) {
            return None;
        }
        let (tx, rx) = mpsc::channel();
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(tab_id, tx);
        self.emit(BrokerEvent::PromptOpened {
            tab_id,
            context_id: context_id.to_string(),
            kind: kind.to_string(),
            message: message.to_string(),
            default_value: default_value.map(|d| d.to_string()),
        });
        let decision = rx
            .recv_timeout(Duration::from_secs(5))
            .unwrap_or((false, None));
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&tab_id);
        self.emit(BrokerEvent::PromptClosed {
            tab_id,
            context_id: context_id.to_string(),
            accepted: decision.0,
            user_text: decision.1.clone(),
        });
        Some(decision)
    }

    /// Resolve the pending prompt on `tab_id`. `false` when
    /// no prompt is open there (BiDi `no such alert`).
    pub fn handle_prompt(
        &self,
        tab_id: u64,
        accepted: bool,
        user_text: Option<String>,
    ) -> bool {
        let tx = self
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&tab_id);
        match tx {
            Some(tx) => tx.send((accepted, user_text)).is_ok(),
            None => false,
        }
    }

    pub fn script_message(
        &self,
        tab_id: u64,
        context_id: &str,
        channel: String,
        data: serde_json::Value,
    ) {
        self.emit(BrokerEvent::ScriptMessage {
            tab_id,
            context_id: context_id.to_string(),
            channel,
            data,
        });
    }
}

impl Default for AutomationBroker {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone)]
pub enum NavigationMilestone {
    Started { loader_id: String, url: String },
    /// A navigation COMMITTED (M98): the document response was
    /// received and the load will proceed — the loader id is
    /// known and the url is the FINAL one (post-redirect),
    /// unlike Started's requested url. Fired from the engine's
    /// commit point, before parsing begins. A navigation that
    /// FAILS (fetch error, MIME refusal) never fires this —
    /// only Started. The actor maps it to
    /// `TargetEvent::NavigationCommitted`.
    Committed { loader_id: String, url: String },
    DomContentLoaded { loader_id: String, url: String },
    DocumentNetwork { events: Vec<NetworkEvent> },
    /// Subresource network events fired live (M50): the
    /// `requestWillBeSent` events recorded before the loader
    /// consults the interception hook. The actor maps this to the
    /// same `TargetEvent::NetworkEvents` as `DocumentNetwork` —
    /// the variant exists so the engine can fire subresource
    /// starts without implying they are the document triplet.
    NetworkEvents { events: Vec<NetworkEvent> },
    /// M245: a navigation became a download (attachment /
    /// non-HTML response under an allowing download
    /// behavior, or denied). `filepath` is where the body
    /// was written (`None` when denied / write failed).
    DownloadWillBegin { url: String, filename: String },
    DownloadEnd {
        url: String,
        filename: String,
        filepath: Option<String>,
        complete: bool,
    },
}

/// A navigation-milestone sink, installed by a shell around
/// one navigation (`set_navigation_hook`) and cleared
/// immediately after. `FnMut` — the actor's closure sends
/// into its event broadcast.
pub type NavigationHook = Box<dyn FnMut(NavigationMilestone)>;

/// One navigation-history entry as the CDP surface sees it
/// (M52: `Page.getNavigationHistory`). `id` IS the history
/// index — a documented simplification (same class as M27's
/// nodeId==backendNodeId): indices ≤ current never shift,
/// because `push` truncates only AFTER the current index,
/// and forward entries disappear exactly when a new
/// navigation lands, which is the correct behaviour.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryEntryView {
    pub id: u64,
    pub url: String,
    pub title: String,
}

/// The embeddable engine.
/// M214: automation-visible events the page produced outside
/// a protocol command (popup creation, file-chooser open).
/// The actor drains these after every command and on every
/// tick, broadcasting CDP/BiDi events to subscribers.
#[derive(Debug, Clone)]
pub enum AutomationEvent {
    PopupCreated { tab_id: u64 },
    FileChooserOpened {
        tab_id: u64,
        frame_id: Option<u64>,
        node: NodeRef,
        multiple: bool,
    },
}

/// M245: extra request headers by scope. Later scopes win
/// per header name (navigable > userContext > global).
#[derive(Debug, Default)]
pub struct ExtraHeaders {
    pub global: Vec<(String, String)>,
    pub by_context: HashMap<String, Vec<(String, String)>>,
    pub by_tab: HashMap<u64, Vec<(String, String)>>,
}

impl ExtraHeaders {
    pub fn resolve(&self, tab_id: Option<u64>, context: &str) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = Vec::new();
        let mut apply = |headers: &[(String, String)]| {
            for (name, value) in headers {
                out.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
                out.push((name.clone(), value.clone()));
            }
        };
        apply(&self.global);
        if let Some(h) = self.by_context.get(context) {
            apply(h);
        }
        if let Some(h) = tab_id.and_then(|t| self.by_tab.get(&t)) {
            apply(h);
        }
        out
    }
}


/// M249: BiDi emulation feature (1a scope).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmulationFeature {
    Timezone,
    Locale,
    UserAgent,
    Touch,
    Orientation,
    ScreenSettings,
    Geolocation,
    MediaFeatures,
    NetworkConditions,
    Scripting,
}

/// M250: geolocation override value (coordinates XOR error,
/// per spec). Accuracy defaults to 1 at dispatch.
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

/// M250: media-features override. The style engine honestly
/// evaluates exactly two of the 29 spec features
/// (`prefers-color-scheme`, `prefers-reduced-motion` —
/// verified in `veyra-css/src/media.rs`); dispatch rejects
/// any other non-null feature as `unsupported operation`
/// all-or-nothing, so only these two can ever be stored.
/// `None` per feature = engine/CDP default for that feature.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MediaFeaturesOverride {
    pub color_scheme: Option<ColorScheme>,
    pub reduced_motion: Option<ReducedMotion>,
}

/// M249: one emulation override value.
#[derive(Debug, Clone, PartialEq)]
pub enum EmulationValue {
    Text(String),
    Touch(u32),
    ScreenArea(u32, u32),
    Geolocation(GeolocationOverride),
    MediaFeatures(MediaFeaturesOverride),
    /// M250: network conditions — BiDi spec has offline
    /// only (no latency/throughput throttling on the wire).
    Offline(bool),
    /// M250: scripting enabled flag (`false` stored,
    /// `null` resets the scope; `true` is invalid per spec).
    Scripting(bool),
}

/// M249: one scoped emulation entry set. Precedence
/// contexts > userContexts > global; a null set removes
/// that scope's entry and resolution falls back. Entries
/// carry the owning BiDi session so session end cleans up
/// exactly its own overrides.
#[derive(Debug)]
pub struct ScopedEmulation<T> {
    global: Option<(T, Option<String>)>,
    by_context: HashMap<String, (T, Option<String>)>,
    by_tab: HashMap<u64, (T, Option<String>)>,
}

impl<T> Default for ScopedEmulation<T> {
    fn default() -> Self {
        ScopedEmulation {
            global: None,
            by_context: HashMap::new(),
            by_tab: HashMap::new(),
        }
    }
}

impl<T: Clone> ScopedEmulation<T> {
    pub fn resolve(&self, tab_id: Option<u64>, context: &str) -> Option<T> {
        if let Some((v, _)) = tab_id.and_then(|t| self.by_tab.get(&t)) {
            return Some(v.clone());
        }
        if let Some((v, _)) = self.by_context.get(context) {
            return Some(v.clone());
        }
        self.global.as_ref().map(|(v, _)| v.clone())
    }

    fn set(
        &mut self,
        value: Option<T>,
        contexts: Option<&[u64]>,
        user_contexts: Option<&[String]>,
        owner: Option<&str>,
    ) {
        let entry = value.map(|v| (v, owner.map(|o| o.to_string())));
        if let Some(tabs) = contexts {
            for tab in tabs {
                match &entry {
                    Some(e) => {
                        self.by_tab.insert(*tab, e.clone());
                    }
                    None => {
                        self.by_tab.remove(tab);
                    }
                }
            }
        } else if let Some(ctxs) = user_contexts {
            for ctx in ctxs {
                match &entry {
                    Some(e) => {
                        self.by_context.insert(ctx.clone(), e.clone());
                    }
                    None => {
                        self.by_context.remove(ctx);
                    }
                }
            }
        } else {
            self.global = entry;
        }
    }

    fn clear_session(&mut self, session: &str) {
        if self.global.as_ref().is_some_and(|(_, o)| o.as_deref() == Some(session)) {
            self.global = None;
        }
        self.by_context.retain(|_, (_, o)| o.as_deref() != Some(session));
        self.by_tab.retain(|_, (_, o)| o.as_deref() != Some(session));
    }

    fn prune_tab(&mut self, tab_id: u64) {
        self.by_tab.remove(&tab_id);
    }

    fn prune_context(&mut self, context: &str) {
        self.by_context.remove(context);
    }
}

/// M249: the emulation store 1b reuses. One scoped set per
/// feature; resolution is per tab + its user context.
#[derive(Debug, Default)]
pub struct EmulationStore {
    pub timezone: ScopedEmulation<String>,
    pub locale: ScopedEmulation<String>,
    pub user_agent: ScopedEmulation<String>,
    pub touch: ScopedEmulation<u32>,
    pub orientation: ScopedEmulation<String>,
    pub screen: ScopedEmulation<(u32, u32)>,
    pub geolocation: ScopedEmulation<GeolocationOverride>,
    pub media: ScopedEmulation<MediaFeaturesOverride>,
    pub network: ScopedEmulation<bool>,
    pub scripting: ScopedEmulation<bool>,
}

/// M249: resolved emulation for one tab.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct ResolvedEmulation {
    pub timezone: Option<String>,
    pub locale: Option<String>,
    pub user_agent: Option<String>,
    pub touch: Option<u32>,
    pub orientation: Option<String>,
    pub screen: Option<(u32, u32)>,
    pub geolocation: Option<GeolocationOverride>,
    pub media: Option<MediaFeaturesOverride>,
    pub network_offline: Option<bool>,
    pub scripting: Option<bool>,
}

impl EmulationStore {
    pub fn resolve(&self, tab_id: Option<u64>, context: &str) -> ResolvedEmulation {
        ResolvedEmulation {
            timezone: self.timezone.resolve(tab_id, context),
            locale: self.locale.resolve(tab_id, context),
            user_agent: self.user_agent.resolve(tab_id, context),
            touch: self.touch.resolve(tab_id, context),
            orientation: self.orientation.resolve(tab_id, context),
            screen: self.screen.resolve(tab_id, context),
            geolocation: self.geolocation.resolve(tab_id, context),
            media: self.media.resolve(tab_id, context),
            network_offline: self.network.resolve(tab_id, context),
            scripting: self.scripting.resolve(tab_id, context),
        }
    }

    /// Wire headers an override contributes: User-Agent and
    /// Accept-Language, only while the override is set (the
    /// net default UA / no Accept-Language otherwise —
    /// recorded partial).
    pub fn headers(&self, tab_id: Option<u64>, context: &str) -> Vec<(String, String)> {
        let resolved = self.resolve(tab_id, context);
        let mut out = Vec::new();
        if let Some(ua) = resolved.user_agent {
            out.push(("user-agent".to_string(), ua));
        }
        if let Some(locale) = resolved.locale {
            let value = match locale.split_once('-') {
                Some((base, _)) => format!("{locale},{base};q=0.9"),
                None => locale,
            };
            out.push(("accept-language".to_string(), value));
        }
        out
    }

    fn clear_session(&mut self, session: &str) {
        self.timezone.clear_session(session);
        self.locale.clear_session(session);
        self.user_agent.clear_session(session);
        self.touch.clear_session(session);
        self.orientation.clear_session(session);
        self.screen.clear_session(session);
        self.geolocation.clear_session(session);
        self.media.clear_session(session);
        self.network.clear_session(session);
        self.scripting.clear_session(session);
    }

    fn prune_tab(&mut self, tab_id: u64) {
        self.timezone.prune_tab(tab_id);
        self.locale.prune_tab(tab_id);
        self.user_agent.prune_tab(tab_id);
        self.touch.prune_tab(tab_id);
        self.orientation.prune_tab(tab_id);
        self.screen.prune_tab(tab_id);
        self.geolocation.prune_tab(tab_id);
        self.media.prune_tab(tab_id);
        self.network.prune_tab(tab_id);
        self.scripting.prune_tab(tab_id);
    }

    fn prune_context(&mut self, context: &str) {
        self.timezone.prune_context(context);
        self.locale.prune_context(context);
        self.user_agent.prune_context(context);
        self.touch.prune_context(context);
        self.orientation.prune_context(context);
        self.screen.prune_context(context);
        self.geolocation.prune_context(context);
        self.media.prune_context(context);
        self.network.prune_context(context);
        self.scripting.prune_context(context);
    }
}

/// M245: download filename from Content-Disposition, else
/// the URL's last path segment, else "download". Path
/// separators are stripped (a server must not choose where
/// on disk the file lands).
fn download_filename(resp: &HttpResponse) -> String {
    if let Some(cd) = resp.header("content-disposition") {
        for part in cd.split(';') {
            let part = part.trim();
            if let Some(value) = part.strip_prefix("filename=") {
                let name = value.trim().trim_matches('"');
                let name = name.rsplit(['/', '\\']).next().unwrap_or(name);
                if !name.is_empty() {
                    return name.to_string();
                }
            }
        }
    }
    let path = resp
        .final_url
        .split(['?', '#'])
        .next()
        .unwrap_or(&resp.final_url);
    let last = path.rsplit('/').next().unwrap_or("");
    if last.is_empty() {
        "download".to_string()
    } else {
        last.to_string()
    }
}

/// M245: write a download body, uniquifying the name.
fn write_download(folder: &str, filename: &str, body: &[u8]) -> std::io::Result<String> {
    std::fs::create_dir_all(folder)?;
    let mut path = std::path::Path::new(folder).join(filename);
    let mut n = 1;
    while path.exists() {
        let stem = std::path::Path::new(filename)
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| filename.to_string());
        let ext = std::path::Path::new(filename)
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy()))
            .unwrap_or_default();
        path = std::path::Path::new(folder).join(format!("{stem} ({n}){ext}"));
        n += 1;
    }
    std::fs::write(&path, body)?;
    Ok(path.to_string_lossy().to_string())
}

/// M245: merge extra headers over a request's own headers
/// (extra wins per name, like Puppeteer's
/// setExtraHTTPHeaders overriding page headers).
fn merge_extra_headers(
    headers: &[(String, String)],
    extra: &[(String, String)],
) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = headers
        .iter()
        .filter(|(n, _)| !extra.iter().any(|(e, _)| e.eq_ignore_ascii_case(n)))
        .cloned()
        .collect();
    out.extend(extra.iter().cloned());
    out
}

/// M245: one `browser.setDownloadBehavior` entry.
#[derive(Debug, Clone)]
pub struct DownloadBehavior {
    /// "allowed" | "denied" | "default".
    pub behavior: String,
    pub destination_folder: Option<String>,
}

pub struct Engine {
    browser: CoreBrowser,
    style_engine: StyleEngine,
    style_map: Option<StyleMap>,
    style_doc_ptr: usize,
    layout_engine: LayoutEngine,
    paint_engine: PaintEngine,
    /// Which tab the paint engine's canvas-bitmap map
    /// currently reflects (M85): `None` until the first paint.
    /// `paint()` re-snapshots from the newly-active tab's
    /// runtime whenever the active tab changes — a bare tab
    /// switch (CDP `Target.activateTarget` etc.) goes through
    /// no engine hook, so the map is re-synced lazily here
    /// instead of at switch time.
    canvas_tab: Option<u64>,
    /// Lazily created on first composite; `None` until then.
    compositor: Option<Compositor>,
    /// Set when style/layout/paint invalidation must rebuild layers.
    compositor_dirty: bool,
    /// M223: re-entrancy guard for the container-size feedback
    /// relayout (one extra style+layout pass, never a loop).
    container_feedback: bool,
    /// M235: last host mouse position (movementX/Y delta).
    last_mouse_pos: Option<(f64, f64)>,
    /// M264: current :hover / :active chains (target +
    /// ancestors), so a mouse move can clear the old chain.
    hover_chain: Vec<NodeRef>,
    active_chain: Vec<NodeRef>,
    /// Owned HTTP client (real `HyperClient` with the `network`
    /// feature, `NullClient` without it or when client construction
    /// fails). Built once; every fetch blocks on its runtime.
    /// Shared (`Rc<RefCell>`) with the resource loader (M8) and
    /// with the `fetch()` hook, so `set_http_client` swaps the
    /// client for navigation, subresources and `fetch()` at once.
    http_client: Rc<RefCell<Box<dyn HttpClient>>>,
    /// M208 A200-M5: one resource loader PER BROWSER CONTEXT
    /// (was one global loader for every tab: stats, errors and
    /// the bytes_loaded cap leaked across contexts). Each
    /// context loader sits on a forked client when the client
    /// can fork (cookie jar/cache still shared via Arc inside
    /// the client, so M42 isolation is unchanged); test
    /// doubles that cannot fork share the engine client Rc,
    /// exactly the old behaviour. Per-document stats/errors
    /// reset at every load of that context's tab.
    resource_loaders: RefCell<HashMap<String, Rc<RefCell<ResourceLoader>>>>,
    /// Loader caps applied to every context loader, existing
    /// and future (set_max_resources / set_max_resource_bytes).
    loader_max_resources: usize,
    loader_max_bytes_per_resource: usize,
    /// M46 preload thread handle (if a preload is running for the
    /// current navigation): the scanner's requests are being
    /// fetched on a forked client while the engine parses.
    /// `load_subresources` takes + joins it at its start, before
    /// batch 1 — so the cache is warm before the loader fetches
    /// (and no URL is fetched twice). `None` when no preload is
    /// running (resources off, empty scan, fork refused).
    preload: Option<PreloadHandle>,
    /// Per-Engine decoded-image cache (shared across navigations
    /// until `clear_data`).
    image_cache: Rc<RefCell<ImageCache>>,
    /// Fetched external stylesheets, per browser context
    /// (context → URL → parsed sheet), for interleaving into
    /// the author sheets in document order. Keyed by context
    /// (M42): a sheet fetched under context A's cookies must
    /// not leak into a page of context B. Each per-context map
    /// is capped (M47 Phase 3: 64 entries / 32 MiB of source
    /// per context — the loader's own caps, so a single
    /// loadable document can never evict its own sheets).
    fetched_sheets: HashMap<String, CappedMap<String, Stylesheet>>,
    /// M213: inline `<style>` sheets with @imports expanded,
    /// keyed by style-element node pointer. Rebuilt per
    /// navigation in `load_subresources`; `computed_styles`
    /// substitutes the expanded sheet for the raw inline one.
    inline_expanded_sheets: HashMap<usize, (u64, Stylesheet)>,
    /// Fetched external scripts, per browser context
    /// (context → URL → source), for `run_scripts`
    /// (`collect_scripts_with_sources`). Keyed by context (M42),
    /// same reason as `fetched_sheets`; capped the same way
    /// (M47 Phase 3).
    script_sources: HashMap<String, CappedMap<String, String>>,
    /// Clipboard stores (M147): one in-memory text per
    /// browser context (context id → shared `Rc`), installed
    /// into every fresh runtime of the context in
    /// `install_runtime_hooks` — the `fetched_sheets` shape,
    /// keyed by context (M42) so a copied string never leaks
    /// into a page of another context. Uncapped (a single
    /// short string); the entry lives as long as the engine.
    clipboard_stores: HashMap<String, Rc<RefCell<ClipboardStore>>>,
    /// Web Storage areas (M49): one `StorageMaps` for the whole
    /// engine — `localStorage` keyed by browser context + origin,
    /// `sessionStorage` by tab + origin. Shared (`Rc<RefCell>`)
    /// with the per-tab storage hooks installed in
    /// `setup_js_for`, so a store survives navigation and tab
    /// switches and dies on context dispose / tab close /
    /// `clear_data`. In-memory only (same as cookies and the
    /// HTTP cache).
    storage_maps: Rc<RefCell<StorageMaps>>,
    /// IndexedDB databases (M51): one `IdbMaps` for the whole
    /// engine — keyed by browser context + origin. Shared
    /// (`Rc<RefCell>`) with the per-tab hooks installed in
    /// `setup_js_for`, so a database survives navigation and
    /// tab close and dies on context dispose / `clear_data`.
    /// In-memory only (same as cookies and the HTTP cache).
    idb_maps: Rc<RefCell<IdbMaps>>,
    /// M261: Cache Storage partitions (context + origin).
    cache_maps: Rc<RefCell<CacheMaps>>,
    /// M270: service-worker store (registrations + disk
    /// caches when a profile dir is set).
    sw_store: Rc<RefCell<SwStore>>,
    /// History state per tab (M57): tab id → one entry per
    /// history entry (`None` = no state, reads as `null`).
    /// Owned by the `Engine` (NOT a `HistoryEntry` field —
    /// veyra-core must not depend on Boa values — and NOT in
    /// `TabJs`, which is rebuilt per load). Synced to the
    /// history length in `setup_js_for`; `pushState` /
    /// `replaceState` extend it in the `after_js_for` drain.
    /// Plain (not shared): only the engine reads/writes it.
    history_states: HashMap<u64, Vec<Option<IdbValue>>>,
    /// M203 A200-H8: per-tab `History::dropped_total` last
    /// reconciled into `history_states` — when the entry cap
    /// drops oldest entries, the parallel state vector must
    /// drop the same count from its front or states shift
    /// onto the wrong entries.
    history_states_dropped: HashMap<u64, usize>,
    /// Resources loaded for the current document (successes only;
    /// failures are in `resource_errors`).
    loaded_resources: Vec<LoadedResource>,
    /// Module sources fetched by the module loader during
    /// `run_scripts` (M10): the hook pushes each `LoadedResource`
    /// here because it cannot borrow `Engine`; `run_scripts`
    /// drains the sink into `loaded_resources` afterwards, so
    /// module sources count in the M8 accounting.
    module_resources: Rc<RefCell<Vec<LoadedResource>>>,
    /// M208 (A200-H11): network records from async fetch/XHR
    /// threads — `(tab_id, record)`, pushed from worker
    /// threads (hence `Arc<Mutex>`, unlike the `Rc` sinks);
    /// drained per tab by `after_js_for` next to
    /// `TabJs::network_sink`.
    async_network_sink:
        std::sync::Arc<std::sync::Mutex<Vec<(u64, NetworkFetchRecord)>>>,
    /// Resources that failed or were skipped for the current
    /// document (collect errors first, then loader errors).
    resource_errors: Vec<ResourceError>,
    /// How many loader errors have already been copied into
    /// `resource_errors` (watermark set by `load_subresources`).
    /// `run_scripts` copies any errors the module loader added
    /// afterwards (module imports happen after the load phase).
    resource_errors_synced: usize,
    /// HTTP status of the last `navigate_network` response
    /// (`None` for local schemes / no network navigation yet).
    /// Exposed so shells and the CLI can report it without a
    /// second fetch.
    last_http_status: Option<u16>,
    /// M72: per-phase timings of the last successful network
    /// navigation (see `NavigationTimings`). Instrumentation
    /// only — recorded, never read by engine logic, so it
    /// cannot change behavior.
    last_navigation_timings: Option<NavigationTimings>,
    /// M72: in-flight phase accumulator while a network
    /// navigation runs (`Some` = armed; `None` = no timing
    /// in progress, and `nav_timing_record` is a no-op).
    nav_timing_accum: Option<NavigationTimings>,
    /// Per-tab JS state (M41): one `TabJs` per tab, keyed by
    /// tab id — the JS runtime, DOM registry, geometry map,
    /// style snapshot, active touches, network log, loader id,
    /// touch emulation and run-once guard that used to be
    /// eleven engine-global fields. (M40: JS state was NOT
    /// isolated across tabs — one `js_runtime` per engine.)
    js_runtimes: HashMap<u64, TabJs>,
    /// Dedicated-worker bookkeeping (M120): pending
    /// lifecycle / log events for the actor to drain
    /// (`take_worker_events`); the next engine-assigned
    /// worker id (monotonic per engine, never reused — a
    /// destroyed worker's id must never collide with a new
    /// one in the same process); CDP target id → (tab id,
    /// worker id) for routing `Runtime.evaluate` /
    /// `callFunctionOn` on a worker session; the next CDP
    /// target id. Worker target ids are minted from
    /// `WORKER_TARGET_ID_BASE` (1 << 40), NOT from 1: tab
    /// ids come from the browser's own counter (1, 2, ...),
    /// and the CDP server keys its sessions by the raw u64
    /// target id — a worker target id of 1 would collide
    /// with tab 1, and its auto-attach dedup would skip the
    /// worker (and any session command would silently act
    /// on the tab). Resolution stays map-based
    /// (`resolve_worker_target`); the base only partitions
    /// the id space.
    worker_events: Vec<WorkerEvent>,
    next_worker_id: u64,
    worker_target_ids: HashMap<u64, (u64, u64)>,
    next_worker_target_id: u64,
    /// Worker id → (tab id, page-side `Worker` host ref)
    /// (M120): survives `terminate()` — a worker that posted
    /// a message and then terminated in the same script still
    /// has its outbound message delivered to its page-side
    /// object — so the entry lives until the tab navigates or
    /// closes (pruned in `setup_js_for` Phase 2 /
    /// `drop_tab_js`), never at terminate time. `host_ref`
    /// is per-tab (it comes from the tab's shared
    /// `next_ref_id`), so the tab id is part of the value.
    worker_hosts: HashMap<u64, (u64, u64)>,
    /// Child-frame bookkeeping (M179): pending lifecycle
    /// events for the actor (`take_frame_events`); the next
    /// frame id (monotonic from `FRAME_ID_BASE`, never
    /// reused); frame id -> owning tab id for routing
    /// frame-addressed commands.
    frame_events: Vec<FrameEvent>,
    /// M214 popup bookkeeping: popup tab -> (opener tab,
    /// opener frame) for CDP `openerId` / BiDi
    /// `originalOpener`; named browsing contexts
    /// (context id, name) -> tab for `target=name` reuse;
    /// pending automation events for the actor drain.
    tab_openers: HashMap<u64, (u64, Option<u64>)>,
    /// M217: cross-tab WindowProxy registry, shared (`Rc`)
    /// into every runtime of every tab (`install_runtime_hooks`)
    /// so `window.open` can return a whitelist proxy and a
    /// popup can answer `window.opener` / `postMessage`.
    window_registry: Rc<RefCell<WindowRegistry>>,
    named_contexts: HashMap<(String, String), u64>,
    automation_events: Vec<AutomationEvent>,
    next_frame_id: u64,
    frame_hosts: HashMap<u64, u64>,
    /// bfcache Tier 1 (M181): parked (Document, TabJs) pairs
    /// per tab, LRU order (oldest first), capped at
    /// `bfcache::BFCACHE_CAP`. Keyed by tab id; each entry
    /// carries its history index.
    bfcache: HashMap<u64, Vec<bfcache::ParkedPage>>,
    /// M181: kind of the next `load_html_impl` load, set by
    /// the caller, taken at load start (see
    /// `bfcache::LoadKind`).
    next_load_kind: Option<bfcache::LoadKind>,
    /// M181: a traversal owes a `pageshow` AFTER its
    /// popstate — `Some(true)` for a bfcache restore,
    /// `Some(false)` for a fresh traversal load. Set by the
    /// restore path / `load_html_impl`, taken in the
    /// traversal tail.
    pending_pageshow: Option<bool>,
    /// Browser contexts (M42): the engine is the SINGLE source
    /// of truth for CDP + BiDi (the devtools `ServerState` list
    /// is gone). `"default"` is pre-created; contexts are
    /// created by `Target.createBrowserContext` /
    /// `browser.createUserContext` and disposed by
    /// `Target.disposeBrowserContext` /
    /// `browser.removeUserContext`. Each context owns a cookie
    /// jar + HTTP cache inside the `HyperClient` (partitioned
    /// there, keyed by this id), plus its own stylesheet/script
    /// memos above. Creation order is kept (the CDP
    /// `getBrowserContexts` reply lists `"default"` first).
    browser_contexts: Vec<String>,
    /// Counter for `create_browser_context` ids (`ctx-N`).
    next_browser_context_id: u64,
    /// Loader id the DevTools actor minted for the NEXT
    /// navigation, consumed by `navigate()`. Stays global:
    /// commands are serialized, so at most one navigation is
    /// in flight.
    pending_loader_id: Option<String>,
    /// M201 H3: policy of the document being loaded (from
    /// response headers), consumed by `setup_js_for`.
    pending_document_policy: Option<veyra_core::DocumentPolicy>,
    /// M202: `document.referrer` of the document being
    /// loaded, consumed by `setup_js_for`.
    pending_document_referrer: Option<String>,
    /// M202: element `referrerpolicy` override for the next
    /// page-initiated navigation (anchor/form drain).
    next_nav_referrer_policy: Option<String>,
    /// M44 navigation-milestone sink (see
    /// `NavigationMilestone`): `None` outside a navigation.
    /// Actor-owned lifecycle — the engine never clears it;
    /// the actor sets it before `navigate_with_loader` and
    /// clears it the moment that call returns.
    navigation_hook: Option<NavigationHook>,
    /// M50 interception hook (see `InterceptionHook`): `None`
    /// outside a navigation. Actor-owned lifecycle, same as the
    /// navigation hook — the actor sets it before
    /// `navigate_with_loader` and clears it the moment that call
    /// returns, so a pause can never leak into a later navigation.
    /// When set, `navigate_network` and `fetch_many_logged` consult
    /// it before fetching (and `start_preload` returns early).
    interception_hook: Option<InterceptionHook>,
    /// M245: shared automation broker (user prompts +
    /// script channels). The actor replaces this with its
    /// own Arc and installs the event sink.
    automation_broker: Arc<AutomationBroker>,
    /// M245: BiDi `network.setExtraHeaders` store, shared
    /// with runtime hook closures so a set applies to the
    /// next request without a navigation.
    extra_headers: Rc<RefCell<ExtraHeaders>>,
    /// M249: BiDi emulation store, shared with fetch hook
    /// closures so UA/Accept-Language resolve live.
    emulation: Rc<RefCell<EmulationStore>>,
    /// M245: BiDi `browser.setDownloadBehavior` per user
    /// context (`None` key = global default entry).
    download_behaviors: HashMap<Option<String>, DownloadBehavior>,
    /// M50: tab ids with the HTTP cache disabled
    /// (`Network.setCacheDisabled { cacheDisabled: true }`).
    /// A disabled tab's document fetch uses `fetch_no_cache` and
    /// its subresource batch uses `use_cache: false` (cache read
    /// AND write are skipped). Entries are removed when the tab
    /// closes; `clear_data` does not touch the set (it is a
    /// per-tab session setting, not data).
    cache_disabled_tabs: HashSet<u64>,
    /// M218: tab ids with offline emulation on.
    offline_tabs: HashSet<u64>,
    /// M271: tab ids with BiDi setBypassCSP on (per-tab,
    /// dies with the tab; CSP only, other policy stays).
    bypass_csp_tabs: HashSet<u64>,
    /// M273: per-context rendering policy (absent = Normal).
    rendering_modes: HashMap<String, RenderingMode>,
    rendering_shared: HashMap<String, rendering::RenderingSharedRc>,
    /// Returned by `layout()` when no document is loaded.
    fallback_tree: LayoutTree,
    /// `false` = scripts are parsed but never executed.
    scripts_enabled: bool,
    /// Per-script size cap (bytes); forwarded to the runtime.
    max_script_bytes: usize,
    /// Emulated color scheme for `prefers-color-scheme` (CDP
    /// `Emulation.setEmulatedMedia`, M21). Default Light; the
    /// media evaluator reads it from the viewport
    /// (`apply_viewport` / the external-sheet check).
    color_scheme: ColorScheme,
    /// M250: CDP-set media preferences (the base a BiDi
    /// media-features override layers over per tab;
    /// `color_scheme`/`reduced_motion` hold the ACTIVE
    /// tab's effective values for the style pass).
    media_base_scheme: ColorScheme,
    media_base_motion: ReducedMotion,
    /// Emulated reduced-motion preference for
    /// `prefers-reduced-motion` (CDP `Emulation.setEmulatedMedia`,
    /// M21). Default NoPreference; read from the viewport like
    /// `color_scheme`.
    reduced_motion: ReducedMotion,
    /// Scripts registered via `add_init_script` (CDP
    /// `Page.addScriptToEvaluateOnNewDocument`, BiDi
    /// `script.addPreloadScript`), in registration order.
    /// `run_scripts` runs them FIRST, before the document's own
    /// scripts, on every document load after registration.
    /// They are stored per-ENGINE (one list for all tabs) and
    /// filtered by tab id at the run site: `contexts: None`
    /// runs everywhere (the old global behavior), `Some(ids)`
    /// runs only when the loaded tab's id is in `ids` (M108 —
    /// the M21 deviation is closed for scoped scripts).
    /// `from_bidi` marks BiDi-registered scripts: their
    /// declaration is evaluated and, if the completion value is
    /// callable, invoked (M108 — Puppeteer sends a non-invoked
    /// arrow function). CDP scripts execute as classic scripts,
    /// exactly as before.
    init_scripts: Vec<InitScript>,
    /// M202 H14: tab id -> owning automation session id, for
    /// session-scoped preload (`contexts: None` + owner
    /// Session): such a script runs only on tabs its session
    /// owns — tabs claimed when the script was registered
    /// (all then-unclaimed tabs) or created by that session
    /// (`claim_tab_for_session`). Released when the session's
    /// scripts are pruned (disconnect / session.end), so a
    /// later session can claim the tab. Explicit-`contexts`
    /// scripts and Global scripts ignore this map.
    init_tab_owners: HashMap<u64, String>,
    /// Counter for `add_init_script` identifiers (`init-{n}`).
    next_init_script_id: u64,
}

/// Who owns a registered init script (M117). CDP scripts and
/// anything with no BiDi session are engine-global; a BiDi
/// session's scripts are pruned when the session ends
/// (`session.end` / connection close). M202 H14: a
/// session-owned script with `contexts: None` runs only on
/// tabs owned by that session (`init_tab_owners`), not on
/// every tab another session navigates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InitScriptOwner {
    /// Engine-global (CDP `Page.addScriptToEvaluateOnNewDocument`).
    Global,
    /// A BiDi session's script; the String is the session id.
    Session(String),
}

/// One registered init script (M108). `contexts: None` is
/// global; `Some(ids)` scopes the script to those tab ids.
/// `user_contexts: Some(ids)` (M204 A200-M17, BiDi
/// `script.addPreloadScript` `userContexts`) scopes it to
/// tabs whose browser context is in the list — including
/// tabs created after registration. The two scopes are
/// mutually exclusive on the wire. `from_bidi` selects the
/// evaluate-then-call contract. `sandbox: Some(name)` (M111
/// Tier 2) runs the script in that sandbox realm; `None` is
/// the main realm. `owner` (M117) scopes the script's
/// LIFETIME to a BiDi session, or marks it engine-global.
#[derive(Debug, Clone)]
pub struct InitScript {
    pub id: String,
    pub source: String,
    pub contexts: Option<Vec<u64>>,
    pub user_contexts: Option<Vec<String>>,
    pub from_bidi: bool,
    pub sandbox: Option<String>,
    pub owner: InitScriptOwner,
    /// M245: BiDi channel argument name (`script.message`);
    /// the dispatch-wrapped source captures the send
    /// function installed for this channel at run time.
    pub channel: Option<String>,
}

/// Build the engine's HTTP client: the real `HyperClient` with the
/// `network` feature, `NullClient` without it — or when client
/// construction fails (e.g. no runtime can start), so the engine
/// still works for local schemes instead of failing to construct.
#[cfg(feature = "network")]
fn make_http_client() -> Box<dyn HttpClient> {
    match HyperClient::new(NetConfig::default()) {
        Ok(client) => Box::new(client),
        Err(_) => Box::new(NullClient::new()),
    }
}

/// No HTTP stack without the `network` feature.
#[cfg(not(feature = "network"))]
fn make_http_client() -> Box<dyn HttpClient> {
    Box::new(NullClient::new())
}

/// True when `url` points at an HTML page by path: the last segment
/// is empty (`/`), extensionless, or ends in `.html`/`.htm`.
/// Used by the content-type gate: a response with NO content-type is
/// accepted as HTML only for such paths.
fn is_html_path(url: &veyra_core::VeyraUrl) -> bool {    let last = url.path.rsplit('/').next().unwrap_or("");
    if last.is_empty() {
        return true;
    }
    match last.rfind('.') {
        None => true,
        Some(i) => matches!(
            &last[i..].to_ascii_lowercase()[..],
            ".html" | ".htm"
        ),
    }
}

/// Re-derive the document source of a STRIPPED `data:` history
/// entry (M52: the entry's HTML was dropped by the M47 Phase 3
/// cap, but the URL itself carries the full document — the same
/// decode `Browser::navigate` applies, minus the base64 refusal:
/// a base64 payload is decoded, not refused, because the entry
/// was already navigated successfully once). `None` when the
/// URL is not a decodable `data:` URL. The caller passes the
/// part after the `data:` prefix.
fn decode_stripped_data_url(rest: &str) -> Option<String> {
    let (meta, data) = rest.split_once(',')?;
    if meta.contains(";base64") {
        decode_base64(data).and_then(|bytes| String::from_utf8(bytes).ok())
    } else {
        Some(veyra_core::decode_percent(data))
    }
}

/// Layout metrics (M25): the viewport and the scrollable content
/// size, both in CSS px. `content_size` is the root layout node's
/// `overflow_size` (content size incl. overflowing descendants,
/// computed by `compute_overflow` in veyra-layout), or the viewport
/// when there is no layout tree yet (an empty document fills the
/// viewport). `scroll` (M88) is the document scroll offset —
/// `Page.getLayoutMetrics` reports it as
/// `layoutViewport.pageX/pageY` and `visualViewport.offsetX/offsetY`;
/// scale/zoom stay 1 (no pinch zoom), reported by the CDP layer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayoutMetrics {
    /// Current viewport in CSS px.
    pub viewport: LayoutSize,
    /// Scrollable content size in CSS px (root `overflow_size`).
    pub content_size: LayoutSize,
    /// Document scroll offset in CSS px.
    pub scroll: LayoutPoint,
}

/// Screenshot clip rect (M26): an integer-pixel region of the
/// viewport pixmap, already rounded to the enclosing integer rect
/// by the CDP layer (floor origin, ceil extent — the same rule as
/// Playwright's `enclosingIntSize`). Coordinates are in DIP (CSS
/// px); `deviceScaleFactor` is always 1, so DIP == pixmap pixels
/// 1:1. The origin is the viewport's top-left corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClipRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl ClipRect {
    /// Intersect with the viewport rect `(0, 0, vp_w, vp_h)`.
    /// Returns `None` when the clip lies entirely outside the
    /// viewport — the caller must error, never fabricate an
    /// empty image.
    pub fn intersect_viewport(&self, vp_w: u32, vp_h: u32) -> Option<ClipRect> {
        let x0 = self.x.min(vp_w);
        let y0 = self.y.min(vp_h);
        let x1 = self.x.saturating_add(self.width).min(vp_w);
        let y1 = self.y.saturating_add(self.height).min(vp_h);
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        Some(ClipRect {
            x: x0,
            y: y0,
            width: x1 - x0,
            height: y1 - y0,
        })
    }
}

/// The three CDP mouse event kinds `Input.dispatchMouseEvent`
/// maps to (M37). Named after the CDP `type` values, not the JS
/// event names — the mapping to dispatched JS events lives in
/// `Engine::dispatch_mouse_event`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseEventKind {
    /// `mouseMoved` — one `mousemove` on the hit target.
    Moved,
    /// `mousePressed` — one `mousedown` on the hit target.
    Pressed,
    /// `mouseReleased` — `mouseup`, then `click`, then
    /// `dblclick` when `click_count == 2`, all on the hit
    /// target.
    Released,
}

/// The four CDP touch event kinds `Input.dispatchTouchEvent`
/// maps to (M40). Named after the CDP `type` values, not the JS
/// event names — the mapping to dispatched JS events lives in
/// `Engine::dispatch_touch_event`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TouchEventKind {
    /// `touchStart` — one `touchstart` per distinct hit target.
    Start,
    /// `touchMove` — one `touchmove` per distinct hit target.
    Move,
    /// `touchEnd` — one `touchend` per distinct hit target,
    /// then (when the last active touch lifts uncancelled) the
    /// compatibility mouse sequence.
    End,
    /// `touchCancel` — one `touchcancel` per distinct hit
    /// target; never triggers the compatibility mouse sequence.
    Cancel,
}

/// One CDP touch point (M40): the `touchPoints` entry of
/// `Input.dispatchTouchEvent`, after the server applied the
/// defaults (the driver sends only `{x, y}` for a tap). `id`
/// defaults to the point's index in the array, `radius_x` /
/// `radius_y` to 1, `rotation_angle` to 0, `force` to 1.
#[derive(Debug, Clone, Copy)]
pub struct TouchPointInput {
    pub id: i64,
    pub x: f64,
    pub y: f64,
    pub radius_x: f64,
    pub radius_y: f64,
    pub rotation_angle: f64,
    pub force: f64,
}

/// One touch the engine is currently tracking (M40): the last
/// known point, its hit target, and whether the `touchstart`
/// that created it was cancelled (the compatibility mouse
/// sequence needs the start AND the end uncancelled).
#[derive(Debug, Clone)]
struct ActiveTouch {
    point: TouchPoint,
    target: NodeRef,
    start_cancelled: bool,
}

/// M72: per-phase timings of one network navigation
/// (`navigate_network_impl`). Instrumentation only: the engine
/// records them and never reads them, so they cannot change
/// behavior (M11 hashes, battery, gates). All durations are
/// wall time on the calling thread; `total` spans entry to the
/// successful return. Layout and paint record nothing here:
/// they never run during `navigate()` — they are on-demand
/// (`layout_metrics`, `composite_now`), so the bench measures
/// them separately as first-on-demand rows. `other` (derived
/// by the reader) = `total` minus the sum of the recorded
/// phases: `setup_js_for`, DCL firing, network-log
/// record-keeping, history bookkeeping.
#[derive(Clone, Copy, Debug, Default)]
pub struct NavigationTimings {
    /// Wall time of `navigate_network_impl`, entry to success.
    pub total: Duration,
    /// Document fetch (wire + intercept consults + auth retry).
    pub document_fetch: Duration,
    /// HTML parse (`load_html_in_active`, incl. global-history row).
    pub parse: Duration,
    /// JS runtime setup (`setup_js_for` in `load_html_impl`):
    /// new `BoaRuntime` + old-runtime release + `force_collect`.
    pub setup_js: Duration,
    /// First style pass (`computed_styles` in `load_subresources`).
    pub style: Duration,
    /// Batch 1 subresource fetch (stylesheets + scripts).
    pub subresource_batch1: Duration,
    /// Preload-thread join wait (after style, before batch 2).
    pub preload_join: Duration,
    /// Batch 2 wire fetch (`fetch_many_logged` in `load_images`).
    pub subresource_batch2: Duration,
    /// Whole `load_images` call (bg collect + batch-2 fetch +
    /// decode + cache + image-state records). `images_total -
    /// subresource_batch2` is decode + apply (derived).
    pub images_total: Duration,
    /// Script execution (`run_scripts`).
    pub js: Duration,
}

/// M72: which phase a recorded duration belongs to.
/// `Parse` / `Js` are constructed unconditionally
/// (`load_html_impl`); the rest only under the `network` /
/// `resources` features — hence `allow(dead_code)`, not a
/// cfg split.
#[derive(Clone, Copy, Debug)]
#[allow(dead_code)]
enum NavPhase {
    DocumentFetch,
    Parse,
    SetupJs,
    Style,
    SubresourceBatch1,
    PreloadJoin,
    SubresourceBatch2,
    ImagesTotal,
    Js,
}

/// The bare message of a worker script error (M175): the
/// recorded `JsError.message` is Boa's formatted display for a
/// thrown JS `Error` — `Name: message (file:line:col)` on the
/// first line, then a stack trace — while the worker `onerror`
/// message (WHATWG HTML §8.1.4.6) is the bare `message`. Strip
/// the `Name: ` prefix and the trailing ` (location)` only when
/// the first line matches that exact shape (the name ends in
/// `Error`, the location ends in `:line:col)`); anything else —
/// a thrown string or number, an unrecognized shape — passes
/// through as its first line, never mangled.
#[cfg(feature = "js")]
fn bare_worker_error_message(message: &str) -> String {
    let first = message.lines().next().unwrap_or(message);
    let Some((name, rest)) = first.split_once(": ") else {
        return first.to_string();
    };
    if !name.ends_with("Error") {
        return first.to_string();
    }
    let Some(idx) = rest.rfind(" (") else {
        return rest.to_string();
    };
    let suffix = &rest[idx + 2..];
    let stripped = suffix.strip_suffix(')').unwrap_or(suffix);
    let mut parts = stripped.rsplit(':');
    let col_ok = parts
        .next()
        .is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    let line_ok = parts
        .next()
        .is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    if col_ok && line_ok {
        rest[..idx].to_string()
    } else {
        rest.to_string()
    }
}

impl Engine {
    pub fn new(config: Config) -> Self {
        let http_client: Rc<RefCell<Box<dyn HttpClient>>> =
            Rc::new(RefCell::new(make_http_client()));
        // M270: opt-in profile dir (automation default clean:
        // no env, no disk).
        let sw_store = Rc::new(RefCell::new(SwStore::new()));
        if let Ok(dir) = std::env::var("VEYRA_PROFILE_DIR") {
            if !dir.is_empty() {
                sw_store
                    .borrow_mut()
                    .set_profile_dir(std::path::PathBuf::from(dir));
            }
        }
        Engine {
            browser: CoreBrowser::new(config),
            style_engine: StyleEngine::new(),
            style_map: None,
            style_doc_ptr: 0,
            layout_engine: LayoutEngine::new(LayoutSize::new(800.0, 600.0)),
            paint_engine: PaintEngine::new(),
            canvas_tab: None,
            compositor: None,
            compositor_dirty: false,
            container_feedback: false,
            last_mouse_pos: None,
            hover_chain: Vec::new(),
            active_chain: Vec::new(),
            http_client,
            resource_loaders: RefCell::new(HashMap::new()),
            loader_max_resources: 512,
            loader_max_bytes_per_resource: 16 * 1024 * 1024,
            preload: None,
            image_cache: Rc::new(RefCell::new(ImageCache::new())),
            fetched_sheets: HashMap::new(),
            inline_expanded_sheets: HashMap::new(),
            script_sources: HashMap::new(),
            clipboard_stores: HashMap::new(),
            storage_maps: Rc::new(RefCell::new(StorageMaps::new())),
            idb_maps: Rc::new(RefCell::new(IdbMaps::new())),
            cache_maps: Rc::new(RefCell::new(CacheMaps::new())),
            sw_store,
            history_states: HashMap::new(),
            history_states_dropped: HashMap::new(),
            loaded_resources: Vec::new(),
            module_resources: Rc::new(RefCell::new(Vec::new())),
            async_network_sink: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
            resource_errors: Vec::new(),
            resource_errors_synced: 0,
            last_http_status: None,
            last_navigation_timings: None,
            nav_timing_accum: None,
            // One entry per tab (M41); the active tab's entry is
            // created lazily by `tab_js()` on first JS use (the
            // engine starts with a single about:blank tab).
            js_runtimes: HashMap::new(),
            worker_events: Vec::new(),
            // M202 H12: random-seeded id counters (39-bit
            // offset inside each partition) — ids exposed to
            // automation clients are not guessable sequences.
            next_worker_id: (veyra_core::random_u64() & ((1u64 << 39) - 1)) | (1u64 << 38),
            worker_target_ids: HashMap::new(),
            next_worker_target_id: WORKER_TARGET_ID_BASE
                + ((veyra_core::random_u64() & ((1u64 << 39) - 1)) | (1u64 << 38)),
            worker_hosts: HashMap::new(),
            frame_events: Vec::new(),
            tab_openers: HashMap::new(),
            window_registry: Rc::new(RefCell::new(WindowRegistry::new())),
            named_contexts: HashMap::new(),
            automation_events: Vec::new(),
            next_frame_id: FRAME_ID_BASE
                + ((veyra_core::random_u64() & ((1u64 << 39) - 1)) | (1u64 << 38)),
            frame_hosts: HashMap::new(),
            bfcache: HashMap::new(),
            next_load_kind: None,
            pending_pageshow: None,
            // M42: the default context always exists.
            browser_contexts: vec!["default".to_string()],
            next_browser_context_id: (veyra_core::random_u64() & ((1u64 << 39) - 1)) | (1u64 << 38),
            pending_loader_id: None,
            pending_document_policy: None,
            pending_document_referrer: None,
            next_nav_referrer_policy: None,
            navigation_hook: None,
            interception_hook: None,
            automation_broker: Arc::new(AutomationBroker::new()),
            extra_headers: Rc::new(RefCell::new(ExtraHeaders::default())),
            emulation: Rc::new(RefCell::new(EmulationStore::default())),
            download_behaviors: HashMap::new(),
            cache_disabled_tabs: HashSet::new(),
            offline_tabs: HashSet::new(),
            bypass_csp_tabs: HashSet::new(),
            rendering_modes: HashMap::new(),
            rendering_shared: HashMap::new(),
            fallback_tree: LayoutTree { root: None, viewport: LayoutSize::zero() },
            scripts_enabled: true,
            max_script_bytes: DEFAULT_MAX_SCRIPT_BYTES,
            color_scheme: ColorScheme::Light,
            media_base_scheme: ColorScheme::Light,
            media_base_motion: ReducedMotion::NoPreference,
            reduced_motion: ReducedMotion::NoPreference,
            init_scripts: Vec::new(),
            init_tab_owners: HashMap::new(),
            next_init_script_id: 0,
        }
    }

    /// The active tab's per-tab JS state, created lazily (M41):
    /// a fresh `BoaRuntime` for the tab's current document, plus
    /// fresh DOM registry / geometry map / style snapshot /
    /// network sink. The lazy creation is safe because only
    /// about:blank documents exist before any navigation.
    fn tab_js(&mut self) -> &mut TabJs {
        let id = self.browser.active_tab().id;
        self.tab_js_for(id)
    }

    /// One tab's per-tab JS state, created lazily (M41). The
    /// runtime is built from the tab's current document by
    /// `setup_js_for`; a tab without a document gets an entry
    /// with no runtime (the old `js_runtime: None` behaviour).
    /// A tab id that does not exist at all gets an empty entry
    /// too — harmless (no runtime, nothing to tick), so the
    /// `&mut` return type holds without panicking.
    fn tab_js_for(&mut self, tab_id: u64) -> &mut TabJs {
        if !self.js_runtimes.contains_key(&tab_id) {
            self.setup_js_for(tab_id);
        }
        if !self.js_runtimes.contains_key(&tab_id) {
            self.js_runtimes.insert(tab_id, TabJs::new_empty());
        }
        self.sync_visibility();
        self.js_runtimes
            .get_mut(&tab_id)
            .expect("entry just inserted")
    }

    /// M192: sync `document.visibilityState` cells from the
    /// browser foreground tab. Cheap (few tabs); called on
    /// every tab_js access and after foreground changes so a
    /// lazily-created/rebuilt runtime never reads stale.
    pub fn sync_visibility(&mut self) {
        let fg = self.browser.foreground_tab_id();
        for (id, tab) in self.js_runtimes.iter_mut() {
            if let Some(mut rt) = tab.runtime_mut() {
                rt.set_visibility_hidden(*id != fg);
            }
        }
    }

    /// Read-only view of one tab's per-tab JS state, if the
    /// tab has an entry yet (M41). Used where creating one
    /// would be wrong — the tick loop, which must not mint
    /// runtimes for tabs that never ran JS.
    fn tab_js_ref(&self, tab_id: u64) -> Option<&TabJs> {
        self.js_runtimes.get(&tab_id)
    }

    /// The runtime a JS entry point runs in (M111): the sandbox
    /// runtime for `Some(name)`, the main runtime for `None`.
    /// `None` when the tab has no such runtime yet (a sandbox
    /// that was never created, or a tab with no document).
    /// Returns the `Rc` handle (M121) — callers borrow it for
    /// exactly the entry point's duration; the handle itself is
    /// cheap to clone and is what the merged walk holds while
    /// the running runtime executes.
    fn running_runtime(tab: &TabJs, sandbox: Option<&str>) -> Option<SharedRuntime> {
        match sandbox {
            Some(name) => tab.sandbox_runtimes.get(name).cloned(),
            None => tab.runtime.clone(),
        }
    }

    /// M209 A200-M10: surface a drained navigation/submit
    /// failure in the tab's console instead of swallowing it.
    fn report_drain_error(&mut self, tab_id: u64, what: &str, err: &dyn std::fmt::Display) {
        if let Some(tab) = self.js_runtimes.get(&tab_id) {
            if let Some(runtime) = &tab.runtime {
                runtime.borrow_mut().push_console_entry(
                    ConsoleLevel::Error,
                    format!("{what} failed: {err}"),
                );
            }
        }
    }

    /// Drop one tab's per-tab JS state (M41): called when the
    /// tab closes, so its runtime, listeners, timers and DOM
    /// registry are released. Safe to call for a tab id that
    /// has no entry (a tab that never ran JS).
    pub fn drop_tab_js(&mut self, tab_id: u64) {
        // M57: the per-tab history-state vector dies with the tab.
        self.history_states.remove(&tab_id);
        self.history_states_dropped.remove(&tab_id);
        // M181: parked bfcache pages die with the tab.
        self.drop_bfcache_of_tab(tab_id);
        // M120: kill the tab's workers first (same as the
        // navigation site — `Destroyed` events, target ids,
        // `worker_hosts` prune), before the `TabJs` is removed.
        #[cfg(feature = "js")]
        self.kill_workers_of_tab(tab_id);
        // M179: kill the tab's frames too (Destroyed events,
        // frame_hosts prune), before the TabJs is removed.
        self.kill_frames_of_tab(tab_id);
        // M47 Phase 4: the same release + collect as
        // `setup_js_for` Phase 2 (same bug class on tab close).
        // `tab` drops at the end of the if-let below, so the
        // collection must run after it.
        let mut released_runtime = false;
        if let Some(tab) = self.js_runtimes.remove(&tab_id) {
            // M47 Phase 2: release the runtime's document state
            // BEFORE it is dropped. A plain drop does not free it:
            // Boa's thread-local heap keeps the runtime's native
            // closures (and with them its HostState — style hook,
            // document root, JS roots) alive past the drop; see
            // `BoaRuntime::release_document`.
            if let Some(mut rt) = tab.runtime_mut() {
                rt.release_document();
                released_runtime = true;
            }
            // M111: release every sandbox runtime of the tab
            // too (same M47 discipline as the main runtime
            // above — they share the tab's document state).
            for mut rt in tab.sandbox_runtimes.values().map(|rc| rc.borrow_mut()) {
                rt.release_document();
                released_runtime = true;
            }
        }
        if released_runtime {
            veyra_js::force_collect();
        }
        // M49: the tab's `sessionStorage` stores die with it
        // (local stores are per-context and outlive the tab).
        self.storage_maps.borrow_mut().drop_tab(tab_id);
        // M50: the tab's cache-disabled flag dies with it.
        self.cache_disabled_tabs.remove(&tab_id);
        self.offline_tabs.remove(&tab_id);
        self.bypass_csp_tabs.remove(&tab_id);
        self.emulation.borrow_mut().prune_tab(tab_id);
    }

    /// Close a tab and drop its per-tab JS state (M41). The
    /// single entry point for tab closing: closing through
    /// `browser_mut().close_tab` alone would leave the closed
    /// tab's runtime behind, and `tick_js` would keep firing
    /// its timers. Returns `false` when the tab cannot close
    /// (last-tab guard, unknown id) — and then nothing is
    /// dropped either.
    pub fn close_tab(&mut self, tab_id: u64) -> bool {
        if !self.browser_mut().close_tab(tab_id) {
            return false;
        }
        self.drop_tab_js(tab_id);
        // M214: popup bookkeeping dies with the tab.
        self.tab_openers.remove(&tab_id);
        // M217: the window entry stays addressable, closed.
        self.window_registry.borrow_mut().mark_tab_closed(tab_id);
        self.named_contexts.retain(|_, t| *t != tab_id);
        true
    }

    /// M214: opener tab of a popup tab (CDP `openerId`).
    pub fn opener_tab_of(&self, tab_id: u64) -> Option<u64> {
        self.tab_openers.get(&tab_id).map(|(t, _)| *t)
    }

    /// M214: opener browsing-context id string (BiDi
    /// `originalOpener`): the opener frame id when the popup
    /// was opened from an iframe, else the opener tab id —
    /// the BiDi driver resolves the opener page by frame.
    pub fn opener_context_of(&self, tab_id: u64) -> Option<String> {
        self.tab_openers
            .get(&tab_id)
            .map(|(t, f)| f.unwrap_or(*t).to_string())
    }

    /// M214: drain pending automation events (actor).
    pub fn take_automation_events(&mut self) -> Vec<AutomationEvent> {
        std::mem::take(&mut self.automation_events)
    }

    /// M217: bind a popup tab to its cross-tab window entry
    /// after creation/reuse: the entry `window.open` minted
    /// (`window_id`), or a fresh one for anchor/form popups.
    /// Opener/name are (re)asserted here so every popup path
    /// answers `window.opener` / `w.name` the same way;
    /// `noopener` severs both the entry opener and the
    /// automation `tab_openers` record.
    fn bind_popup_window(
        &mut self,
        popup_tab: u64,
        opener_tab: u64,
        opener_frame: Option<u64>,
        name: Option<&str>,
        window_id: Option<u64>,
        noopener: bool,
        context_id: &str,
    ) {
        if noopener {
            self.tab_openers.remove(&popup_tab);
        } else {
            self.tab_openers
                .insert(popup_tab, (opener_tab, opener_frame));
        }
        let opener_window = self.window_registry.borrow().id_of_tab(opener_tab);
        let mut registry = self.window_registry.borrow_mut();
        let id = match window_id {
            Some(id) if registry.get(id).is_some() => id,
            _ => match registry.id_of_tab(popup_tab) {
                Some(id) => id,
                None => registry.mint(WindowEntry {
                    tab_id: Some(popup_tab),
                    context_id: Some(context_id.to_string()),
                    name: String::new(),
                    url: "about:blank".to_string(),
                    origin: "null".to_string(),
                    closed: false,
                    opener: None,
                }),
            },
        };
        registry.bind_tab(id, popup_tab);
        if let Some(entry) = registry.get_mut(id) {
            entry.context_id = Some(context_id.to_string());
            entry.closed = false;
            if let Some(name) = name.filter(|n| !n.starts_with('_')) {
                entry.name = name.to_string();
            }
            entry.opener = if noopener { None } else { opener_window };
        }
    }

    /// M217: a popup that never materialized (tab cap,
    /// opener gone, sandbox block at drain) closes its
    /// registry entry, so the returned proxy reads
    /// `closed === true` instead of hanging open forever.
    pub(crate) fn close_window_entry(&mut self, window_id: Option<u64>) {
        if let Some(id) = window_id {
            if let Some(entry) = self.window_registry.borrow_mut().get_mut(id) {
                if entry.tab_id.is_none() {
                    entry.closed = true;
                }
            }
        }
    }

    /// M217: drain deferred cross-tab window operations
    /// (`w.close()` / `w.focus()` / `w.location = ...`)
    /// queued by any realm. Called at the end of
    /// `after_js_for_in_realm` and `tick_js` — never inline
    /// from a binding. Close of the last tab is refused by
    /// the browser guard; the entry then reopens honestly
    /// (`closed` flips back) instead of lying.
    pub(crate) fn drain_window_requests(&mut self) {
        let requests = self.window_registry.borrow_mut().take_requests();
        for request in requests {
            match request {
                WindowRequest::Close(window_id) => {
                    let tab_id = self
                        .window_registry
                        .borrow()
                        .get(window_id)
                        .and_then(|e| e.tab_id);
                    if let Some(tab_id) = tab_id {
                        if !self.close_tab(tab_id) {
                            if let Some(entry) =
                                self.window_registry.borrow_mut().get_mut(window_id)
                            {
                                entry.closed = false;
                            }
                        }
                    }
                }
                WindowRequest::Focus(window_id) => {
                    let tab_id = self
                        .window_registry
                        .borrow()
                        .get(window_id)
                        .and_then(|e| if e.closed { None } else { e.tab_id });
                    if let Some(tab_id) = tab_id {
                        let _ = self.browser.switch_to_tab(tab_id);
                    }
                }
                WindowRequest::Navigate(window_id, url) => {
                    #[cfg(feature = "network")]
                    {
                        let tab_id = self
                            .window_registry
                            .borrow()
                            .get(window_id)
                            .and_then(|e| if e.closed { None } else { e.tab_id });
                        if let Some(tab_id) = tab_id {
                            let previous = self.browser.active_tab().id;
                            if self.browser.switch_to_tab(tab_id) {
                                if let Err(e) = self.navigate_with_body(&url, "GET", None) {
                                    self.report_drain_error(
                                        tab_id,
                                        "window proxy navigation",
                                        &e,
                                    );
                                }
                                if previous != tab_id {
                                    let _ = self.browser.switch_to_tab(previous);
                                }
                            }
                        }
                    }
                    #[cfg(not(feature = "network"))]
                    let _ = (window_id, url);
                }
            }
        }
    }

    /// M214: open (or reuse, for a named target) a popup tab
    /// for `url` from `opener_tab`/`opener_frame`, navigate
    /// it, and queue `PopupCreated` on creation. Caps: 64
    /// tabs total (a page looping `window.open` is dropped
    /// past the cap, honestly — no event, no tab; M217: its
    /// registry entry closes). `window_id`/`noopener` carry
    /// the M217 `window.open` return-value bookkeeping.
    #[cfg(feature = "network")]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn open_popup(
        &mut self,
        opener_tab: u64,
        opener_frame: Option<u64>,
        url: &str,
        name: Option<&str>,
        method: &str,
        body: Option<Vec<u8>>,
        content_type: Option<&str>,
        referrer_policy: Option<String>,
        window_id: Option<u64>,
        noopener: bool,
    ) {
        let Some(context_id) = self
            .browser
            .tabs()
            .iter()
            .find(|t| t.id == opener_tab)
            .map(|t| t.browser_context_id.clone())
        else {
            self.close_window_entry(window_id);
            return;
        };
        // Named target: reuse the named tab in this context.
        if let Some(name) = name.filter(|n| !n.starts_with('_')) {
            if let Some(&existing) = self
                .named_contexts
                .get(&(context_id.clone(), name.to_string()))
            {
                if self.browser.tabs().iter().any(|t| t.id == existing) {
                    self.bind_popup_window(
                        existing,
                        opener_tab,
                        opener_frame,
                        Some(name),
                        window_id,
                        noopener,
                        &context_id,
                    );
                    if url != "about:blank" && self.browser.switch_to_tab(existing) {
                        self.next_nav_referrer_policy = referrer_policy;
                        let _ = self.navigate_with_body_typed(
                            url,
                            method,
                            body,
                            content_type,
                        );
                        let _ = self.browser.switch_to_tab(opener_tab);
                    }
                    return;
                }
                self.named_contexts
                    .remove(&(context_id.clone(), name.to_string()));
            }
        }
        if self.browser.tabs().len() >= 64 {
            self.close_window_entry(window_id);
            return;
        }
        let popup_id = self.browser_mut().new_tab_in_context(&context_id);
        if let Some(name) = name.filter(|n| !n.starts_with('_')) {
            self.named_contexts
                .insert((context_id.clone(), name.to_string()), popup_id);
        }
        // Bind BEFORE navigating: the popup's first scripts
        // already read `window.opener` / `window.name`, and
        // `install_runtime_hooks` must find this entry (not
        // mint a second one) when the runtime is built.
        self.bind_popup_window(
            popup_id,
            opener_tab,
            opener_frame,
            name,
            window_id,
            noopener,
            &context_id,
        );
        if url != "about:blank" {
            // The new tab is active (new_tab_in_context).
            self.next_nav_referrer_policy = referrer_policy;
            if let Err(e) =
                self.navigate_with_body_typed(url, method, body, content_type)
            {
                self.report_drain_error(popup_id, "popup navigation", &e);
            }
        } else {
            // Blank popup: still needs JS setup for evaluate.
            let _ = self.tab_js(); // popup is active
        }
        self.automation_events
            .push(AutomationEvent::PopupCreated { tab_id: popup_id });
        // Restore the opener as the active tab: the popup is
        // foreground, but leaving it active makes the actor's
        // navigation-during-call detection attribute the
        // popup load to the opener (frameNavigated on the
        // wrong page) and steals the engine's working tab.
        let _ = self.browser.switch_to_tab(opener_tab);
    }

    /// M214: drain queued file-chooser requests from the
    /// tab's main/sandbox/frame runtimes into automation
    /// events, owner frame attached.
    pub(crate) fn drain_file_chooser_requests(&mut self, tab_id: u64) {
        let mut found: Vec<(Option<u64>, NodeRef)> = Vec::new();
        if let Some(tab) = self.js_runtimes.get(&tab_id) {
            let mut mains: Vec<SharedRuntime> = Vec::new();
            if let Some(rt) = &tab.runtime {
                mains.push(rt.clone());
            }
            // Frame worlds live in sandbox_runtimes too
            // (M204) but share the FRAME document — taking
            // their queue here would misattribute the owner
            // frame as main; the frame loop below owns them.
            for (key, rt) in tab.sandbox_runtimes.iter() {
                if !key.starts_with("\u{1}frame:") {
                    mains.push(rt.clone());
                }
            }
            for rt in mains {
                for node in rt.borrow_mut().take_file_chooser_requests() {
                    found.push((None, node));
                }
            }
            let frames: Vec<(u64, SharedRuntime)> = {
                let registry = tab.frames.registry.borrow();
                registry
                    .frames
                    .iter()
                    .map(|(id, e)| (*id, e.runtime.clone()))
                    .collect()
            };
            for (frame_id, rt) in frames {
                for node in rt.borrow_mut().take_file_chooser_requests() {
                    found.push((Some(frame_id), node));
                }
            }
        }
        for (frame_id, node) in found {
            let multiple = node.borrow().get_attribute("multiple").is_some();
            self.automation_events.push(AutomationEvent::FileChooserOpened {
                tab_id,
                frame_id,
                node,
                multiple,
            });
        }
    }

    /// The active tab's browser context id (M42). A tab's
    /// context never changes after creation
    /// (`Tab::browser_context_id` is set once, in
    /// `Tab::new_in_context`), so this is stable for the tab's
    /// lifetime — the `fetch()` hook and the module hook capture
    /// it at setup and it stays valid.
    pub fn active_context_id(&self) -> String {
        self.browser.active_tab().browser_context_id.clone()
    }

    /// M208 A200-M5: the resource loader for one browser
    /// context, created on first use over a forked client
    /// (shared jar/cache) or, when fork is refused (test
    /// doubles), over the shared engine client.
    pub(crate) fn loader_for(&self, context_id: &str) -> Rc<RefCell<ResourceLoader>> {
        if let Some(loader) = self.resource_loaders.borrow().get(context_id) {
            return loader.clone();
        }
        let client: Rc<RefCell<Box<dyn HttpClient>>> =
            match self.http_client.borrow().fork() {
                Ok(forked) => Rc::new(RefCell::new(forked)),
                Err(_) => self.http_client.clone(),
            };
        let mut loader = ResourceLoader::new(client);
        loader.set_max_resources(self.loader_max_resources);
        loader.set_max_bytes_per_resource(self.loader_max_bytes_per_resource);
        let loader = Rc::new(RefCell::new(loader));
        self.resource_loaders
            .borrow_mut()
            .insert(context_id.to_string(), loader.clone());
        loader
    }

    /// The active tab's context loader (the load path's).
    pub(crate) fn active_loader(&self) -> Rc<RefCell<ResourceLoader>> {
        let ctx = self.active_context_id();
        self.loader_for(&ctx)
    }

    /// All browser contexts, `"default"` first, then in
    /// creation order (M42). The engine is the single source of
    /// truth — the CDP `Target.getBrowserContexts` arm and the
    /// BiDi `browser.getUserContexts` method both read this.
    pub fn list_browser_contexts(&self) -> Vec<String> {
        self.browser_contexts.clone()
    }

    /// Whether a browser context id exists (M42).
    pub fn context_exists(&self, id: &str) -> bool {
        self.browser_contexts.iter().any(|c| c == id)
    }

    /// Create a browser context and return its id (`ctx-N`)
    /// (M42). The jar + cache are created lazily inside the
    /// `HyperClient` on first use, so creation itself touches
    /// no network state.
    pub fn create_browser_context(&mut self) -> String {
        let id = format!("ctx-{}", self.next_browser_context_id);
        self.next_browser_context_id += 1;
        self.browser_contexts.push(id.clone());
        id
    }

    /// M273 Fase 1: create a context with an opt-in rendering
    /// policy. Unknown mode strings are rejected by the caller
    /// via `RenderingMode::parse` before minting.
    pub fn create_browser_context_with_mode(&mut self, mode: RenderingMode) -> String {
        let id = self.create_browser_context();
        let _ = self.set_rendering_mode(&id, mode);
        id
    }

    pub fn set_rendering_mode(&mut self, context: &str, mode: RenderingMode) -> Result<(), String> {
        if !self.context_exists(context) {
            return Err(format!("no such browser context: {context}"));
        }
        self.rendering_modes.insert(context.to_string(), mode);
        self.rendering_shared_for(context).lite.set(mode.is_lite());
        if mode.is_lite() && context == self.active_context_id() {
            self.release_lite_visual();
        }
        Ok(())
    }

    pub fn rendering_mode(&self, context: &str) -> RenderingMode {
        self.rendering_modes.get(context).copied().unwrap_or_default()
    }

    pub fn active_rendering_mode(&self) -> RenderingMode {
        self.rendering_mode(&self.active_context_id())
    }

    pub(crate) fn rendering_shared_for(&mut self, context: &str) -> rendering::RenderingSharedRc {
        let lite = self.rendering_mode(context).is_lite();
        let shared = self.rendering_shared.entry(context.to_string()).or_default().clone();
        shared.lite.set(lite);
        shared
    }

    /// (deferred, forced) layout counters for a context (M273).
    pub fn rendering_counters(&self, context: &str) -> (u64, u64) {
        self.rendering_shared.get(context)
            .map(|s| (s.deferred.get(), s.forced.get()))
            .unwrap_or((0, 0))
    }

    /// M273 Fase 3/4: shared counters for the active context.
    fn active_rendering_shared(&mut self) -> rendering::RenderingSharedRc {
        let ctx = self.active_context_id();
        self.rendering_shared_for(&ctx)
    }

    /// M273 Fase 3: in lite, visual state has no consumer
    /// between explicit outputs — drop compositor + display
    /// list so retained raster memory is released. Next
    /// output rebuilds from layout (authoritative path).
    fn release_lite_visual(&mut self) {
        if self.active_rendering_mode().is_lite() {
            self.compositor = None;
            self.compositor_dirty = true;
            self.paint_engine.clear_cache();
        }
    }

    /// Whether a compositor is currently allocated (M273).
    pub fn compositor_allocated(&self) -> bool { self.compositor.is_some() }

    /// Dispose a browser context (M42): close its tabs, forget
    /// the id, drop its cookie jar + HTTP cache. The default
    /// context and unknown ids are errors. A tab that cannot
    /// close (the last-tab guard) keeps the context listed and
    /// the call errors — the M40 behaviour, now enforced at the
    /// engine instead of the server.
    pub fn dispose_browser_context(&mut self, id: &str) -> Result<(), String> {
        if id == "default" {
            return Err("cannot dispose the default browser context".to_string());
        }
        if !self.context_exists(id) {
            return Err(format!("no such browser context: {id}"));
        }
        let tab_ids: Vec<u64> = self
            .browser
            .tabs()
            .iter()
            .filter(|t| t.browser_context_id == id)
            .map(|t| t.id)
            .collect();
        for tab_id in tab_ids {
            if !self.close_tab(tab_id) {
                return Err(format!(
                    "cannot dispose browser context {id}: a tab could not be closed"
                ));
            }
        }
        self.browser_contexts.retain(|c| c != id);
        self.http_client.borrow_mut().drop_context(id);
        // M47 Phase 3: a disposed context's sheet/script memos
        // leaked — its tabs are closed, so nothing can read
        // them again, but the maps held them forever until
        // `clear_data`.
        self.rendering_modes.remove(id);
        self.rendering_shared.remove(id);
        self.fetched_sheets.remove(id);
        self.emulation.borrow_mut().prune_context(id);
        self.script_sources.remove(id);
        // M49: the context's `localStorage` stores die with it
        // (its tabs are already closed above, so their session
        // stores are gone too).
        self.storage_maps.borrow_mut().drop_context(id);
        // M51: the context's IndexedDB databases die with it.
        self.idb_maps.borrow_mut().drop_context(id);
        self.cache_maps.borrow_mut().drop_context(id);
        // M203 A200-M4: the context's clipboard (text +
        // grants) and decoded images die with it too —
        // both used to outlive dispose.
        if let Some(store) = self.clipboard_stores.remove(id) {
            store.borrow_mut().clear();
            store.borrow_mut().reset_permissions();
        }
        self.image_cache.borrow_mut().drop_context(id);
        Ok(())
    }

    /// All non-expired cookies of one context, as views (M42).
    /// Unknown context → error (the CDP arm maps it to
    /// `-32602`, the BiDi arm to `no such user context`).
    pub fn cookies_for_context(&self, context: &str) -> Result<Vec<CookieView>, String> {
        if !self.context_exists(context) {
            return Err(format!("no such browser context: {context}"));
        }
        Ok(self.http_client.borrow().cookies_for_context(context))
    }

    /// Insert cookies into one context's jar by explicit fields
    /// (M42). Unknown context → error. The caller validates the
    /// fields first (see the CDP/BiDi servers).
    pub fn set_cookies_for_context(
        &mut self,
        context: &str,
        cookies: Vec<CookieInput>,
    ) -> Result<(), String> {
        if !self.context_exists(context) {
            return Err(format!("no such browser context: {context}"));
        }
        self.http_client
            .borrow_mut()
            .set_cookies_for_context(context, cookies);
        Ok(())
    }

    /// Empty one context's cookie jar (M42). Unknown context →
    /// error.
    pub fn clear_cookies_for_context(&mut self, context: &str) -> Result<(), String> {
        if !self.context_exists(context) {
            return Err(format!("no such browser context: {context}"));
        }
        self.http_client
            .borrow_mut()
            .clear_cookies_for_context(context);
        Ok(())
    }

    /// Grant permissions to one browser context (M203
    /// A200-H6, CDP `Browser.grantPermissions`): `origin`
    /// `None` grants every origin. Web names
    /// (`clipboard-read` / `clipboard-write`) and the CDP
    /// protocol names Playwright sends
    /// (`clipboardReadWrite` → read+write,
    /// `clipboardSanitizedWrite` → write) are normalized;
    /// other names are recorded as-is (only clipboard is
    /// enforced today — no other permission-gated API
    /// exists). Unknown context → error.
    pub fn grant_permissions(
        &mut self,
        context: &str,
        origin: Option<&str>,
        permissions: &[String],
    ) -> Result<(), String> {
        if !self.context_exists(context) {
            return Err(format!("no such browser context: {context}"));
        }
        // Normalize the grant origin to serialized form
        // (`https://b.example/` → `https://b.example`;
        // `"*"` → all origins) so it matches the reader
        // origin the binding computes.
        let origin = match origin {
            Some("*") | None => None,
            Some(o) => Some(o.trim_end_matches('/')),
        };
        let store = self
            .clipboard_stores
            .entry(context.to_string())
            .or_insert_with(|| Rc::new(RefCell::new(ClipboardStore::new())))
            .clone();
        let mut store = store.borrow_mut();
        for permission in permissions {
            match permission.as_str() {
                "clipboardReadWrite" => {
                    store.grant("clipboard-read", origin);
                    store.grant("clipboard-write", origin);
                }
                "clipboardSanitizedWrite" => {
                    store.grant("clipboard-write", origin);
                }
                other => store.grant(other, origin),
            }
        }
        Ok(())
    }

    /// Drop every permission grant of one context (CDP
    /// `Browser.resetPermissions`). Unknown context →
    /// error.
    pub fn reset_permissions(&mut self, context: &str) -> Result<(), String> {
        if !self.context_exists(context) {
            return Err(format!("no such browser context: {context}"));
        }
        if let Some(store) = self.clipboard_stores.get(context) {
            store.borrow_mut().reset_permissions();
        }
        Ok(())
    }

    /// M245: BiDi `permissions.setPermission` — set one
    /// permission state for an origin in a user context.
    /// Unknown context -> error.
    pub fn set_permission(
        &mut self,
        context: &str,
        origin: &str,
        name: &str,
        state: &str,
    ) -> Result<(), String> {
        if !self.context_exists(context) {
            return Err(format!("no such browser context: {context}"));
        }
        let origin = origin.trim_end_matches('/');
        let store = self
            .clipboard_stores
            .entry(context.to_string())
            .or_insert_with(|| Rc::new(RefCell::new(ClipboardStore::new())))
            .clone();
        store
            .borrow_mut()
            .set_permission_state(name, Some(origin), state);
        Ok(())
    }

    /// M245: the shared automation broker (actor installs
    /// the sink + shares the Arc with the BiDi server).
    pub fn automation_broker(&self) -> Arc<AutomationBroker> {
        self.automation_broker.clone()
    }

    pub fn set_automation_broker(&mut self, broker: Arc<AutomationBroker>) {
        self.automation_broker = broker;
    }

    /// M245: BiDi `network.setExtraHeaders`. Exactly one
    /// scope is `Some` (validated at dispatch); an empty
    /// header list clears that scope.
    pub fn set_extra_headers(
        &mut self,
        headers: Vec<(String, String)>,
        context: Option<&str>,
        tab_id: Option<u64>,
    ) {
        let mut store = self.extra_headers.borrow_mut();
        match (context, tab_id) {
            (Some(ctx), _) => {
                store.by_context.insert(ctx.to_string(), headers);
            }
            (_, Some(tab)) => {
                store.by_tab.insert(tab, headers);
            }
            _ => store.global = headers,
        }
    }

    /// M245: resolved extra headers for one request.
    pub fn extra_headers_for(
        &self,
        tab_id: Option<u64>,
        context: &str,
    ) -> Vec<(String, String)> {
        self.extra_headers.borrow().resolve(tab_id, context)
    }


    /// M249: BiDi emulation set (1a). Scope validated at
    /// dispatch; timezone names validated here against the
    /// TZif loader so an unknown zone is an error, never a
    /// silent no-op. Spec quirk: locale/timezone set via
    /// userContexts overwrites existing navigable entries of
    /// those contexts. Applies live to every tab.
    pub fn set_emulation(
        &mut self,
        feature: EmulationFeature,
        value: Option<EmulationValue>,
        contexts: Option<Vec<u64>>,
        user_contexts: Option<Vec<String>>,
        owner: Option<String>,
    ) -> Result<(), String> {
        if feature == EmulationFeature::Timezone {
            if let Some(EmulationValue::Text(name)) = &value {
                veyra_core::timezone::load_zone(name)
                    .map_err(|e| format!("invalid timezone {name:?}: {e}"))?;
            }
        }
        {
            let mut store = self.emulation.borrow_mut();
            let owner = owner.as_deref();
            match (feature, value) {
                (EmulationFeature::Timezone, v) => {
                    let v = match v { Some(EmulationValue::Text(t)) => Some(t), _ => None };
                    store.timezone.set(v, contexts.as_deref(), user_contexts.as_deref(), owner);
                }
                (EmulationFeature::Locale, v) => {
                    let v = match v { Some(EmulationValue::Text(t)) => Some(t), _ => None };
                    store.locale.set(v, contexts.as_deref(), user_contexts.as_deref(), owner);
                }
                (EmulationFeature::UserAgent, v) => {
                    let v = match v { Some(EmulationValue::Text(t)) => Some(t), _ => None };
                    store.user_agent.set(v, contexts.as_deref(), user_contexts.as_deref(), owner);
                }
                (EmulationFeature::Touch, v) => {
                    let v = match v { Some(EmulationValue::Touch(n)) => Some(n), _ => None };
                    store.touch.set(v, contexts.as_deref(), user_contexts.as_deref(), owner);
                }
                (EmulationFeature::Orientation, v) => {
                    let v = match v { Some(EmulationValue::Text(t)) => Some(t), _ => None };
                    store.orientation.set(v, contexts.as_deref(), user_contexts.as_deref(), owner);
                }
                (EmulationFeature::ScreenSettings, v) => {
                    let v = match v { Some(EmulationValue::ScreenArea(w, h)) => Some((w, h)), _ => None };
                    store.screen.set(v, contexts.as_deref(), user_contexts.as_deref(), owner);
                }
                (EmulationFeature::Geolocation, v) => {
                    let v = match v { Some(EmulationValue::Geolocation(g)) => Some(g), _ => None };
                    store.geolocation.set(v, contexts.as_deref(), user_contexts.as_deref(), owner);
                }
                (EmulationFeature::MediaFeatures, v) => {
                    let v = match v { Some(EmulationValue::MediaFeatures(m)) => Some(m), _ => None };
                    store.media.set(v, contexts.as_deref(), user_contexts.as_deref(), owner);
                }
                (EmulationFeature::NetworkConditions, v) => {
                    let v = match v { Some(EmulationValue::Offline(b)) => Some(b), _ => None };
                    store.network.set(v, contexts.as_deref(), user_contexts.as_deref(), owner);
                }
                (EmulationFeature::Scripting, v) => {
                    let v = match v { Some(EmulationValue::Scripting(b)) => Some(b), _ => None };
                    store.scripting.set(v, contexts.as_deref(), user_contexts.as_deref(), owner);
                }
            }
            if matches!(feature, EmulationFeature::Timezone | EmulationFeature::Locale) {
                if let Some(ctxs) = &user_contexts {
                    let tabs: Vec<u64> = self
                        .browser
                        .tabs()
                        .iter()
                        .filter(|t| ctxs.iter().any(|c| c == &t.browser_context_id))
                        .map(|t| t.id)
                        .collect();
                    for tab in tabs {
                        match feature {
                            EmulationFeature::Timezone => store.timezone.prune_tab(tab),
                            _ => store.locale.prune_tab(tab),
                        }
                    }
                }
            }
        }
        self.apply_emulation_all_tabs();
        Ok(())
    }

    /// M249: session end cleanup — remove exactly the
    /// entries that session owned, re-apply everywhere.
    pub fn clear_emulation_session(&mut self, session: &str) {
        self.emulation.borrow_mut().clear_session(session);
        self.apply_emulation_all_tabs();
    }

    fn apply_emulation_all_tabs(&mut self) {
        let tab_ids: Vec<u64> = self.browser.tabs().iter().map(|t| t.id).collect();
        for tab_id in tab_ids {
            self.apply_emulation_to_tab(tab_id);
        }
    }

    /// M249: push the store-resolved values into one tab's
    /// runtime cells. UA/locale/orientation/screen always
    /// set from resolution (CDP sets none of them);
    /// timezone/touch only while the store owns them, so a
    /// CDP-set value is not clobbered by an empty store.
    fn apply_emulation_to_tab(&mut self, tab_id: u64) {
        let Some(ctx) = self
            .browser
            .tabs()
            .iter()
            .find(|t| t.id == tab_id)
            .map(|t| t.browser_context_id.clone())
        else {
            return;
        };
        let resolved = self.emulation.borrow().resolve(Some(tab_id), &ctx);
        // M250: effective offline/media computed before the
        // tab borrow (disjoint fields, one borrow checker).
        let offline = self.offline_tabs.contains(&tab_id)
            || resolved.network_offline == Some(true);
        let (scheme, motion) = self.effective_media(&resolved);
        let is_active = tab_id == self.browser.active_tab().id;
        let Some(tab) = self.js_runtimes.get_mut(&tab_id) else {
            return;
        };
        if resolved.timezone.is_some() {
            tab.emulation_tz_owned = true;
            tab.timezone_override = resolved.timezone.clone();
        } else if tab.emulation_tz_owned {
            tab.emulation_tz_owned = false;
            tab.timezone_override = None;
        }
        if resolved.touch.is_some() {
            tab.emulation_touch_owned = true;
            tab.max_touch_points = resolved.touch.unwrap_or(0);
        } else if tab.emulation_touch_owned {
            tab.emulation_touch_owned = false;
            tab.max_touch_points = 0;
        }
        let tz = tab.timezone_override.clone();
        let mtp = tab.max_touch_points;
        if let Some(mut rt) = tab.runtime_mut() {
            rt.set_timezone_override(tz.as_deref());
            rt.set_max_touch_points(mtp);
            rt.set_user_agent_override(resolved.user_agent.as_deref());
            rt.set_locale_override(resolved.locale.as_deref());
            rt.set_screen_area_override(resolved.screen);
            rt.set_orientation_override(resolved.orientation.as_deref());
            rt.set_geolocation_override(resolved.geolocation.as_ref().map(|g| match g {
                GeolocationOverride::Coordinates {
                    latitude,
                    longitude,
                    accuracy,
                    altitude,
                    altitude_accuracy,
                    heading,
                    speed,
                } => veyra_js::GeolocationOverride::Coordinates {
                    latitude: *latitude,
                    longitude: *longitude,
                    accuracy: *accuracy,
                    altitude: *altitude,
                    altitude_accuracy: *altitude_accuracy,
                    heading: *heading,
                    speed: *speed,
                },
                GeolocationOverride::PositionUnavailable => {
                    veyra_js::GeolocationOverride::PositionUnavailable
                }
            }));
            rt.set_media_preferences(scheme, motion);
            rt.set_offline(offline);
        }
        for worker in tab.worker_runtimes.values() {
            let mut rt = worker.runtime.borrow_mut();
            rt.set_user_agent_override(resolved.user_agent.as_deref());
            rt.set_locale_override(resolved.locale.as_deref());
            rt.set_offline(offline);
        }
        // M250: the style pass reads the engine-global
        // scheme/motion — keep them at the ACTIVE tab's
        // effective values so computed style flips with
        // the override (and only for that tab).
        if is_active
            && (self.color_scheme != scheme || self.reduced_motion != motion)
        {
            self.color_scheme = scheme;
            self.reduced_motion = motion;
            let vp = self.viewport();
            self.apply_viewport(vp.width, vp.height);
            self.mark_style_dirty();
        }
    }

    /// M250: effective media preferences for one resolved
    /// tab (BiDi feature override over the CDP base).
    fn effective_media(
        &self,
        resolved: &ResolvedEmulation,
    ) -> (ColorScheme, ReducedMotion) {
        let media = resolved.media.unwrap_or_default();
        (
            media.color_scheme.unwrap_or(self.media_base_scheme),
            media.reduced_motion.unwrap_or(self.media_base_motion),
        )
    }

    /// M250: sync the engine-global scheme/motion to the
    /// active tab's effective media (tab switches and the
    /// style pass call this; cheap resolve, dirty only on
    /// a real change).
    fn sync_active_media(&mut self) {
        let tab_id = self.browser.active_tab().id;
        let ctx = self
            .browser
            .tabs()
            .iter()
            .find(|t| t.id == tab_id)
            .map(|t| t.browser_context_id.clone())
            .unwrap_or_default();
        let resolved = self.emulation.borrow().resolve(Some(tab_id), &ctx);
        let (scheme, motion) = self.effective_media(&resolved);
        if self.color_scheme != scheme || self.reduced_motion != motion {
            self.color_scheme = scheme;
            self.reduced_motion = motion;
            self.mark_style_dirty();
        }
    }

    /// M250: is scripting enabled for one tab (engine flag
    /// AND no BiDi scripting override disabling it)?
    fn scripting_enabled_for_tab(&self, tab_id: u64) -> bool {
        if !self.scripts_enabled {
            return false;
        }
        let ctx = self
            .browser
            .tabs()
            .iter()
            .find(|t| t.id == tab_id)
            .map(|t| t.browser_context_id.clone())
            .unwrap_or_default();
        self.emulation.borrow().scripting.resolve(Some(tab_id), &ctx) != Some(false)
    }

    /// M245: BiDi `browser.setDownloadBehavior`.
    pub fn set_download_behavior(
        &mut self,
        behavior: String,
        destination_folder: Option<String>,
        user_contexts: Option<Vec<String>>,
    ) {
        let entry = DownloadBehavior {
            behavior,
            destination_folder,
        };
        match user_contexts {
            Some(list) => {
                for ctx in list {
                    self.download_behaviors
                        .insert(Some(ctx), entry.clone());
                }
            }
            None => {
                self.download_behaviors.insert(None, entry);
            }
        }
    }

    fn download_behavior_for(&self, context: &str) -> Option<DownloadBehavior> {
        self.download_behaviors
            .get(&Some(context.to_string()))
            .or_else(|| self.download_behaviors.get(&None))
            .cloned()
    }

    /// Delete cookies of one context matching ALL given
    /// filters (`None` = wildcard) (M42). Unknown context →
    /// error.
    pub fn delete_cookies_for_context(
        &mut self,
        context: &str,
        name: Option<&str>,
        domain: Option<&str>,
        path: Option<&str>,
    ) -> Result<(), String> {
        if !self.context_exists(context) {
            return Err(format!("no such browser context: {context}"));
        }
        self.http_client
            .borrow_mut()
            .delete_cookies_for_context(context, name, domain, path);
        Ok(())
    }

    /// The active tab's loader id (M39), or `""` before that
    /// tab's first navigation (its entry was not created yet).
    pub fn current_loader_id(&self) -> &str {
        self.tab_js_ref(self.browser.active_tab().id)
            .map(|tab| tab.current_loader_id.as_str())
            .unwrap_or("")
    }

    fn mark_style_dirty(&mut self) {
        self.style_engine.mark_dirty();
        self.style_map = None;
        self.style_doc_ptr = 0;
        // Styles feed layout: a style change invalidates the tree.
        self.layout_engine.mark_dirty();
        // Layout feeds paint: the display list is stale too.
        self.paint_engine.mark_dirty();
        // Paint feeds the compositor: layers are stale too.
        self.compositor_dirty = true;
    }

    /// Public invalidation hook for shells: call after mutating the
    /// active document directly (DOM tree ops do not notify the engine).
    pub fn mark_styles_dirty(&mut self) {
        self.mark_style_dirty();
    }

    /// Public invalidation hook for layout only (geometry changed
    /// without a style change, e.g. viewport resize is handled by
    /// `layout()` itself).
    pub fn mark_layout_dirty(&mut self) {
        self.layout_engine.mark_dirty();
        self.paint_engine.mark_dirty();
        self.compositor_dirty = true;
    }

    /// Public invalidation hook for paint only (the display list is
    /// stale, e.g. after a paint-affecting change that left style
    /// and layout untouched).
    pub fn mark_paint_dirty(&mut self) {
        self.paint_engine.mark_dirty();
        self.compositor_dirty = true;
    }

    /// Public invalidation hook for the compositor only (layers are
    /// stale, e.g. after a change that left style, layout and paint
    /// untouched). The next composite rebuilds the layers.
    pub fn mark_compositor_dirty(&mut self) {
        self.compositor_dirty = true;
    }

    // -- JavaScript (M7) ------------------------------------------------

    /// (Re)create one tab's per-document JS runtime after a
    /// parse, and reset that tab's run-once guard (M41). Called
    /// from `load_html` and from `navigate` on local schemes
    /// (`navigate_network` goes through `load_html`), and
    /// lazily by `tab_js_for` when a tab's JS state is first
    /// touched. A failed construction leaves the tab's runtime
    /// `None` and records the error in its `js_setup_errors`;
    /// the document still loads, scripts just never run.
    ///
    /// Two phases, because the runtime is built from the tab's
    /// document (an immutable borrow of the browser) while the
    /// new `TabJs` entry is assembled afterwards: phase 1
    /// builds the runtime + clones the document url/root;
    /// phase 2 replaces the tab's entry with a fresh one,
    /// PRESERVING the loader id (minted by
    /// `begin_navigation` before this runs), the touch
    /// emulation (set by the session before navigation) and
    /// the network log (already emptied by the caller).
    /// Everything else resets: a new document starts with an
    /// empty geometry map (M35) and style snapshot (M37),
    /// no active touches (M40), no scripts run yet, and a
    /// fresh DOM registry (M27) and network sink (M39).
    fn setup_js_for(&mut self, tab_id: u64) {
        // Phase 1: build the runtime from the tab's document.
        // Immutable borrow of the browser only; the runtime is
        // owned, so no borrow survives into phase 2.
        let prepared = {
            let Some(tab) = self.browser.tabs().iter().find(|t| t.id == tab_id) else {
                return;
            };
            let Some(doc) = tab.document.as_ref() else {
                // No document yet (a tab created but never
                // navigated — impossible today: new tabs load
                // about:blank; still, be honest): an entry with
                // no runtime, the old `js_runtime: None`.
                self.js_runtimes
                    .entry(tab_id)
                    .or_insert_with(TabJs::new_empty);
                return;
            };
            let doc_url = doc
                .url
                .clone()
                .unwrap_or_else(|| "about:blank".to_string());
            let doc_root = doc.root.clone();
            // M42: the tab's browser context id — the fetch hook
            // and the module hook capture it, so a subresource or
            // a `fetch()` from this tab reads that context's jar
            // and cache. The id is immutable for the tab's
            // lifetime (`Tab::browser_context_id`), so the capture
            // stays valid across navigations.
            let ctx_id = tab.browser_context_id.clone();
            // M52 Tier 2: the tab's history length at the time
            // this runtime is built — `window.history.length`.
            // The length only changes on a navigation, which
            // rebuilds the runtime, so a snapshot is exact.
            // (M160: the current index travels with it — the
            // binding's synchronous pushState fold reads it.)
            let history_len = tab.history.len();
            let history_index = tab.history.current_index().unwrap_or(0);
            let new_runtime = BoaRuntime::new(doc);
            (
                new_runtime,
                doc_url,
                doc_root,
                ctx_id,
                history_len,
                history_index,
            )
        };
        let (runtime_result, doc_url, doc_root, ctx_id, history_len, history_index) = prepared;
        // Phase 2: fresh per-tab state, preserving the loader
        // id, the touch emulation and the network log (see the
        // doc comment above).
        // M120: kill the old tab's workers FIRST (release
        // their runtimes, record one `Destroyed` event each,
        // drop their CDP target ids, prune `worker_hosts`) —
        // before the old `TabJs` is removed below, so the
        // `Destroyed` events still carry the right ids.
        // The collect inside is the worker half of the M47
        // collection below (the old runtime's own collect
        // still runs — the two free different realms).
        #[cfg(feature = "js")]
        self.kill_workers_of_tab(tab_id);
        // M179: the old document's frames die with it
        // (Destroyed events before the old TabJs drops).
        self.kill_frames_of_tab(tab_id);
        // M47 Phase 4: after the old runtime drops, run a full
        // Boa heap collection. `release_document()` breaks the
        // Rust-side cycle, but the dead realm's `document` wrapper
        // (native data holding the old root) is a Boa heap object
        // and only a collection frees it — that wrapper was the
        // 1 remaining old-root holder. `old` drops at the end of
        // the match arm below, so the collection must run after
        // this `let`; collecting while the old runtime is still
        // alive would collect nothing (its `Context` roots the
        // realm). Only when an old runtime was actually released.
        let mut released_old_runtime = false;
        let (preserved_log, preserved_loader, preserved_mtp, preserved_dpr, preserved_tz, preserved_console, preserved_sandbox_console, preserved_emu_tz, preserved_emu_touch) =
            match self.js_runtimes.remove(&tab_id) {
                Some(old) => {
                    // M161: preserve the main runtime's console
                    // log BEFORE `release_document()` clears it
                    // below — console output recorded during a
                    // navigation-triggering command (e.g.
                    // Playwright's `setContent` tag) must survive
                    // the rebuild, or the actor's watermark diff
                    // never sees it (the M21 console hole:
                    // console entries from a navigation-draining
                    // evaluate used to die with the old realm).
                    // Script errors are NOT preserved: the
                    // actor's `script_errors_new` is already
                    // recreation-aware (it takes ALL post-load
                    // errors when navigated), while the console
                    // diff is positional — preserving the log
                    // keeps the `before` watermark exact.
                    let preserved_console = old
                        .runtime_ref()
                        .map(|rt| rt.console_logs().to_vec())
                        .unwrap_or_else(|| old.preserved_console.clone());
                    let mut preserved_sandbox_console = old.preserved_sandbox_console.clone();
                    for (name, rt) in &old.sandbox_runtimes {
                        preserved_sandbox_console
                            .insert(name.clone(), rt.borrow().console_logs().to_vec());
                    }
                    // M47 Phase 2: release the old runtime's
                    // document state BEFORE the new style map is
                    // computed. Its HostState holds the style hook
                    // (→ the old style snapshot), the document
                    // root, and JS callbacks that root the old
                    // realm in Boa's thread-local heap — a plain
                    // drop leaves all of it alive through the
                    // rebuild peak (see
                    // `BoaRuntime::release_document`).
                    if let Some(mut rt) = old.runtime_mut() {
                        rt.release_document();
                        released_old_runtime = true;
                    }
                    // M111: release EVERY sandbox runtime of
                    // the old tab BEFORE the old `TabJs` drops
                    // (M47 discipline — same ordering as the
                    // main runtime above): they share the old
                    // tab's document state, and a plain drop
                    // would leave their Boa heap objects alive
                    // past the rebuild peak. Never release the
                    // main runtime while a sandbox runtime is
                    // still alive and expected to read the
                    // document — they die together here, on
                    // navigation.
                    for mut rt in old.sandbox_runtimes.values().map(|rc| rc.borrow_mut()) {
                        rt.release_document();
                        released_old_runtime = true;
                    }
                    (
                        old.network_log,
                        old.current_loader_id,
                        old.max_touch_points,
                        old.device_pixel_ratio,
                        old.timezone_override,
                        preserved_console,
                        preserved_sandbox_console,
                        old.emulation_tz_owned,
                        old.emulation_touch_owned,
                    )
                }
                None => (NetworkLog::new(), mint_loader_id(), 0, 1.0, None, Vec::new(), HashMap::new(), false, false),
            };
        if released_old_runtime {
            // `old` dropped at the end of the match arm above; its
            // Context is gone, so the dead realm is unreachable and
            // the collection frees the `document` wrapper (and with
            // it the old DOM tree). Collecting while the old
            // runtime is still alive would collect nothing.
            veyra_js::force_collect();
        }
        // M201 H3: document policy from response headers
        // (pending) + <meta http-equiv> in the document.
        let header_policy = self.pending_document_policy.take();
        // M202: store the header policy on the current
        // history entry so traversal restores it (meta CSP
        // re-merges from the stored HTML each load).
        if let Some(hp) = &header_policy {
            if let Some(tab) = self.browser.tab_mut(tab_id) {
                tab.history.set_current_policy(Some(hp.clone()));
            }
        }
        let mut policy = header_policy.unwrap_or_default();
        merge_meta_policy(&doc_root, &mut policy);
        // M271: BiDi setBypassCSP — drop CSP for this tab
        // only (permissions/referrer/frame options stay).
        if self.bypass_csp_tabs.contains(&tab_id) {
            policy.csp.clear();
        }
        let document_referrer =
            self.pending_document_referrer.take().unwrap_or_default();
        let mut tab = TabJs {
            runtime: None,
            sandbox_runtimes: HashMap::new(),
            worker_runtimes: HashMap::new(),
            dom_registry: DomRegistry::new(),
            bidi_node_store: crate::bidi_nodes::BidiNodeStore::new(),
            geometry_map: Rc::new(RefCell::new(HashMap::new())),
            image_states: Rc::new(RefCell::new(HashMap::new())),
            style_snapshot: Rc::new(RefCell::new(HashMap::new())),
            style_live: LiveStyle::new(),
            active_touches: HashMap::new(),
            scripts_run: false,
            network_log: preserved_log,
            current_loader_id: preserved_loader,
            network_sink: Rc::new(RefCell::new(Vec::new())),
            max_touch_points: preserved_mtp,
            device_pixel_ratio: preserved_dpr,
            timezone_override: preserved_tz,
            emulation_tz_owned: preserved_emu_tz,
            emulation_touch_owned: preserved_emu_touch,
            js_setup_errors: Vec::new(),
            preserved_console: Vec::new(),
            preserved_sandbox_console,
            frames: crate::frames::FrameState::new(),
            policy: policy.clone(),
            #[cfg(feature = "resources")]
            dyn_seen: HashSet::new(),
            #[cfg(feature = "resources")]
            dyn_nodes: Vec::new(),
            #[cfg(feature = "resources")]
            dyn_queue: Vec::new(),
            #[cfg(feature = "resources")]
            dyn_seeded: false,
        };
        match runtime_result {
            Ok(mut runtime) => {
                self.install_runtime_hooks(
                    tab_id,
                    &mut runtime,
                    doc_url.clone(),
                    &doc_root,
                    ctx_id,
                    history_len,
                    history_index,
                    tab.max_touch_points,
                    tab.timezone_override.clone(),
                    &tab.network_sink,
                    &tab.image_states,
                    &tab.style_snapshot,
                    &tab.style_live,
                    &tab.geometry_map,
                    policy.clone(),
                    doc_url.clone(),
                );
                runtime.set_device_pixel_ratio(tab.device_pixel_ratio);
                runtime.set_document_policy(policy.clone(), None);
                runtime.set_document_referrer(document_referrer.clone());
                // M161: restore the preserved console log into
                // the fresh runtime (see the capture above) —
                // entries recorded during a navigation-triggering
                // command keep their positions, so the actor's
                // watermark diff still delivers exactly them.
                runtime.restore_console_logs(preserved_console);
                tab.runtime = Some(Rc::new(RefCell::new(runtime)));
                // M179: point the frame registry at the fresh
                // top window + install it into the main runtime
                // (iframe contentWindow/contentDocument resolve
                // through it).
                crate::frames::install_registry_on_tab(&mut tab, &doc_url, &doc_root);
                tab.frames.registry.borrow_mut().top_policy = policy.clone();
            }
            Err(err) => {
                tab.js_setup_errors.push(err);
            }
        }
        self.js_runtimes.insert(tab_id, tab);
        // M249: emulation store resolution for the fresh
        // runtime (global/userContext entries reach new tabs).
        self.apply_emulation_to_tab(tab_id);
        // M85: a fresh runtime means a fresh document — the old
        // document's canvas bitmaps must not survive into the
        // new one (a reused node address would paint stale
        // pixels). Only when the tab being set up IS the active
        // one: a lazy setup for a background tab must not wipe
        // the active tab's map (that tab re-syncs in `paint()`
        // when it becomes active).
        if tab_id == self.browser.active_tab().id {
            self.canvas_tab = None;
            self.paint_engine.set_canvas_bitmaps(HashMap::new());
        }
    }

    /// Install the engine hooks on a fresh runtime (M111):
    /// the fetch / module-fetch / layout / scroll / image /
    /// style / storage / indexedDB / hit-test hooks plus the
    /// per-runtime setters (max script bytes, touch points,
    /// history length/state, viewport). Factored out of
    /// `setup_js_for` so `ensure_sandbox_runtime` installs the
    /// SAME hooks on a sandbox runtime — the hook closures are
    /// `Rc`s, cloning them shares the engine state, so a
    /// sandbox's `fetch()` / `localStorage` / `getComputedStyle`
    /// behave exactly like the main realm's. `doc_url` / `ctx_id`
    /// are owned because the closures move them in.
    #[allow(clippy::too_many_arguments)]
    fn install_runtime_hooks(
        &mut self,
        tab_id: u64,
        runtime: &mut BoaRuntime,
        doc_url: String,
        doc_root: &NodeRef,
        ctx_id: String,
        history_len: usize,
        history_index: usize,
        max_touch_points: u32,
        timezone_override: Option<String>,
        network_sink: &Rc<RefCell<Vec<NetworkFetchRecord>>>,
        image_states: &Rc<RefCell<HashMap<String, ImageState>>>,
        style_snapshot: &Rc<RefCell<HashMap<usize, Rc<ComputedStyle>>>>,
        style_live: &Rc<LiveStyle>,
        geometry_map: &Rc<RefCell<HashMap<usize, LayoutRect>>>,
        policy: veyra_core::DocumentPolicy,
        // M202 H5: top-level document URL (SameSite
        // site-for-cookies) — == doc_url for the main
        // realm, the outermost ancestor for a frame realm.
        top_level_url: String,
    ) {
        // M219: cloned before doc_url moves into hooks below.
        let hook_doc_url = doc_url.clone();
        // M49/M51: the storage + indexedDB hooks capture the
        // tab's browser context id (immutable for the tab's
        // lifetime), derived here from `ctx_id`.
        let storage_ctx_id = ctx_id.clone();
    runtime.set_max_script_bytes(self.max_script_bytes);
    // M40: the emulated touch-point count
    // (`navigator.maxTouchPoints`) — forwarded on
    // every document load, so a toggle survives a
    // navigation.
    runtime.set_max_touch_points(max_touch_points);
    // M147: the timezone override — forwarded on every
    // document load, so a set survives a navigation.
    runtime.set_timezone_override(timezone_override.as_deref());
    // M147: the clipboard store — the per-context `Rc`,
    // created on first use, installed into every fresh
    // runtime of the context (main AND sandbox: the
    // `install_runtime_hooks` call in
    // `ensure_sandbox_runtime` passes the same `ctx_id`,
    // so a sandbox realm shares the tab's clipboard).
    // Worker runtimes are built WITHOUT this call (see
    // `create_worker_runtime`) — workers have no
    // `navigator.clipboard`, their `navigator` is absent.
    let clipboard_store = self
        .clipboard_stores
        .entry(ctx_id.clone())
        .or_insert_with(|| Rc::new(RefCell::new(ClipboardStore::new())))
        .clone();
    runtime.set_clipboard_store(clipboard_store);
    // M245: user-prompt hook — blocks on the automation
    // broker while a BiDi session handles dialogs.
    {
        let broker = self.automation_broker.clone();
        let prompt_ctx = ctx_id.clone();
        runtime.set_prompt_hook(Rc::new(move |kind, message, default| {
            broker.open_prompt(tab_id, &prompt_ctx, kind, message, default)
        }));
    }
    // M218: offline flag survives runtime rebuilds.
    if self.offline_tabs.contains(&tab_id) { runtime.set_offline(true); }
    // M217: cross-tab window registry + this tab's identity.
    // The tab's entry is minted on first runtime install and
    // reused across navigations/realms; url/origin sync only
    // from the TOP document (frame installs pass the frame
    // URL, which must not overwrite the tab's).
    {
        let tab_url = self
            .browser
            .tabs()
            .iter()
            .find(|t| t.id == tab_id)
            .map(|t| t.url.clone());
        let mut registry = self.window_registry.borrow_mut();
        let window_id = match registry.id_of_tab(tab_id) {
            Some(id) => id,
            None => registry.mint(WindowEntry {
                tab_id: Some(tab_id),
                context_id: Some(ctx_id.clone()),
                name: String::new(),
                url: doc_url.clone(),
                origin: "null".to_string(),
                closed: false,
                opener: None,
            }),
        };
        if tab_url.as_deref() == Some(doc_url.as_str()) && doc_url != "about:blank" {
            if let Some(entry) = registry.get_mut(window_id) {
                entry.url = doc_url.clone();
                entry.origin = veyra_core::parse_url(&doc_url)
                    .map(|u| u.serialize_origin())
                    .unwrap_or_else(|_| "null".to_string());
                entry.closed = false;
            }
        }
        drop(registry);
        runtime.set_window_registry(
            self.window_registry.clone(),
            tab_id,
            window_id,
            ctx_id.clone(),
        );
    }
    // M202: HSTS lookup for ws: -> wss: upgrade.
    {
        let client = self.http_client.clone();
        runtime.set_hsts_hook(Rc::new(move |host: &str| {
            client.borrow().hsts_applies(host)
        }));
    }
    // M52 Tier 2: `window.history.length`.
    runtime.set_history_length(history_len);
    // M160: the current history index — the binding's
    // synchronous pushState fold reads it.
    runtime.set_history_index(history_index);
    // M57: sync the per-tab history-state vector to
    // the (possibly just-pushed) history, then inject
    // the current entry's state into the fresh runtime.
    // `setup_js_for` runs AFTER the push/replace in
    // `load_html_impl`, so the vector sees the final
    // length; a plain navigation extends it with
    // `None` (no state), a traversal leaves it alone.
    let current_state = self.history_state_for(tab_id);
    runtime.set_history_state(current_state);
    // M8: the `fetch()` hook, backed by the resource
    // loader (same client, cache, cookies, redirect and
    // TLS rules as navigation). Without the `resources`
    // feature there is no hook, so `fetch()` rejects.
    #[cfg(feature = "resources")]
    {
        let loader = self.loader_for(&ctx_id);
        let fetch_network_sink = Rc::clone(network_sink);
        let fetch_doc_url = doc_url.clone();
        let fetch_context_id = ctx_id.clone();
        let fetch_referrer_policy = policy.referrer_policy.clone();
        let fetch_top_level = top_level_url.clone();
        let fetch_extra = self.extra_headers.clone();
        let fetch_emu = self.emulation.clone();
        let fetch_tab_id = tab_id;
        let hook: FetchHook = Rc::new(
            move |url: &str,
                  method: &str,
                  headers: &[(String, String)],
                  body: Option<&[u8]>,
                  credentials: CredentialsMode| {
                let mut loader = loader.borrow_mut();
                // M42: the fetch runs in the tab's
                // browser context (its jar + cache).
                // M140: the credentials channel — the
                // mode the binding parsed, with the
                // document URL as the request origin.
                // M249: emulation UA/Accept-Language under
                // explicit extra headers (extra wins).
                let with_emu = merge_extra_headers(
                    headers,
                    &fetch_emu.borrow().headers(Some(fetch_tab_id), &fetch_context_id),
                );
                let merged = merge_extra_headers(
                    &with_emu,
                    &fetch_extra
                        .borrow()
                        .resolve(Some(fetch_tab_id), &fetch_context_id),
                );
                match loader.fetch_api(
                    &fetch_context_id,
                    url,
                    &merged,
                    method,
                    body,
                    Some(FetchCredentials {
                        mode: credentials,
                        origin: fetch_doc_url.clone(),
                    }),
                    fetch_referrer_policy.clone(),
                    Some(fetch_top_level.clone()),
                ) {
                    Ok(api) => {
                        // M39: record the fetch for the
                        // network log (drained by
                        // `after_js`). M65: the record
                        // carries the real method +
                        // request body, so `getData`
                        // can return them.
                        fetch_network_sink.borrow_mut().push(NetworkFetchRecord {
                            request_id: next_request_id(),
                            url: url.to_string(),
                            final_url: api.final_url.clone(),
                            document_url: fetch_doc_url.clone(),
                            kind: NetworkKind::Fetch,
                            method: method.to_string(),
                            request_body: body.map(|b| b.to_vec()),
                            status: Some(api.status),
                            headers: api.headers.clone(),
                            mime_type: content_type_of(&api.headers),
                            body: Some(api.body.clone()),
                            redirects: api.redirects.clone(),
                            error_text: None,
                            http_response: None,
                            // M59: the fetch API response
                            // carries the negotiated
                            // version + cache flag.
                            version: api.version.clone(),
                            from_cache: api.from_cache,
                        });
                        Ok(FetchResult {
                            status: api.status,
                            headers: api.headers,
                            body: api.body,
                            final_url: api.final_url,
                            // M152: `Response.redirected` —
                            // Fetch §5.5 (URL list size > 1
                            // iff at least one hop was
                            // followed); the hops are already
                            // carried on the HttpResponse.
                            redirected: !api.redirects.is_empty(),
                        })
                    }
                    Err(message) => {
                        // M39: a failed fetch is
                        // `loadingFailed` with the
                        // mapped `net::ERR_*` text
                        // (or `ERR_FAILED` when the
                        // failure was a cap, not a
                        // transport error).
                        let error_text = loader
                            .last_net_error()
                            .map(veyra_net::net_error_text)
                            .unwrap_or("net::ERR_FAILED")
                            .to_string();
                        fetch_network_sink.borrow_mut().push(NetworkFetchRecord {
                            request_id: next_request_id(),
                            url: url.to_string(),
                            final_url: url.to_string(),
                            document_url: fetch_doc_url.clone(),
                            kind: NetworkKind::Fetch,
                            method: method.to_string(),
                            request_body: body.map(|b| b.to_vec()),
                            status: None,
                            headers: vec![],
                            mime_type: String::new(),
                            body: None,
                            redirects: vec![],
                            error_text: Some(error_text),
                            http_response: None,
                            // M59: unused on the failure
                            // path — no response was
                            // received to chain from.
                            version: String::new(),
                            from_cache: false,
                        });
                        Err(message)
                    }
                }
            },
        );
        // M270: SW script fetch/update + SW realm fetch use
        // the same network path (bypassing interception).
        self.sw_store.borrow_mut().network = Some(hook.clone());
        runtime.set_fetch_hook(hook);
        // M220 A200-M7: WebSocket handshake cookies from the
        // same context jar.
        {
            let client = self.http_client.clone();
            let ws_ctx_id = ctx_id.clone();
            runtime.set_ws_cookie_hook(Rc::new(move |ws_url, doc_url| {
                client
                    .borrow()
                    .cookie_header_for_ws(&ws_ctx_id, ws_url, doc_url)
            }));
        }
        // M233: document.cookie over the same context jar.
        {
            let client = self.http_client.clone();
            let cookie_ctx_id = ctx_id.clone();
            runtime.set_document_cookie_hook(Rc::new(move |doc_url, set_value| {
                match set_value {
                    Some(value) => {
                        client
                            .borrow()
                            .set_document_cookie(&cookie_ctx_id, doc_url, value);
                        String::new()
                    }
                    None => client.borrow().document_cookie(&cookie_ctx_id, doc_url),
                }
            }));
        }
        // M208 (A200-H11): the async fetch/XHR hook. Each
        // accepted request runs on its own thread over a
        // FORKED client (own tokio runtime + pool; cookie
        // jar / cache / HSTS shared via `Arc` inside the
        // client — the M46 preload shape) with a fresh
        // `ResourceLoader`, and the result returns over an
        // mpsc channel the runtime polls in `tick`. A fork
        // refusal (test doubles) or a full queue returns
        // `None` and the binding falls back to the sync hook
        // above, exactly the pre-M208 path. Concurrency is
        // capped globally: at most 6 requests on the wire,
        // at most 64 accepted (running + queued) — beyond
        // that, sync fallback instead of unbounded threads.
        // The network record cannot ride the `Rc` sink from a
        // thread, so it goes to `async_network_sink`.
        {
            let async_client = self.http_client.clone();
            let async_sink = self.async_network_sink.clone();
            let async_doc_url = doc_url.clone();
            let async_context_id = ctx_id.clone();
            let async_referrer_policy = policy.referrer_policy.clone();
            let async_top_level = top_level_url.clone();
            let async_max_resources = self.loader_max_resources;
            let async_max_bytes = self.loader_max_bytes_per_resource;
            let async_tab_id = tab_id;
            let async_extra = self.extra_headers.clone();
            let async_emu = self.emulation.clone();
            let async_hook: veyra_js::AsyncFetchHook = Rc::new(
                move |req: veyra_js::AsyncFetchRequest| {
                    use std::sync::{Arc, Condvar, Mutex, OnceLock};
                    // (accepted, running) under one mutex.
                    static SLOTS: OnceLock<Arc<(Mutex<(usize, usize)>, Condvar)>> =
                        OnceLock::new();
                    let slots = SLOTS
                        .get_or_init(|| Arc::new((Mutex::new((0, 0)), Condvar::new())))
                        .clone();
                    {
                        let mut counts =
                            slots.0.lock().unwrap_or_else(|e| e.into_inner());
                        if counts.0 >= 64 {
                            return None;
                        }
                        counts.0 += 1;
                    }
                    let release_accepted = |slots: &Arc<(Mutex<(usize, usize)>, Condvar)>| {
                        let mut counts =
                            slots.0.lock().unwrap_or_else(|e| e.into_inner());
                        counts.0 = counts.0.saturating_sub(1);
                        slots.1.notify_all();
                    };
                    let forked = match async_client.borrow().fork() {
                        Ok(forked) => forked,
                        Err(_) => {
                            release_accepted(&slots);
                            return None;
                        }
                    };
                    let (tx, rx) = std::sync::mpsc::channel();
                    let sink = async_sink.clone();
                    let doc_url = async_doc_url.clone();
                    let context_id = async_context_id.clone();
                    let referrer_policy = async_referrer_policy.clone();
                    let top_level = async_top_level.clone();
                    let extra = merge_extra_headers(
                        &async_emu.borrow().headers(Some(async_tab_id), &async_context_id),
                        &async_extra
                            .borrow()
                            .resolve(Some(async_tab_id), &async_context_id),
                    );
                    let thread_slots = slots.clone();
                    let spawned = std::thread::Builder::new()
                        .name("veyra-fetch".to_string())
                        .spawn(move || {
                            // Wait for a wire slot (max 6).
                            {
                                let mut counts = thread_slots
                                    .0
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner());
                                while counts.1 >= 6 {
                                    counts = thread_slots
                                        .1
                                        .wait(counts)
                                        .unwrap_or_else(|e| e.into_inner());
                                }
                                counts.1 += 1;
                            }
                            let client: Rc<RefCell<Box<dyn HttpClient>>> =
                                Rc::new(RefCell::new(forked));
                            let mut loader = ResourceLoader::new(client);
                            loader.set_max_resources(async_max_resources);
                            loader.set_max_bytes_per_resource(async_max_bytes);
                            let merged = merge_extra_headers(&req.headers, &extra);
                            let outcome = match loader.fetch_api(
                                &context_id,
                                &req.url,
                                &merged,
                                &req.method,
                                req.body.as_deref(),
                                Some(FetchCredentials {
                                    mode: req.credentials,
                                    origin: doc_url.clone(),
                                }),
                                referrer_policy,
                                Some(top_level),
                            ) {
                                Ok(api) => {
                                    let record = NetworkFetchRecord {
                                        request_id: next_request_id(),
                                        url: req.url.clone(),
                                        final_url: api.final_url.clone(),
                                        document_url: doc_url.clone(),
                                        kind: NetworkKind::Fetch,
                                        method: req.method.clone(),
                                        request_body: req.body.clone(),
                                        status: Some(api.status),
                                        headers: api.headers.clone(),
                                        mime_type: content_type_of(&api.headers),
                                        body: Some(api.body.clone()),
                                        redirects: api.redirects.clone(),
                                        error_text: None,
                                        http_response: None,
                                        version: api.version.clone(),
                                        from_cache: api.from_cache,
                                    };
                                    sink.lock()
                                        .unwrap_or_else(|e| e.into_inner())
                                        .push((async_tab_id, record));
                                    Ok(FetchResult {
                                        status: api.status,
                                        headers: api.headers,
                                        body: api.body,
                                        final_url: api.final_url,
                                        redirected: !api.redirects.is_empty(),
                                    })
                                }
                                Err(message) => {
                                    let error_text = loader
                                        .last_net_error()
                                        .map(veyra_net::net_error_text)
                                        .unwrap_or("net::ERR_FAILED")
                                        .to_string();
                                    let record = NetworkFetchRecord {
                                        request_id: next_request_id(),
                                        url: req.url.clone(),
                                        final_url: req.url.clone(),
                                        document_url: doc_url.clone(),
                                        kind: NetworkKind::Fetch,
                                        method: req.method.clone(),
                                        request_body: req.body.clone(),
                                        status: None,
                                        headers: vec![],
                                        mime_type: String::new(),
                                        body: None,
                                        redirects: vec![],
                                        error_text: Some(error_text),
                                        http_response: None,
                                        version: String::new(),
                                        from_cache: false,
                                    };
                                    sink.lock()
                                        .unwrap_or_else(|e| e.into_inner())
                                        .push((async_tab_id, record));
                                    Err(message)
                                }
                            };
                            // Receiver may be gone (abort /
                            // navigation) — that is the design.
                            let _ = tx.send(outcome);
                            let mut counts = thread_slots
                                .0
                                .lock()
                                .unwrap_or_else(|e| e.into_inner());
                            counts.0 = counts.0.saturating_sub(1);
                            counts.1 = counts.1.saturating_sub(1);
                            thread_slots.1.notify_all();
                        });
                    match spawned {
                        Ok(_) => Some(rx),
                        Err(_) => {
                            release_accepted(&slots);
                            None
                        }
                    }
                },
            );
            runtime.set_async_fetch_hook(async_hook);
        }
        // M10: the module-import hook, backed by the
        // resource loader's `fetch` (same MIME gate
        // and caps as classic scripts — module sources
        // count toward the document's resource caps).
        // Loaded module sources are pushed into the
        // shared sink for `run_scripts` to drain into
        // `loaded_resources`; failures are recorded in
        // the loader's errors and synced the same way.
        // M142: the hook takes the importing module's
        // credentials mode (decided by the loader, §2.2)
        // and runs the §4.10 CORS check on the response
        // — the import path's ONE check site.
        let module_loader = self.loader_for(&ctx_id);
        let module_sink = self.module_resources.clone();
        let module_network_sink = Rc::clone(network_sink);
        let module_policy = policy.clone();
        let module_doc_url = doc_url.clone();
        let module_top_level = top_level_url.clone();
        let module_ctx_id = ctx_id.clone();
        let module_hook: ModuleFetchHook = Rc::new(move |url: &str, mode: CredentialsMode| {
            // M202: upgrade-insecure-requests for imports.
            let upgraded;
            let url = if module_policy.upgrade_insecure_requests() {
                upgraded =
                    veyra_core::upgraded_url(url).unwrap_or_else(|| url.to_string());
                upgraded.as_str()
            } else {
                url
            };
            // M201 H3: CSP script-src for module imports.
            if !module_policy.allows_url("script-src", &module_doc_url, url) {
                return Err("blocked by Content Security Policy".to_string());
            }
            let mut loader = module_loader.borrow_mut();
            match loader.fetch(&ResourceRequest {
                url: url.to_string(),
                kind: ResourceKind::Script,
                referrer: doc_url.clone(),
                // M42: the module fetch runs in the
                // tab's browser context.
                context_id: module_ctx_id.clone(),
                request_id: None,
                method: "GET".to_string(),
                body: None,
                // M142: the importing module's credentials
                // mode — the request travels through the
                // M140 credentials channel (per-hop cookies,
                // `Origin` on cross-origin hops) and the
                // response is CORS-checked below.
                module_credentials: Some(mode),
                referrer_policy: module_policy.referrer_policy.clone(),
                top_level: Some(module_top_level.clone()),
                headers: Vec::new(),
            }) {
                Ok(loaded) => {
                    // M142: the import path's ONE CORS check
                    // site — §4.10 on the response the loader
                    // already fetched (per-hop, sticky taint).
                    // A failure refuses the module even though
                    // the HTTP fetch succeeded: the response IS
                    // recorded for the network log (status +
                    // headers + body arrived) with the CORS
                    // message as the error, the source never
                    // reaches the module loader, and the CORS
                    // message is the import's `TypeError`
                    // (verbatim — the loader wraps the hook's
                    // `Err` in `TypeError`). Js-only: without the
                    // `js` feature modules never run, so there is
                    // nothing to refuse — and `cors_check_module_
                    // fetch` lives in the js-gated `cors` module.
                    #[cfg(feature = "js")]
                    if let Err(cors_msg) = veyra_js::cors_check_module_fetch(
                        &doc_url,
                        mode,
                        &loaded.redirects,
                        &loaded.final_url,
                        &loaded.headers,
                    ) {
                        module_network_sink.borrow_mut().push(NetworkFetchRecord {
                            request_id: next_request_id(),
                            url: url.to_string(),
                            final_url: loaded.final_url.clone(),
                            document_url: doc_url.clone(),
                            kind: NetworkKind::Script,
                            method: "GET".to_string(),
                            request_body: None,
                            status: Some(loaded.status),
                            headers: loaded.headers.clone(),
                            mime_type: loaded.content_type.clone(),
                            body: Some(loaded.body.clone()),
                            redirects: loaded.redirects.clone(),
                            error_text: Some(cors_msg.clone()),
                            http_response: None,
                            version: loaded.version.clone(),
                            from_cache: loaded.from_cache,
                        });
                        return Err(cors_msg);
                    }
                    let source = loaded.decoded_text(false);
                    // M39: record the module fetch for
                    // the network log (kind Script).
                    module_network_sink.borrow_mut().push(NetworkFetchRecord {
                        request_id: next_request_id(),
                        url: url.to_string(),
                        final_url: loaded.final_url.clone(),
                        document_url: doc_url.clone(),
                        kind: NetworkKind::Script,
                        method: "GET".to_string(),
                        request_body: None,
                        status: Some(loaded.status),
                        headers: loaded.headers.clone(),
                        mime_type: loaded.content_type.clone(),
                        body: Some(loaded.body.clone()),
                        redirects: loaded.redirects.clone(),
                        error_text: None,
                        http_response: None,
                        // M59: from the loader, which
                        // threads the client's version.
                        version: loaded.version.clone(),
                        from_cache: loaded.from_cache,
                    });
                    module_sink.borrow_mut().push(loaded);
                    Ok(source)
                }
                Err(err) => {
                    // M142: CORS-before-MIME (§2.7) — a loader
                    // error that carries its response (404 /
                    // `BadContentType` / `TooLarge`) is
                    // CORS-checked on that response; a CORS
                    // failure replaces the error on the JS
                    // surface (the loader's own error log keeps
                    // its single original entry — it is NOT
                    // re-recorded here). Js-only, as above.
                    if let Some(resp) = &err.http_response {
                        #[cfg(feature = "js")]
                        if let Err(cors_msg) = veyra_js::cors_check_module_fetch(
                            &doc_url,
                            mode,
                            &resp.redirects,
                            &resp.final_url,
                            &resp.headers,
                        ) {
                            module_network_sink.borrow_mut().push(NetworkFetchRecord {
                                request_id: next_request_id(),
                                url: url.to_string(),
                                final_url: resp.final_url.clone(),
                                document_url: doc_url.clone(),
                                kind: NetworkKind::Script,
                                method: "GET".to_string(),
                                request_body: None,
                                status: Some(resp.status),
                                headers: resp.headers.clone(),
                                mime_type: String::new(),
                                body: Some(resp.body.clone()),
                                redirects: resp.redirects.clone(),
                                error_text: Some(cors_msg.clone()),
                                http_response: err.http_response.clone(),
                                version: resp.version.clone(),
                                from_cache: resp.from_cache,
                            });
                            return Err(cors_msg);
                        }
                    }
                    // M39: a failed module import is
                    // recorded for the network log:
                    // with the received response when
                    // the loader has one (4xx/5xx —
                    // `record_fetch` emits the
                    // response chain from it), else
                    // `loadingFailed` with the mapped
                    // `net::ERR_*` text.
                    let error_text = loader
                        .last_net_error()
                        .map(veyra_net::net_error_text)
                        .unwrap_or("net::ERR_FAILED")
                        .to_string();
                    module_network_sink.borrow_mut().push(NetworkFetchRecord {
                        request_id: next_request_id(),
                        url: url.to_string(),
                        final_url: url.to_string(),
                        document_url: doc_url.clone(),
                        kind: NetworkKind::Script,
                        method: "GET".to_string(),
                        request_body: None,
                        status: None,
                        headers: vec![],
                        mime_type: String::new(),
                        body: None,
                        redirects: vec![],
                        error_text: Some(error_text),
                        http_response: err.http_response.clone(),
                        // M59: unused on the failure
                        // path (see the fetch site).
                        version: String::new(),
                        from_cache: false,
                    });
                    Err(err.reason)
                }
            }
        });
        runtime.set_module_fetch_hook(module_hook);
    }
    // M35: the `getBoundingClientRect()` layout hook,
    // backed by the geometry map (refreshed on every
    // layout rebuild). A plain pointer lookup — no
    // layout work happens inside the hook.
    // M88: the rect is the VIEWPORT-space rect — the
    // layout-space box minus the cumulative scroll
    // offsets of the node's scroll-container ancestors
    // (`adjust`) and minus the document scroll offset
    // (`doc_offset`). The document offset stays out
    // of the map (document scroll is then O(1), not
    // O(nodes)).
    let layout_geometry_map = Rc::clone(geometry_map);
    let scroll_maps = runtime.scroll_maps();
    // M232: synchronous layout flush (forced reflow). When
    // the DOM mutated since the geometry map was last
    // flushed (mutation generation moved), recompute
    // styles + layout from the live DOM inside the hook —
    // the M219 live-style precedent — and merge the fresh
    // geometry/scroll info before answering. Main document
    // only (frame roots keep the merged map, like the
    // style hook). Merge (not replace) preserves frame
    // entries; removed-node entries may linger until the
    // next engine layout replaces the map wholesale.
    let flush_live = Rc::clone(style_live);
    let flush_root = doc_root.clone();
    let flush_doc_url = hook_doc_url.clone();
    let flush_policy = policy.clone();
    let flush_generation = runtime.mutation_generation();
    let flush_style_generation = runtime.style_generation();
    let flush_geometry = Rc::clone(geometry_map);
    let flush_scroll = runtime.scroll_maps();
    // M273: shared lite flag + counters for this context.
    let flush_rendering = self.rendering_shared_for(&ctx_id);
    style_live.viewport.set((self.layout_engine.viewport.width, self.layout_engine.viewport.height));
    let layout_hook: LayoutHook = Rc::new(move |node: &NodeRef| {
        let generation = flush_generation.get();
        if (generation != flush_live.flushed_generation.get()
            || flush_live.layout_pending.get())
            && (flush_live.root_ptr.get() == Rc::as_ptr(&flush_root) as usize
                || flush_live.root_ptr.get() == 0)
        {
            // M273 hook-force: first geometry read in lite
            // (or after viewport move) flushes style+layout
            // synchronously from shared state. Reentrancy:
            // same M232 path — no Engine borrow held, DOM
            // node borrows are scoped inside helpers.
            flush_live.root_ptr.set(Rc::as_ptr(&flush_root) as usize);
            flush_live.layout_pending.set(false);
            if flush_rendering.lite.get() {
                flush_rendering.forced.set(flush_rendering.forced.get() + 1);
            }
            flush_live.flushed_generation.set(generation);
            // M260: reuse the shared cached style map when
            // the style generation matches (a preceding
            // getComputedStyle already paid the restyle).
            ensure_style_cache(
                &flush_live,
                &flush_root,
                &flush_doc_url,
                &flush_policy,
                flush_style_generation.get(),
            );
            let cache = flush_live.cache.borrow();
            let styles = &cache.as_ref().expect("cache ensured").1;
            // M269: skip the full layout when nothing layout
            // can observe changed since the last flush.
            let (vw, vh) = flush_live.viewport.get();
            let dom_fp = layout_dom_fingerprint(&flush_root, (vw, vh));
            let entries: Vec<(usize, Rc<ComputedStyle>)> = styles
                .entries
                .iter()
                .map(|(n, s)| (Rc::as_ptr(n) as usize, Rc::clone(s)))
                .collect();
            let unchanged = {
                let last = flush_live.last_layout.borrow();
                match &*last {
                    Some((fp, prev)) => {
                        *fp == dom_fp
                            && prev.len() == entries.len()
                            && prev.iter().zip(entries.iter()).all(|((p1, s1), (p2, s2))| {
                                p1 == p2 && (Rc::ptr_eq(s1, s2) || **s1 == **s2)
                            })
                    }
                    None => false,
                }
            };
            if unchanged {
                return layout_geometry_map
                    .borrow()
                    .get(&(Rc::as_ptr(node) as usize))
                    .copied()
                    .map(|rect| {
                        let (ax, ay) = scroll_maps
                            .adjust
                            .borrow()
                            .get(&(Rc::as_ptr(node) as usize))
                            .copied()
                            .unwrap_or((0.0, 0.0));
                        let (dx, dy) = scroll_maps.doc_offset.get();
                        (rect.x - ax - dx, rect.y - ay - dy, rect.width, rect.height)
                    });
            }
            *flush_live.last_layout.borrow_mut() = Some((dom_fp, entries));
            let doc = veyra_dom::Document {
                root: flush_root.clone(),
                quirks_mode: flush_live.quirks.get(),
                url: Some(flush_doc_url.clone()),
            };
            let (w, h) = flush_live.viewport.get();
            let tree = veyra_layout::layout_document(
                &doc,
                styles,
                LayoutSize::new(w, h),
                &FallbackMeasurer,
            );
            crate::dom::merge_geometry_map(&flush_geometry, &tree);
            crate::dom::refresh_scroll_info(&flush_scroll, &tree, &flush_root, (w, h));
        }
        let rect = layout_geometry_map
            .borrow()
            .get(&(Rc::as_ptr(node) as usize))
            .copied()?;
        let (ax, ay) = scroll_maps
            .adjust
            .borrow()
            .get(&(Rc::as_ptr(node) as usize))
            .copied()
            .unwrap_or((0.0, 0.0));
        let (dx, dy) = scroll_maps.doc_offset.get();
        Some((
            rect.x - ax - dx,
            rect.y - ay - dy,
            rect.width,
            rect.height,
        ))
    });
    runtime.set_layout_hook(layout_hook.clone());
    // M88: the scroll hook — the ONLY write path from
    // JS into the engine's scroll state. The closure
    // captures the runtime's shared `ScrollMaps` and
    // the document root; `apply_scroll` clamps,
    // updates the `adjust` map, and records the dirty
    // nodes the engine drains in `after_js_for`. The
    // document element routes to the document offset
    // (see `is_document_element` in veyra-js).
    let scroll_maps = runtime.scroll_maps();
    let scroll_root = doc_root.clone();
    let scroll_hook: ScrollHook = Rc::new(move |node: &NodeRef, x: f32, y: f32| {
        veyra_js::apply_scroll(&scroll_maps, &scroll_root, node, x, y)
    });
    runtime.set_scroll_hook(scroll_hook);
    // M54: the `complete` / `naturalWidth` /
    // `naturalHeight` image hook, backed by the
    // tab's image-state map (populated by
    // `load_images` after the runtime is set up —
    // the map is empty until then, so `complete`
    // reads `false` for every URL before the
    // subresource load runs; `load_images` fills it
    // before any script can observe the result).
    // Same plain URL lookup as the layout hook.
    let image_states = Rc::clone(image_states);
    let image_hook: ImageHook = Rc::new(move |url: &str| {
        image_states.borrow().get(url).copied()
    });
    runtime.set_image_hook(image_hook);
    // M240: decoded pixels for canvas drawImage(img) /
    // createPattern(img), from the shared image cache under
    // this runtime's context id.
    {
        let image_cache = Rc::clone(&self.image_cache);
        let pixels_ctx_id = ctx_id.clone();
        runtime.set_image_pixels_hook(Rc::new(move |url: &str| {
            image_cache.borrow().get(&pixels_ctx_id, url)
        }));
    }
    // M37: the `getComputedStyle()` / `checkVisibility()`
    // style hook, backed by the style snapshot
    // (populated on every style rebuild). Same plain
    // pointer lookup as the layout hook; a node with
    // no entry (detached, or style not computed yet)
    // yields `None` and the binding falls back to
    // initial values.
    let style_snapshot = Rc::clone(style_snapshot);
    // M219: dynamic <style> insertion/update inside one
    // script restyles synchronously: when the style/link
    // fingerprint moved since the engine's last style pass
    // (main document only — frame roots keep the snapshot),
    // recompute from the live DOM (UA + inline fresh +
    // external/expanded sheets from the last pass).
    let style_live = Rc::clone(style_live);
    let style_root = doc_root.clone();
    let style_doc_url = hook_doc_url.clone();
    let style_policy = policy.clone();
    // M232: any DOM mutation (class/style/attribute/tree)
    // also restyles synchronously on read — the cache key
    // carries the mutation generation alongside the
    // style-element fingerprint.
    let style_generation = runtime.style_generation();
    let style_hook: StyleHook = Rc::new(move |node: &NodeRef| {
        let key = Rc::as_ptr(node) as usize;
        if style_live.root_ptr.get() == Rc::as_ptr(&style_root) as usize
            || style_live.root_ptr.get() == 0
        {
            let generation = style_generation.get();
            if generation != 0 || style_live.root_ptr.get() == 0 {
                // M260: cache (generation+viewport) first;
                // the fingerprint walk runs only inside
                // ensure_style_cache on a generation miss.
                ensure_style_cache(
                    &style_live,
                    &style_root,
                    &style_doc_url,
                    &style_policy,
                    generation,
                );
                let cache = style_live.cache.borrow();
                if let Some((_, _, map)) = &*cache {
                    if let Some(style) = map.get(&key) {
                        return Some(Rc::clone(style));
                    }
                }
            }
        }
        style_snapshot.borrow().get(&key).cloned()
    });
    runtime.set_style_hook(style_hook);
    // M49: the `localStorage` / `sessionStorage`
    // hook, backed by the engine's `StorageMaps`.
    // Local is keyed by the tab's browser context +
    // origin (survives navigation and tab close);
    // session by the tab id + origin (survives
    // reload in the same tab, dies with it). The
    // context id is immutable for the tab's lifetime,
    // so the capture stays valid across navigations.
    let storage_maps = self.storage_maps.clone();
    // M51: cloned here — the storage hook below
    // moves `storage_ctx_id` into its closure, so
    // the idb hook must take its own clone first.
    let idb_ctx_id = storage_ctx_id.clone();
    let cache_ctx_id = storage_ctx_id.clone();
    let storage_hook: StorageHook = Rc::new(move |kind, origin| {
        let mut maps = storage_maps.borrow_mut();
        match kind {
            StorageKind::Local => maps.local_store(&storage_ctx_id, origin),
            StorageKind::Session => maps.session_store(tab_id, origin),
        }
    });
    runtime.set_storage_hook(storage_hook);
    // M51: the `indexedDB` hook, backed by the
    // engine's `IdbMaps`. Keyed by the tab's browser
    // context + origin (survives navigation and tab
    // close, dies on context dispose / `clear_data`).
    // The origin string is resolved per call by the
    // binding from the tab's current document URL;
    // the hook only stamps it with the context id.
    let idb_maps = self.idb_maps.clone();
    let idb_hook: IdbHook = Rc::new(move |origin| IdbOrigin {
        maps: idb_maps.clone(),
        context: idb_ctx_id.clone(),
        origin: origin.to_string(),
    });
    runtime.set_idb_hook(idb_hook);
    // M261: Cache Storage hook, same partition shape.
    // M270: disk-enabled contexts use the SW store's
    // persisted partitions; others stay in-memory clean.
    let cache_maps = self.cache_maps.clone();
    let sw_store_c = self.sw_store.clone();
    let cache_hook: CacheHook = Rc::new(move |origin| {
        if sw_store_c.borrow().disk_enabled(&cache_ctx_id) {
            let eff = sw_store_c.borrow().effective_context(&cache_ctx_id);
            sw_store_c.borrow_mut().cache_storage(&eff, origin)
        } else {
            cache_maps.borrow_mut().storage(&cache_ctx_id, origin)
        }
    });
    runtime.set_cache_hook(cache_hook);
    // M270: service-worker store + client identity.
    {
        let eff_ctx = self.sw_store.borrow().effective_context(&ctx_id);
        let client_id = self
            .sw_store
            .borrow_mut()
            .register_client(&eff_ctx, tab_id, &hook_doc_url);
        runtime.set_sw_store(self.sw_store.clone(), &eff_ctx, &client_id);
    }
    // M37: the `elementFromPoint()` / `elementsFromPoint()`
    // hit-test hook, backed by the geometry map (the
    // M35 map — hit-testing reuses the border boxes
    // layout already computed, never lays out itself).
    // The document root is cloned into the closure
    // (an owned `NodeRef`, not a borrow of `self`).
    // M88: the hit test is done in VIEWPORT space, so
    // the layout-space map is translated by the same
    // scroll offsets as the layout hook — per-node
    // container `adjust` plus the document offset —
    // and `hit_test` applies them to the rects.
    let geometry_map = Rc::clone(geometry_map);
    let scroll_maps = runtime.scroll_maps();
    let hit_root = doc_root.clone();
    let hit_layout_hook = layout_hook.clone();
    let hit_test_hook: HitTestHook = Rc::new(move |x, y| {
        // M273: elementFromPoint is a geometry boundary.
        let _ = hit_layout_hook(&hit_root);
        crate::dom::hit_test(
            &geometry_map.borrow(),
            &scroll_maps.adjust.borrow(),
            scroll_maps.doc_offset.get(),
            &hit_root,
            x,
            y,
        )
    });
    runtime.set_hit_test_hook(hit_test_hook);
    // M12 Fase B: the fresh runtime starts at the
    // engine's current viewport so `window.innerWidth`
    // / `innerHeight` are correct from the first
    // script, even if a shell laid out at a non-
    // default size before this document loaded.
    let (w, h) = (
        self.layout_engine.viewport.width,
        self.layout_engine.viewport.height,
    );
    runtime.set_viewport(w, h);
    }

    /// Get-or-create one tab's sandbox runtime (M111): a fresh
    /// Boa global over the tab's shared document state, with the
    /// same hooks as the main runtime. Lazy — the first evaluate
    /// / call / preload in a sandbox creates it; navigation drops
    /// the whole `TabJs`, so the next evaluate with the same name
    /// creates a FRESH global under the SAME realm id (the M107
    /// "same ids, new origin" contract). Honest error when the
    /// tab has no main runtime (no document loaded) — the same
    /// "no JavaScript runtime" error `evaluate_js` returns.
    pub fn ensure_sandbox_runtime(&mut self, tab_id: u64, name: &str) -> Result<(), JsError> {
        if let Some(tab) = self.js_runtimes.get(&tab_id) {
            if tab.sandbox_runtimes.contains_key(name) {
                return Ok(());
            }
        }
        // The browser context id + history length come from the
        // live tab (not the runtime): the sandbox is built from
        // the tab's CURRENT document, like `setup_js_for`.
        // (M160: the current history index travels with the
        // length — the binding's pushState fold reads it.)
        let (ctx_id, history_len, history_index) = match self.browser.tabs().iter().find(|t| t.id == tab_id) {
            Some(tab) => (
                tab.browser_context_id.clone(),
                tab.history.len(),
                tab.history.current_index().unwrap_or(0),
            ),
            None => {
                return Err(JsError::new("no JavaScript runtime: no document loaded"));
            }
        };
        // (`install_runtime_hooks` syncs the history state
        // itself, from the live history.)
        // M121: the main borrow lives in this block only — a
        // `Ref`'s Drop extends its borrow to the end of its
        // scope, so the borrow must end before `self` is used
        // mutably below (install hooks, insert the sandbox).
        let tab = self.tab_js_for(tab_id);
        let policy = tab.policy.clone();
        let (shared, doc_url, doc_root, network_sink, image_states, style_snapshot, style_live, geometry_map, max_touch_points, timezone_override) = {
            let Some(main) = tab.runtime_ref() else {
                return Err(JsError::new("no JavaScript runtime: no document loaded"));
            };
            // The shared handle is the source of truth — never
            // rebuild from the `Document` (it would fork the DOM).
            (
                main.shared_doc(),
                main.document_url()
                    .unwrap_or_else(|| "about:blank".to_string()),
                main.document_root(),
                tab.network_sink.clone(),
                tab.image_states.clone(),
                tab.style_snapshot.clone(),
                tab.style_live.clone(),
                tab.geometry_map.clone(),
                tab.max_touch_points,
                tab.timezone_override.clone(),
            )
        };
        let mut sandbox = BoaRuntime::new_sandbox(&shared)?;
        // M121: point the sandbox at the main runtime — the
        // merged walk runs the main realm's listeners for the
        // same (node, type, phase) inside the sandbox walk.
        // `tab.runtime` is `Some` here (the block above returned
        // early when it was not); the `if let` is belt-and-braces
        // for a future caller that reaches this line without a
        // main runtime. js-gated: without the `js` feature there
        // is no sandbox walk at all — `BoaRuntime::set_merged_peer`
        // does not exist in the stub runtime, and the TND build
        // (`-p veyra-engine-api --no-default-features`) failed
        // with E0599 until this gate was added.
        #[cfg(feature = "js")]
        if let Some(main) = tab.runtime.clone() {
            sandbox.set_merged_peer(main);
        }
        self.install_runtime_hooks(
            tab_id,
            &mut sandbox,
            doc_url.clone(),
            &doc_root,
            ctx_id,
            history_len,
            history_index,
            max_touch_points,
            timezone_override,
            &network_sink,
            &image_states,
            &style_snapshot,
            &style_live,
            &geometry_map,
            policy,
            doc_url,
        );
        // M179: the sandbox realm resolves iframes through the
        // same registry (its document is the tab's document).
        if let Some(tab) = self.js_runtimes.get(&tab_id) {
            sandbox.set_frame_registry(tab.frames.registry.clone(), None);
        }
        if let Some(tab) = self.js_runtimes.get(&tab_id) {
            if let Some(logs) = tab.preserved_sandbox_console.get(name) {
                sandbox.restore_console_logs(logs.clone());
            }
        }
        self.js_runtimes
            .get_mut(&tab_id)
            .expect("entry just created")
            .sandbox_runtimes
            .insert(name.to_string(), Rc::new(RefCell::new(sandbox)));
        Ok(())
    }

    /// The single invalidation point for DOM mutation (M7): JS
    /// bindings set a flag on the runtime; `Engine` polls it after
    /// every JS entry point (`after_js`) and calls this. It marks
    /// styles dirty, which chains into layout, paint and
    /// compositor invalidation — so the next `composite_now()`
    /// re-runs style/layout/paint and the change is visible in
    /// pixels. Shells that mutate the DOM directly should call
    /// this (or `mark_styles_dirty`) too.
    pub fn note_dom_mutation(&mut self) {
        self.mark_style_dirty();
    }

    /// Poll one tab's runtime mutation flag and invalidate once
    /// when a binding mutated the DOM. Called after every JS
    /// entry point. The active tab's version; `after_js_for`
    /// is the per-tab primary (the tick loop uses it for
    /// background tabs).
    fn after_js(&mut self) {
        let id = self.browser.active_tab().id;
        self.after_js_for(id);
    }

    /// The realm-aware `after_js` (M111): drains the deferred
    /// actions of the realm that ran, for the active tab.
    fn after_js_in_realm(&mut self, sandbox: Option<&str>) {
        let id = self.browser.active_tab().id;
        self.after_js_for_in_realm(id, sandbox);
    }

    /// Poll the runtime's mutation flag for one tab (M41) and
    /// invalidate once when a binding mutated the DOM. A tab
    /// with no entry has no runtime and no records — no entry
    /// is created here (the tick loop must not mint runtimes
    /// for tabs that never ran JS). Main-realm shorthand for
    /// `after_js_for_in_realm` (M111).
    fn after_js_for(&mut self, tab_id: u64) {
        self.after_js_for_in_realm(tab_id, None)
    }

    /// The realm-aware drain (M111): `sandbox: Some(name)`
    /// drains the sandbox runtime that ran, `None` the main
    /// one. M111 INVARIANT: every deferred action drained here
    /// (history / submit / navigate / mutation / canvas /
    /// scroll) lives in `SharedDocState` — the SAME fields no
    /// matter which runtime of the tab runs the drain — so
    /// draining from the running realm is equivalent to
    /// draining from the main one, and each JS entry point
    /// drains exactly once, from the realm that ran.
    fn after_js_for_in_realm(&mut self, tab_id: u64, sandbox: Option<&str>) {
        // M202: drain queued CSP violation reports from the
        // top realm and every frame realm, POST best-effort.
        // Done FIRST: the drains below may navigate and
        // replace the runtimes that queued them.
        {
            let mut batches: Vec<(
                veyra_core::DocumentPolicy,
                String,
                Vec<(String, String)>,
            )> = Vec::new();
            if let Some(tab) = self.js_runtimes.get(&tab_id) {
                let mut runtimes: Vec<SharedRuntime> = Vec::new();
                if let Some(rt) = &tab.runtime {
                    runtimes.push(rt.clone());
                }
                for rt in tab.sandbox_runtimes.values() {
                    runtimes.push(rt.clone());
                }
                {
                    let registry = tab.frames.registry.borrow();
                    for entry in registry.frames.values() {
                        runtimes.push(entry.runtime.clone());
                    }
                }
                for rt in runtimes {
                    let reports = rt.borrow_mut().take_csp_reports();
                    if !reports.is_empty() {
                        // Policy/URL of the reporting document:
                        // read back through the tab/frame state
                        // is not per-runtime here; the top
                        // policy is the fallback and frame
                        // batches are matched by URL below.
                        batches.push((
                            tab.policy.clone(),
                            self.browser
                                .tabs()
                                .iter()
                                .find(|t| t.id == tab_id)
                                .map(|t| t.url.clone())
                                .unwrap_or_default(),
                            reports,
                        ));
                    }
                }
            }
            for (policy, url, reports) in batches {
                self.send_csp_reports(&policy, &url, &reports);
            }
        }
        // M121: no dispatch drain anymore — a sandbox dispatch
        // runs the main realm's listeners synchronously inside
        // the merged walk, so there is nothing to replay here.
        // A main handler's DOM mutations are already visible to
        // the `take_mutated` snapshot below (the merged walk ran
        // inside this command's JS entry point).
        let mutated = match self.js_runtimes.get_mut(&tab_id) {
            Some(tab) => Self::running_runtime(tab, sandbox)
                .map(|runtime| runtime.borrow_mut().take_mutated())
                .unwrap_or(false),
            None => false,
        };
        if mutated {
            self.note_dom_mutation();
        }
        // M85: snapshot dirty canvas surfaces into the paint
        // engine — but ONLY for the active tab. The paint
        // engine is single-document (the active tab's); a
        // background tab's drawings stay in its own runtime
        // until it becomes active, when `paint()` re-syncs
        // them (see `canvas_tab`). Paint-dirty only: the
        // snapshot marks the paint engine dirty, never style
        // or layout.
        #[cfg(feature = "js")]
        {
            if tab_id == self.browser.active_tab().id {
                let bitmaps = match self.js_runtimes.get_mut(&tab_id) {
                    Some(tab) => Self::running_runtime(tab, sandbox)
                        .and_then(|runtime| runtime.borrow_mut().take_canvas_bitmaps()),
                    None => None,
                };
                if let Some(bitmaps) = bitmaps {
                    self.canvas_tab = Some(tab_id);
                    self.paint_engine.set_canvas_bitmaps(bitmaps);
                    // Paint-dirty alone is NOT enough: the
                    // compositor rebuilds its layers only when
                    // `compositor_dirty` is set (`ensure_compositor`
                    // returns early otherwise), so a fillRect
                    // would rebuild the display list yet keep
                    // rasterizing the old one. `mark_paint_dirty`
                    // is the canvas semantic — style/layout
                    // untouched, display list + layers stale.
                    self.mark_paint_dirty();
                }
            }
        }
        // M88: sync JS scrolls to the compositor — but ONLY
        // for the active tab (the compositor is single-
        // document). The bindings update the shared maps
        // synchronously, so reads inside the script are already
        // correct; this drain only moves the pixels. A
        // background tab's scrolls wait in its maps until the
        // tab becomes active — `ensure_compositor` re-applies
        // them when the layers are rebuilt for it. No
        // compositor yet (nothing composited) → the offsets
        // stay in the maps; the same re-apply picks them up
        // when the layers are first built.
        #[cfg(feature = "js")]
        {
            if tab_id == self.browser.active_tab().id {
                let updates = match self.js_runtimes.get_mut(&tab_id) {
                    Some(tab) => Self::running_runtime(tab, sandbox)
                        .map(|runtime| runtime.borrow().scroll_maps().take_updates()),
                    None => None,
                };
                if let Some(updates) = updates {
                    if !updates.nodes.is_empty() || updates.document.is_some() {
                        if let Some(compositor) = self.compositor.as_mut() {
                            for (node, x, y) in updates.nodes {
                                compositor.set_scroll_by_node(&node, x, y);
                            }
                            if let Some((x, y)) = updates.document {
                                // A moved document offset moves
                                // the layer clamp window with it:
                                // mark the layers for rebuild
                                // before the next composite, or
                                // child layers below the old fold
                                // keep their empty rasters (see
                                // `build_layers`).
                                if compositor.set_document_scroll(x, y) {
                                    self.compositor_dirty = true;
                                }
                            }
                        }
                    }
                }
            }
        }
        // M39: drain the network records the JS hooks observed
        // (`fetch()` + module imports) into the log. Runs after
        // every JS entry point, so records from `evaluate`,
        // `call_function_on`, `run_scripts` and timer ticks all
        // land before the actor drains the pending events.
        #[cfg(feature = "resources")]
        {
            let (mut records, loader_id) = match self.js_runtimes.get_mut(&tab_id) {
                Some(tab) => (
                    std::mem::take(&mut *tab.network_sink.borrow_mut()),
                    tab.current_loader_id.clone(),
                ),
                None => (Vec::new(), String::new()),
            };
            // M208: async fetch/XHR thread records for this
            // tab, drained at the same point (tick_js calls
            // after_js_for per tab, so a completion landing
            // between ticks is recorded on the next one).
            {
                let mut sink = self
                    .async_network_sink
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                let mut rest = Vec::new();
                for (owner, rec) in sink.drain(..) {
                    if owner == tab_id {
                        records.push(rec);
                    } else if self.js_runtimes.contains_key(&owner) {
                        rest.push((owner, rec));
                    }
                    // else: the owning tab is gone — drop the
                    // record instead of leaking it in the sink.
                }
                *sink = rest;
            }
            for rec in records {
                if let Some(tab) = self.js_runtimes.get_mut(&tab_id) {
                    tab.network_log.record_fetch(rec, &loader_id);
                }
            }
        }
        // M57: drain deferred history actions in call order. The
        // drain TAKES the actions (never inline from JS) because
        // the engine is mid-evaluation when JS runs. The loop
        // re-takes after each batch: a `popstate` listener may
        // queue more actions (a traversal dispatches `popstate`
        // on the new runtime, whose listener can call `back()`
        // again) — those apply next, in order. Each iteration
        // consumes ≥1 action and a traversal that hits an end is
        // a no-op that queues nothing, so the loop terminates.
        loop {
            let actions = match self.js_runtimes.get_mut(&tab_id) {
                Some(tab) => Self::running_runtime(tab, sandbox)
                    .map(|runtime| runtime.borrow_mut().take_history_actions())
                    .unwrap_or_default(),
                None => Vec::new(),
            };
            if actions.is_empty() {
                break;
            }
            for action in actions {
                self.apply_history_action(tab_id, action);
            }
        }
        // M120: drain worker lifecycle actions (`new Worker()`
        // / `terminate()` / worker `close()`), then the
        // workers' outbound `postMessage` payloads — BEFORE
        // the submit / navigate drains: a `new Worker()` in
        // the same entry point as a navigation must still
        // start (and be killed by that navigation), not be
        // dropped with the old document's shared state.
        // Worker actions drain from the SHARED state, so
        // draining from any runtime of the tab is equivalent.
        #[cfg(feature = "js")]
        {
            self.drain_worker_actions(tab_id);
            self.drain_worker_outbound(tab_id);
        }
        // M66: drain deferred form submissions in call order.
        // Single take (not a loop like history): each action
        // navigates, and actions queued by the NEW document's
        // own scripts are drained by that navigation's own
        // `after_js` — a loop here would let a page that
        // submits on load recurse the drain unboundedly.
        // Network-gated: without `network` there is no
        // navigation to drain into (the actions stay queued
        // and are dropped with the runtime, like history
        // actions in a no-`js` build).
        #[cfg(feature = "network")]
        {
            let submits = match self.js_runtimes.get_mut(&tab_id) {
                Some(tab) => Self::running_runtime(tab, sandbox)
                    .map(|runtime| runtime.borrow_mut().take_submit_actions())
                    .unwrap_or_default(),
                None => Vec::new(),
            };
            for action in submits {
                // M214: form target=_blank/named opens a popup.
                if matches!(action.target.as_deref(), Some(t) if t != "_self" && t != "_top" && t != "_parent") {
                    self.open_popup(
                        tab_id,
                        None,
                        &action.url,
                        action.target.as_deref(),
                        &action.method,
                        action.body,
                        action.content_type.as_deref(),
                        action.referrer_policy.clone(),
                        None,
                        action.noopener,
                    );
                    continue;
                }
                if self.browser.switch_to_tab(tab_id) {
                    // M202: form referrerpolicy attribute.
                    self.next_nav_referrer_policy =
                        action.referrer_policy.clone();
                    if let Err(e) = self.navigate_with_body_typed(
                        &action.url,
                        &action.method,
                        action.body,
                        action.content_type.as_deref(),
                    ) {
                        self.report_drain_error(tab_id, "form submission navigation", &e);
                    }
                }
            }
        }
        // M67: drain deferred anchor navigations in call
        // order, right after the form submissions. Same
        // single-take shape (not a loop): each action
        // navigates, and the new document's own scripts are
        // drained by that navigation's own `after_js`.
        #[cfg(feature = "network")]
        {
            let navigations = match self.js_runtimes.get_mut(&tab_id) {
                Some(tab) => Self::running_runtime(tab, sandbox)
                    .map(|runtime| runtime.borrow_mut().take_navigate_actions())
                    .unwrap_or_default(),
                None => Vec::new(),
            };
            for action in navigations {
                // M214: _blank/named (anchor or window.open)
                // opens a popup tab instead of navigating.
                if matches!(action.target.as_deref(), Some(t) if t != "_self" && t != "_top" && t != "_parent") {
                    self.open_popup(
                        tab_id,
                        None,
                        &action.url,
                        action.target.as_deref(),
                        "GET",
                        None,
                        None,
                        action.referrer_policy.clone(),
                        action.window_id,
                        action.noopener,
                    );
                    continue;
                }
                if self.browser.switch_to_tab(tab_id) {
                    // M100/M104: a fragment-only navigation
                    // pushes a new history entry (no refetch);
                    // anything else navigates. M174: a `replace`
                    // action replaces the current entry instead
                    // of pushing, in both branches.
                    if !self.apply_fragment_only(tab_id, &action.url, action.replace) {
                        // M202: anchor referrerpolicy attribute.
                        self.next_nav_referrer_policy =
                            action.referrer_policy.clone();
                        let nav = if action.replace {
                            self.navigate_with_body_replace(&action.url, "GET", None)
                        } else {
                            self.navigate_with_body(&action.url, "GET", None)
                        };
                        if let Err(e) = nav {
                            self.report_drain_error(tab_id, "navigation", &e);
                        }
                    }
                }
            }
        }
        // M174: drain deferred `location.reload()` calls, right
        // after the navigations and before the `document.write`
        // rewrite (a reload rebuilds the runtime, like a
        // rewrite, so the rewrite stays last). Each reload
        // re-fetches / re-runs the current document via the
        // CDP `Page.reload` path — no push, no hashchange.
        #[cfg(feature = "js")]
        {
            let reloads = match self.js_runtimes.get_mut(&tab_id) {
                Some(tab) => Self::running_runtime(tab, sandbox)
                    .map(|runtime| runtime.borrow_mut().take_reload_actions())
                    .unwrap_or_default(),
                None => Vec::new(),
            };
            for _action in reloads {
                if self.browser.switch_to_tab(tab_id) {
                    let _ = self.reload_with_loader(mint_loader_id());
                }
            }
        }
        // M161: drain the queued `document.write` rewrite
        // LAST — after history / submit / navigate: the
        // rewrite rebuilds the runtime (`setup_js_for`), so
        // every action for the old runtime must be applied
        // first. Single take (the M66 shape, not the history
        // loop): each rewrite navigates, and a rewrite queued
        // by the NEW document's own scripts is drained by the
        // next JS entry point's `after_js` — a loop here would
        // let a page that writes on load recurse unboundedly.
        // `begin_navigation` mints the loader id (the M52
        // traverse shape): without it the actor's
        // `navigation_during_call` sees no navigation and
        // neither the commit nor the `LoadFired` burst is
        // broadcast — `page.setContent`'s `load` wait would
        // hang (the M161 audit finding).
        #[cfg(feature = "js")]
        {
            let rewrite = match self.js_runtimes.get_mut(&tab_id) {
                Some(tab) => Self::running_runtime(tab, sandbox)
                    .map(|runtime| runtime.borrow_mut().take_write_rewrite())
                    .unwrap_or_default(),
                None => None,
            };
            if let Some((url, html)) = rewrite {
                if self.browser.switch_to_tab(tab_id) {
                    self.begin_navigation(&url);
                    // M181: a write rewrite is not a navigation
                    // away — no park, no pagehide/pageshow.
                    self.next_load_kind = Some(bfcache::LoadKind::Rewrite);
                    self.load_html_no_push(&url, &html);
                }
            }
        }
        // M179: synchronize child frames with the documents
        // LAST — after every deferred action (a navigation or
        // rewrite above rebuilt the tab, so this syncs the NEW
        // document's iframes; initial frames load here, after
        // the parent's scripts and before its load dispatch).
        // M214: file-chooser requests queued by clicks in
        // any realm of this tab become automation events.
        #[cfg(feature = "js")]
        self.drain_file_chooser_requests(tab_id);
        #[cfg(feature = "js")]
        self.sync_frames(tab_id);
        // M219: a dynamically inserted/updated <style> with
        // @imports gets its imports fetched+expanded now, so
        // the next style pass (and layout_before_js) applies
        // them. Only when the import-bearing inline sheets
        // actually changed — no refetch on every mutation.
        #[cfg(feature = "resources")]
        if mutated && tab_id == self.browser.active_tab().id {
            self.refresh_dynamic_style_imports();
            // M239: a <link> sheet mutated via CSSOM
            // (insertRule/deleteRule/…) re-expands its
            // @imports into the cascade memo.
            self.refresh_mutated_external_sheets();
        }
        // M217: cross-tab window operations queued by this
        // entry point (close/focus/location) apply last.
        self.drain_window_requests();
    }

    /// M100/M104: apply a fragment-only navigation. Returns
    /// `true` when `href` resolves to the same document as the
    /// tab's current URL (display forms equal — fragments
    /// excluded): the tab URL and the live runtime's
    /// `document_url` are updated to the href form, WITHOUT
    /// refetching, and (M104) a new history entry is PUSHED —
    /// the pushState shape (same title/html, forward entries
    /// truncated), carrying the current entry's `history.state`
    /// into the new slot. A same-fragment click pushes nothing
    /// and fires nothing. Returns `false` for any other URL
    /// (the caller navigates instead).
    ///
    /// M174: `replace` is the `location.replace()` variant —
    /// the current entry's fragment is replaced IN PLACE: no
    /// push, length unchanged, the entry keeps its own
    /// `history.state` (its slot is untouched), forward
    /// entries intact. `hashchange` still fires when the
    /// fragment changed.
    fn apply_fragment_only(&mut self, tab_id: u64, href: &str, replace: bool) -> bool {
        let Ok(target) = veyra_core::parse_url(href) else {
            return false;
        };
        let (current_url, title, html) = {
            let Some(tab) = self.browser.tabs().iter().find(|t| t.id == tab_id) else {
                return false;
            };
            let (title, html) = match tab.history.current() {
                Some(entry) => (entry.title.clone(), entry.html.clone()),
                None => (String::new(), None),
            };
            (tab.url.clone(), title, html)
        };
        let Ok(current) = veyra_core::parse_url(&current_url) else {
            return false;
        };
        if target.to_display() != current.to_display() {
            return false;
        }
        // M104: same fragment → no push, no hashchange (the
        // M102 rule); the URL is already the href form.
        if target.fragment == current.fragment {
            return true;
        }
        // M104: capture the current entry's state BEFORE the
        // push — a fragment navigation carries it, like Chrome.
        let prev_state = self.history_state_for(tab_id);
        let tab = self.browser.active_tab_mut();
        tab.url = href.to_string();
        // M202: fragment entries carry the document policy.
        let policy = tab.history.current().and_then(|e| e.policy.clone());
        if replace {
            // M174: replace in place — no push, length and
            // index unchanged, the entry keeps its own state.
            tab.history.replace_current(HistoryEntry {
                url: href.to_string(),
                title,
                html,
                policy,
            });
        } else {
            tab.history.push(HistoryEntry {
                url: href.to_string(),
                title,
                html,
                policy,
            });
        }
        // The pushed entry carries the previous state (a `None`
        // slot would silently clear `history.state`); the
        // length the live runtime reports moves with the push.
        // A replace keeps the entry's own state slot, so the
        // carry below runs only for a push.
        if !replace {
            self.sync_history_states(tab_id);
            if let (Some(states), Some(index)) = (
                self.history_states.get_mut(&tab_id),
                self.browser.active_tab().history.current_index(),
            ) {
                if let Some(slot) = states.get_mut(index) {
                    *slot = prev_state.clone();
                }
            }
        }
        // M264: :target follows the fragment before hashchange
        // handlers can read style.
        if let Some(doc) = self.browser.active_tab().document.as_ref() {
            let root = doc.root.clone();
            if sync_document_fragment(&root, href) {
                self.mark_style_dirty();
            }
        }
        if let Some(tab_js) = self.js_runtimes.get_mut(&tab_id) {
            if let Some(mut runtime) = tab_js.runtime_mut() {
                runtime.set_document_url(href.to_string());
                runtime.set_history_length(self.browser.active_tab().history.len());
                // M160: keep the current history index in step
                // with the length (the binding's pushState fold
                // reads it).
                runtime.set_history_index(
                    self.browser.active_tab().history.current_index().unwrap_or(0),
                );
                // M268: a fragment navigation is a same-document
                // navigation — `popstate` fires BEFORE
                // `hashchange` (hash routers like React Router's
                // hash history listen to popstate only; plain
                // <a href="#/active"> filters never updated
                // without it — React TodoMVC bench finding).
                runtime.dispatch_popstate(prev_state.as_ref());
                // M102: `hashchange` fires only when the
                // fragment actually changed — guaranteed here
                // by the early return above. The old URL is the
                // pre-update `current_url`, the new URL is
                // `href`; both are full href forms.
                runtime.dispatch_hashchange(&current_url, href);
            }
        }
        true
    }

    /// M57: resize the tab's history-state vector to the tab's
    /// history length (new entries get `None` = no state;
    /// forward entries dropped by a push are dropped here too).
    fn sync_history_states(&mut self, tab_id: u64) {
        let (len, dropped_total) = self
            .browser
            .tabs()
            .iter()
            .find(|t| t.id == tab_id)
            .map(|t| (t.history.len(), t.history.dropped_total()))
            .unwrap_or((0, 0));
        // M203 A200-H8: reconcile cap-dropped entries first
        // (front-drain the same count), then resize.
        let seen = self
            .history_states_dropped
            .entry(tab_id)
            .or_insert(dropped_total);
        let newly_dropped = dropped_total.saturating_sub(*seen);
        *seen = dropped_total;
        let states = self.history_states.entry(tab_id).or_default();
        if newly_dropped > 0 {
            let n = newly_dropped.min(states.len());
            states.drain(..n);
        }
        states.resize(len, None);
    }

    /// M57: the current entry's history state (`None` = no state),
    /// syncing the vector first so a just-pushed entry is visible.
    fn history_state_for(&mut self, tab_id: u64) -> Option<IdbValue> {
        self.sync_history_states(tab_id);
        let index = self
            .browser
            .tabs()
            .iter()
            .find(|t| t.id == tab_id)
            .and_then(|t| t.history.current_index())?;
        self.history_states
            .get(&tab_id)
            .and_then(|v| v.get(index))
            .cloned()
            .flatten()
    }

    /// M57: apply one deferred history action (see
    /// `after_js_for`). `popstate` fires only for traversals,
    /// on the NEW runtime, after the traversal load's scripts
    /// ran — and only when the traversal actually landed where
    /// it aimed: if the new document's own scripts traversed
    /// again, that inner drain already dispatched the correct
    /// `popstate` for the final document, so this one skips.
    fn apply_history_action(&mut self, tab_id: u64, action: HistoryAction) {
        match action {
            HistoryAction::Traverse { delta } => {
                if delta == 0 {
                    // `go(0)` = reload, with a fresh loader id so
                    // the drivers see a navigation lifecycle (the
                    // CDP `Page.reload` shape).
                    if self.browser.switch_to_tab(tab_id) {
                        let _ = self.reload_with_loader(mint_loader_id());
                    }
                    return;
                }
                let (index, len) =
                    match self.browser.tabs().iter().find(|t| t.id == tab_id) {
                        Some(tab) => (
                            tab.history.current_index().unwrap_or(0),
                            tab.history.len(),
                        ),
                        None => return,
                    };
                let target = index as i64 + delta as i64;
                if target < 0 || target as usize >= len {
                    // At an end / out of range: no-op, no popstate.
                    return;
                }
                // popstate is dispatched by
                // `navigate_to_history_entry_with_loader` itself
                // (M57: every traversal path fires it, not just
                // the JS drain — a CDP/BiDi traversal used to
                // skip it).
                if self
                    .navigate_to_history_entry_with_loader(tab_id, target as u64, None)
                    .is_ok()
                {
                    // M160: the traversal landed — keep the
                    // index cell in step on the live runtime
                    // (the traversal rebuilds the runtime, so
                    // setup already set it; this is the same
                    // value, written explicitly).
                    if let Some(tab) = self.js_runtimes.get_mut(&tab_id) {
                        if let Some(mut runtime) = tab.runtime_mut() {
                            runtime.set_history_index(
                                self.browser.active_tab().history.current_index().unwrap_or(0),
                            );
                        }
                    }
                }
            }
            HistoryAction::PushState { state, url } => {
                if !self.browser.switch_to_tab(tab_id) {
                    return;
                }
                let (new_url, title, html, policy) = {
                    let tab = self.browser.active_tab();
                    let current = tab.history.current();
                    (
                        url.clone().unwrap_or_else(|| tab.url.clone()),
                        current.map(|e| e.title.clone()).unwrap_or_default(),
                        current.and_then(|e| e.html.clone()),
                        current.and_then(|e| e.policy.clone()),
                    )
                };
                // The pushed entry carries the CURRENT document
                // (same html/title, new URL): traversing back to
                // it re-loads the same document. `History::push`
                // truncates the forward entries, like Chrome.
                self.browser.active_tab_mut().history.push(HistoryEntry {
                    url: new_url.clone(),
                    title,
                    html,
                    policy,
                });
                // The tab's URL IS the current entry's URL — a
                // pushState moves it, so the actor's URL snapshot
                // (and `target_info_for`) sees the new URL too.
                // Without this, the CDP `navigatedWithinDocument`
                // detection never fires and `page.url()` goes
                // stale.
                self.browser.active_tab_mut().url = new_url.clone();
                self.sync_history_states(tab_id);
                if let (Some(states), Some(index)) = (
                    self.history_states.get_mut(&tab_id),
                    self.browser.active_tab().history.current_index(),
                ) {
                    if let Some(slot) = states.get_mut(index) {
                        *slot = Some(state.clone());
                    }
                }
                // The live runtime (same document) keeps working:
                // update the values the JS accessors read —
                // `length`, `state`, and `location.href` (a
                // pushState changes the document URL).
                if let Some(tab) = self.js_runtimes.get_mut(&tab_id) {
                    if let Some(mut runtime) = tab.runtime_mut() {
                        runtime.set_history_length(
                            self.browser.active_tab().history.len(),
                        );
                        // M160: the pushed entry is the current
                        // one — keep the index cell in step.
                        runtime.set_history_index(
                            self.browser.active_tab().history.current_index().unwrap_or(0),
                        );
                        runtime.set_history_state(Some(state));
                        if url.is_some() {
                            runtime.set_document_url(new_url);
                        }
                    }
                }
            }
            HistoryAction::ReplaceState { state, url } => {
                if !self.browser.switch_to_tab(tab_id) {
                    return;
                }
                let (new_url, title, html, policy) = {
                    let tab = self.browser.active_tab();
                    let current = tab.history.current();
                    (
                        url.clone().unwrap_or_else(|| tab.url.clone()),
                        current.map(|e| e.title.clone()).unwrap_or_default(),
                        current.and_then(|e| e.html.clone()),
                        current.and_then(|e| e.policy.clone()),
                    )
                };
                self.browser
                    .active_tab_mut()
                    .history
                    .replace_current(HistoryEntry {
                        url: new_url.clone(),
                        title,
                        html,
                        policy,
                    });
                // Same as pushState above: the tab's URL IS the
                // current entry's URL.
                self.browser.active_tab_mut().url = new_url.clone();
                self.sync_history_states(tab_id);
                if let (Some(states), Some(index)) = (
                    self.history_states.get_mut(&tab_id),
                    self.browser.active_tab().history.current_index(),
                ) {
                    if let Some(slot) = states.get_mut(index) {
                        *slot = Some(state.clone());
                    }
                }
                if let Some(tab) = self.js_runtimes.get_mut(&tab_id) {
                    if let Some(mut runtime) = tab.runtime_mut() {
                        // M160: a replace keeps length AND index
                        // — write the index explicitly so the
                        // cell can never go stale.
                        runtime.set_history_index(
                            self.browser.active_tab().history.current_index().unwrap_or(0),
                        );
                        runtime.set_history_state(Some(state));
                        if url.is_some() {
                            runtime.set_document_url(new_url);
                        }
                    }
                }
            }
        }
    }

    /// Whether scripts execute on load. Default `true`; `false` =
    /// scripts are parsed but never executed.
    pub fn scripts_enabled(&self) -> bool {
        self.scripts_enabled
    }

    /// Enable or disable script execution. Takes effect for the
    /// next `run_scripts` call (the run-once guard still applies
    /// per document load).
    pub fn set_scripts_enabled(&mut self, enabled: bool) {
        self.scripts_enabled = enabled;
    }

    /// Per-script size cap in bytes (default 1 MiB). A larger
    /// script is skipped and recorded as an error, never truncated.
    pub fn max_script_bytes(&self) -> usize {
        self.max_script_bytes
    }

    /// Set the per-script size cap; forwarded to every live
    /// runtime (M41 — the cap is a global setting, so a new
    /// tab's runtime gets it from `setup_js_for` too).
    pub fn set_max_script_bytes(&mut self, bytes: usize) {
        self.max_script_bytes = bytes;
        for tab in self.js_runtimes.values_mut() {
            if let Some(mut runtime) = tab.runtime_mut() {
                runtime.set_max_script_bytes(bytes);
            }
        }
    }

    /// Run the current document's scripts. Idempotent:
    /// each script runs once per document load, so a second call
    /// is a no-op. Scripts also run automatically from
    /// `load_html`/`navigate` (when enabled and the `js` feature
    /// is on); without the feature, or when disabled, this returns
    /// an empty outcome and the DOM stays exactly as parsed.
    /// External `<script src>` runs from the sources fetched by
    /// the resource loader (M8); module scripts execute too (M10:
    /// inline and external, in the deferred queue position), and
    /// other non-classic types are counted in the outcome. Failed
    /// external scripts are counted as `skipped_external` (their
    /// fetch error is in `resource_errors()`). Module sources
    /// fetched during the run join `loaded_resources()`; module
    /// fetch failures join `resource_errors()` (both synced here,
    /// after the run).
    pub fn run_scripts(&mut self) -> ScriptRunOutcome {
        // The run-once guard is per tab (M41): a script set
        // runs once per document load of ITS tab.
        let tab = self.tab_js();
        if tab.scripts_run {
            return ScriptRunOutcome::default();
        }
        tab.scripts_run = true;
        // M250: BiDi scripting override disables this tab's
        // page scripts (automation evaluate still works —
        // it does not route through here).
        if !self.scripting_enabled_for_tab(self.browser.active_tab().id) {
            return ScriptRunOutcome::default();
        }
        let policy = self.tab_js().policy.clone();
        let Some(doc) = self.browser.active_tab().document.as_ref() else {
            return ScriptRunOutcome::default();
        };
        // Collect into owned values first: `doc` borrows the
        // browser, and the runtime borrow below is disjoint, but
        // the entries must outlive the browser borrow anyway.
        let skipped = count_skipped_scripts(doc);
        #[cfg(feature = "resources")]
        let (entries, failed_external) = {
            // M42: only this context's sources — a script fetched
            // under another context's cookies must not run here.
            let ctx = self.active_context_id();
            let sources: HashMap<String, String> = self
                .script_sources
                .get(&ctx)
                .map(|m| m.iter().map(|(url, src)| (url.clone(), src.clone())).collect())
                .unwrap_or_default();
            collect_scripts_with_sources(doc, &sources)
        };
        #[cfg(not(feature = "resources"))]
        let (entries, failed_external) = (collect_scripts(doc), skipped.external);
        // M201 H3: CSP script-src — inline needs
        // 'unsafe-inline'/nonce, external must match sources.
        let mut csp_reports: Vec<(String, String)> = Vec::new();
        let csp_doc_url = doc.url.clone().unwrap_or_default();
        let entries: Vec<ScriptEntry> = {
            let doc_url = csp_doc_url.clone();
            let reports = &mut csp_reports;
            let kept: Vec<ScriptEntry> = entries
                .into_iter()
                .filter(|entry| {
                    let allowed = if entry.inline {
                        policy.allows_inline_script(entry.nonce.as_deref())
                    } else {
                        entry.url.as_deref().is_none_or(|u| {
                            policy.allows_url("script-src", &doc_url, u)
                        })
                    };
                    if !allowed {
                        reports.push((
                            "script-src".to_string(),
                            entry
                                .url
                                .clone()
                                .unwrap_or_else(|| "inline".to_string()),
                        ));
                    }
                    allowed
                })
                .collect();
            kept
        };
        // M136: register the document's import map (first valid
        // `<script type="importmap">` before any module element)
        // on the main runtime BEFORE any script runs — module
        // entries and dynamic imports resolve bare specifiers
        // through it. Collection returns owned data, so the `doc`
        // borrow ends here and the runtime borrow below is fine.
        // Ignored maps (invalid JSON, second map, map after a
        // module element, external map) join the outcome errors
        // below; they are never thrown into the page.
        let import_map = veyra_js::collect_import_map(doc);
        // M202: CSP violation reports for blocked scripts
        // (sent after the document borrow ends).
        if !csp_reports.is_empty() {
            self.send_csp_reports(&policy, &csp_doc_url, &csp_reports);
        }
        // Init scripts (CDP `Page.addScriptToEvaluateOnNewDocument`)
        // run FIRST, before the document's own scripts. Their error
        // filename is `init-script:<identifier>`, so a throw is
        // attributable. Empty by default — `run_scripts`
        // behaviour (and the M7/M10 hashes) is unchanged when
        // none are registered.
        //
        // M115 (WD §7.6.2 "run WebDriver BiDi preload scripts"):
        // init scripts run in REGISTRATION order across realms.
        // The WD iterates the session's preload script map in
        // order and runs each script in its own realm (sandbox
        // or document), so the last-registered script wins any
        // shared-DOM write. M111's partition-then-groups shape
        // (sandboxed groups first, then the main run) is retired:
        // each init script now runs in its own realm at its
        // position in registration order, main-realm scripts
        // included — each as its own executor call, which is
        // identical to one slice for init entries (all
        // classic-plain, group 0: same order, same per-script
        // microtask drain). Sandboxed runtimes are still created
        // EAGERLY here at navigation (a lazy runtime would miss
        // the navigation-time execution). The page's own scripts
        // run after ALL init scripts, in the main run below.
        // Init errors merge in run (registration) order, then
        // the page run's errors. Deviation (named): the WD
        // iterates sessions first, then each session's map
        // (session-major order); Veyra stores scripts in one
        // engine-global Vec with no session owner (see M117),
        // so cross-session order is global registration order
        // — identical to the WD for the single-session case
        // (Puppeteer: one session per browser).
        let mut init_ran = 0usize;
        let mut init_errors: Vec<JsError> = Vec::new();
        let mut init_modules_loaded = 0usize;
        let mut init_modules_failed = 0usize;
        if !self.init_scripts.is_empty() {
            // M108: filter by the loaded tab's id (the active
            // tab IS the tab being loaded at this run site) and
            // keep registration order — globals and scoped
            // scripts interleave exactly as registered.
            let active_id = self.browser.active_tab().id;
            let to_entry = |script: &InitScript| ScriptEntry {
                source: script.source.clone(),
                kind: ScriptKind::Classic,
                defer: false,
                async_: false,
                order: 0,
                invoke_if_callable: script.from_bidi,
                url: Some(format!("init-script:{}", script.id)),
                // M142: an init script is CLASSIC — it never
                // carries a module credentials mode.
                credentials_mode: None,
                inline: false,
                nonce: None,
                element: None,
            };
            // Collect into owned values first: the runs below
            // borrow `self` mutably, so they must not overlap
            // the `self.init_scripts` borrow.
            let matching: Vec<InitScript> = self
                .init_scripts
                .iter()
                .filter(|script| self.init_script_applies(script, active_id))
                .cloned()
                .collect();
            for script in &matching {
                let entry = to_entry(script);
                // M245: install the channel send function for
                // this preload run (the wrapped source captures
                // + deletes the global).
                if let Some(channel) = &script.channel {
                    let broker = self.automation_broker.clone();
                    let ctx_id = self.active_context_id();
                    let callback: Rc<dyn Fn(String, serde_json::Value)> =
                        Rc::new(move |channel, data| {
                            broker.script_message(active_id, &ctx_id, channel, data);
                        });
                    match &script.sandbox {
                        Some(name) => {
                            let _ = self.ensure_sandbox_runtime(active_id, name);
                            if let Some(mut rt) = self.tab_js().sandbox_mut(name) {
                                rt.install_bidi_channel(channel.clone(), callback);
                            }
                        }
                        None => {
                            if let Some(mut rt) = self.tab_js().runtime_mut() {
                                rt.install_bidi_channel(channel.clone(), callback);
                            }
                        }
                    }
                }
                match &script.sandbox {
                    Some(name) => {
                        match self.ensure_sandbox_runtime(active_id, name) {
                            Ok(()) => {
                                let sb_outcome = match self.tab_js().sandbox_mut(name) {
                                    Some(mut rt) => veyra_js::run_scripts(&mut *rt, &[entry], false),
                                    None => ScriptRunOutcome::default(),
                                };
                                init_ran += sb_outcome.ran;
                                init_errors.extend(sb_outcome.errors);
                                init_modules_loaded += sb_outcome.modules_loaded;
                                init_modules_failed += sb_outcome.modules_failed;
                            }
                            Err(err) => init_errors.push(err),
                        }
                    }
                    None => {
                        let main_outcome = match self.tab_js().runtime_mut() {
                            Some(mut runtime) => {
                                veyra_js::run_scripts(&mut *runtime, &[entry], false)
                            }
                            None => ScriptRunOutcome::default(),
                        };
                        init_ran += main_outcome.ran;
                        init_errors.extend(main_outcome.errors);
                        init_modules_loaded += main_outcome.modules_loaded;
                        init_modules_failed += main_outcome.modules_failed;
                    }
                }
            }
        }
        let mut outcome = match self.tab_js().runtime_mut() {
            // M128: page scripts report uncaught throws as
            // window `error` events; init scripts above do not.
            Some(mut runtime) => {
                // M136: install the import map collected above
                // (or clear a stale one with `None` — a fresh
                // runtime starts with no map, but run_scripts
                // must never inherit one from a previous load).
                runtime.set_import_map(import_map.map);
                veyra_js::run_scripts(&mut *runtime, &entries, true)
            }
            None => ScriptRunOutcome::default(),
        };
        // M136: ignored-map errors join the outcome errors
        // (before the init/page merge below, so they survive it).
        outcome.errors.extend(import_map.errors);
        outcome.ran += init_ran;
        {
            let mut page_errors = std::mem::take(&mut outcome.errors);
            init_errors.append(&mut page_errors);
            outcome.errors = init_errors;
        }
        outcome.modules_loaded += init_modules_loaded;
        outcome.modules_failed += init_modules_failed;
        outcome.skipped_types = skipped.types;
        outcome.skipped_external = failed_external;
        // M10: module sources fetched during the run (via the
        // hook's sink) join the M8 accounting, and any loader
        // errors the module imports added join resource_errors.
        #[cfg(feature = "resources")]
        {
            self.loaded_resources
                .extend(self.module_resources.borrow_mut().drain(..));
            let synced = self.active_loader().borrow().errors().len();
            if synced > self.resource_errors_synced {
                let fresh: Vec<ResourceError> = self.active_loader().borrow().errors()
                    [self.resource_errors_synced..]
                    .to_vec();
                self.resource_errors.extend(fresh);
                self.resource_errors_synced = synced;
            }
        }
        self.after_js();
        outcome
    }

    /// Script errors so far: runtime errors first, or
    /// setup-construction errors when no runtime exists.
    /// Reads the ACTIVE tab's runtime (M41). Main-realm
    /// shorthand for `script_errors_in_realm` (M111).
    pub fn script_errors(&self) -> Vec<JsError> {
        let tab_id = self.browser.active_tab().id;
        self.script_errors_in_realm(tab_id, None)
    }

    /// Realm-aware script errors (M111): `Some(name)` reads
    /// that sandbox realm's error list, `None` the main
    /// realm's (falling back to setup-construction errors when
    /// the main runtime does not exist). A sandbox that was
    /// never created has no errors.
    // M121: returns an owned snapshot — the runtimes are
    // `Rc<RefCell<...>>` now, so a borrowed slice cannot
    // outlive the temporary `Ref` that produced it.
    pub fn script_errors_in_realm(&self, tab_id: u64, sandbox: Option<&str>) -> Vec<JsError> {
        match self.tab_js_ref(tab_id) {
            Some(tab) => match sandbox {
                Some(name) => match tab.sandbox_ref(name) {
                    Some(runtime) => runtime.script_errors().to_vec(),
                    None => Vec::new(),
                },
                None => match tab.runtime_ref() {
                    Some(runtime) => runtime.script_errors().to_vec(),
                    None => tab.js_setup_errors.clone(),
                },
            },
            None => Vec::new(),
        }
    }

    /// `console.*` output collected by the runtime, in order.
    /// Empty when no runtime exists (no document loaded yet).
    /// Reads the ACTIVE tab's runtime (M41). Main-realm
    /// shorthand for `console_logs_in_realm` (M111).
    pub fn console_logs(&self) -> Vec<ConsoleEntry> {
        let tab_id = self.browser.active_tab().id;
        self.console_logs_in_realm(tab_id, None)
    }

    /// Realm-aware console log (M111): `Some(name)` reads that
    /// sandbox realm's log, `None` the main realm's. A sandbox
    /// that was never created has no log.
    // M121: owned snapshot, same reason as
    // `script_errors_in_realm` — a borrowed slice cannot
    // outlive the temporary `Ref`.
    pub fn console_logs_in_realm(
        &self,
        tab_id: u64,
        sandbox: Option<&str>,
    ) -> Vec<ConsoleEntry> {
        match self.tab_js_ref(tab_id) {
            Some(tab) => match sandbox {
                Some(name) => match tab.sandbox_ref(name) {
                    Some(runtime) => runtime.console_logs().to_vec(),
                    None => Vec::new(),
                },
                None => match tab.runtime_ref() {
                    Some(runtime) => runtime.console_logs().to_vec(),
                    None => Vec::new(),
                },
            },
            None => Vec::new(),
        }
    }

    /// M204 M13: the real subset of CDP `Performance` metrics
    /// for one tab — `Documents` (top + child frame
    /// documents), `Frames`, `Nodes` (live DOM nodes across
    /// those documents). Heap/layout counters are NOT
    /// fabricated: Boa exposes no heap size and the engine
    /// tracks no layout count, so those metrics are absent
    /// rather than invented.
    pub fn performance_metrics(&self, tab_id: u64) -> Vec<(String, f64)> {
        let Some(tab) = self.js_runtimes.get(&tab_id) else {
            return vec![
                ("Documents".to_string(), 0.0),
                ("Frames".to_string(), 0.0),
                ("Nodes".to_string(), 0.0),
            ];
        };
        let registry = tab.frames.registry.borrow();
        let frames = registry.frames.len();
        let mut nodes = 0usize;
        if let Some(root) = &registry.top_doc_root {
            nodes += veyra_dom::descendants_inclusive(root).len();
        }
        for entry in registry.frames.values() {
            nodes += veyra_dom::descendants_inclusive(&entry.doc_root).len();
        }
        // M272: paint-damage raster accounting (real counts
        // from the compositor; zero before the first frame).
        let (last_raster, total_raster) = self
            .compositor
            .as_ref()
            .map(|c| (c.last_raster_pixels, c.total_raster_pixels))
            .unwrap_or((0, 0));
        let shared = self.rendering_shared.get(&self.active_context_id());
        let g = |f: fn(&rendering::RenderingShared) -> u64| shared.map(|r| f(r)).unwrap_or(0) as f64;
        // Process RSS (honest process-level, NOT per-context).
        let rss_mb = std::fs::read_to_string("/proc/self/status").ok()
            .and_then(|t| t.lines().find(|l| l.starts_with("VmRSS:"))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|v| v.parse::<f64>().ok()))
            .map(|kb| kb / 1024.0).unwrap_or(0.0);
        vec![
            ("Documents".to_string(), (frames + 1) as f64),
            ("Frames".to_string(), (frames + 1) as f64),
            ("Nodes".to_string(), nodes as f64),
            ("LayoutDeferred".to_string(), g(|s| s.deferred.get())),
            ("LayoutForced".to_string(), g(|s| s.forced.get())),
            ("LayoutForcedOutput".to_string(), g(|s| s.forced_output.get())),
            ("LayoutExecution".to_string(), self.layout_engine.layout_count as f64),
            // M275: incremental-layout reuse accounting of the
            // most recent rebuild (real counts from the reuse
            // cache; zero before the first rebuild).
            ("LayoutReusedNodes".to_string(), self.layout_engine.reuse_stats().reused_nodes as f64),
            ("LayoutReusedSubtrees".to_string(), self.layout_engine.reuse_stats().reused_subtrees as f64),
            ("LayoutReuseHits".to_string(), self.layout_engine.reuse_stats().hits as f64),
            ("LayoutReuseMisses".to_string(), self.layout_engine.reuse_stats().misses as f64),
            ("LayoutTotalNodes".to_string(), self.layout_engine.tree().map(|t| t.element_count()).unwrap_or(0) as f64),
            ("PaintExecution".to_string(), g(|s| s.paint_exec.get())),
            ("PaintSkipped".to_string(), g(|s| s.paint_skipped.get())),
            ("CompositingExecution".to_string(), g(|s| s.composite_exec.get())),
            ("CompositingSkipped".to_string(), g(|s| s.composite_skipped.get())),
            ("RenderingCpuMs".to_string(), g(|s| s.cpu_ns.get()) / 1e6),
            ("CompositorAllocated".to_string(), if self.compositor.is_some() { 1.0 } else { 0.0 }),
            ("DisplayListRetained".to_string(), if self.paint_engine.display_list().is_some() { 1.0 } else { 0.0 }),
            ("ProcessRssMb".to_string(), rss_mb),
            ("LastRasterPixels".to_string(), last_raster as f64),
            ("TotalRasterPixels".to_string(), total_raster as f64),
        ]
    }

    /// M275: `performance_metrics` for the active tab (BiDi
    /// extension surface; CDP passes its target id).
    pub fn performance_metrics_active(&self) -> Vec<(String, f64)> {
        let tab_id = self.browser.active_tab().id;
        self.performance_metrics(tab_id)
    }

    /// Fire due timers and drain microtask jobs. The caller drives
    /// time (`now`). Under the automation servers (M32) the engine
    /// thread drives time itself — its command loop calls this on
    /// every `recv_timeout` — so timers fire while a client waits;
    /// the CLI and tests still drive time manually (no background
    /// thread there, and no sleeping). Returns the number of timer
    /// callbacks fired.
    ///
    /// M41: EVERY live runtime is ticked, in ascending tab-id
    /// order — a background tab's `setTimeout` keeps firing
    /// while another tab is active, exactly like a real
    /// browser's per-tab event loop. The active tab is NOT
    /// switched: only the runtimes advance. Tabs with no entry
    /// have no timers, so they are not created here.
    pub fn tick_js(&mut self, now: Instant) -> usize {
        // M198: layout before the tick so `ResizeObserver`
        // delivery (and rAF geometry reads) see post-mutation
        // boxes — a style change in an evaluate dirties layout
        // via `after_js`, and without this the tick read the
        // stale geometry map. A mutation made inside a still-
        // pending awaited evaluate has not reached `after_js`
        // yet, so take the flag and invalidate here (consuming
        // it is safe: this IS the invalidation `after_js`
        // would have done; its other drains are unaffected).
        // No-op when the tree is clean.
        let active = self.browser.active_tab().id;
        let mutated = self
            .js_runtimes
            .get_mut(&active)
            .and_then(|tab| tab.runtime_mut())
            .map(|mut runtime| runtime.take_mutated())
            .unwrap_or(false);
        if mutated {
            self.note_dom_mutation();
        }
        self.layout_before_js();
        let mut ids: Vec<u64> = self.js_runtimes.keys().copied().collect();
        ids.sort_unstable();
        let mut fired = 0;
        for id in &ids {
            if let Some(tab) = self.js_runtimes.get_mut(id) {
                if let Some(mut runtime) = tab.runtime_mut() {
                    fired += runtime.tick(now);
                }
                // M111: sandbox realms have their own timers /
                // jobs — a `setTimeout` in a sandbox fires in
                // the sandbox (observable via `awaitPromise` in
                // that realm).
                for mut runtime in tab.sandbox_runtimes.values().map(|rc| rc.borrow_mut()) {
                    fired += runtime.tick(now);
                }
                // M120: worker realms have their own timers /
                // jobs too — a `setTimeout` in a worker fires
                // in the worker, and its inbound `postMessage`s
                // are delivered by the worker tick.
                for runtime in tab.worker_runtimes.values_mut() {
                    fired += runtime.runtime.borrow_mut().tick(now);
                }
                // M179: frame realms have their own timers too.
                let frame_runtimes: Vec<SharedRuntime> = tab
                    .frames
                    .registry
                    .borrow()
                    .frames
                    .values()
                    .map(|entry| entry.runtime.clone())
                    .collect();
                for runtime in frame_runtimes {
                    fired += runtime.borrow_mut().tick(now);
                }
            }
        }
        for id in &ids {
            // M120: a worker script that threw at LOAD (or a
            // worker timer callback that threw) records the
            // error in the worker runtime's `script_errors` —
            // no evaluate ever diffs it, so the tick diffs it
            // here and hands it to the worker's `onerror`.
            #[cfg(feature = "js")]
            {
                let worker_ids: Vec<u64> = match self.js_runtimes.get(id) {
                    Some(tab) => tab.worker_runtimes.keys().copied().collect(),
                    None => Vec::new(),
                };
                for worker_id in worker_ids {
                    self.report_worker_errors(*id, worker_id);
                }
            }
            self.after_js_for(*id);
        }
        // M270: SW realms tick + page event delivery.
        #[cfg(feature = "js")]
        {
            veyra_js::tick_service_workers(&self.sw_store);
            for id in &ids {
                if let Some(tab) = self.js_runtimes.get_mut(id) {
                    if let Some(mut runtime) = tab.runtime_mut() {
                        runtime.dispatch_sw_page_events();
                    }
                }
            }
        }
        // M217: window operations queued during tick
        // message/timer dispatch.
        self.drain_window_requests();
        // M211: dynamic img/script/link loads queued by JS
        // (scan + FIFO process; load events dispatch here).
        #[cfg(feature = "resources")]
        self.process_dynamic_loads();
        fired
    }

    /// M114: refresh the timer clock of EVERY live JS runtime
    /// (main + all sandbox realms, every tab) to wall-clock
    /// time, WITHOUT firing timers or draining jobs — one
    /// `BoaRuntime::refresh_now()` per runtime, the same set
    /// `tick_js` covers. Called by the engine actor at command
    /// start (the shared BiDi + CDP choke point), so a timer
    /// created by the command gets `due = fresh_now + delay`
    /// even when the previous command blocked the idle tick for
    /// longer than the delay (M111 §2.7). The driven-clock
    /// contract is untouched: direct `Engine` / runtime callers
    /// (unit tests) never see the refresh.
    pub fn refresh_js_clocks(&mut self) {
        let mut ids: Vec<u64> = self.js_runtimes.keys().copied().collect();
        ids.sort_unstable();
        for id in &ids {
            if let Some(tab) = self.js_runtimes.get_mut(id) {
                if let Some(mut runtime) = tab.runtime_mut() {
                    runtime.refresh_now();
                }
                for mut runtime in tab.sandbox_runtimes.values().map(|rc| rc.borrow_mut()) {
                    runtime.refresh_now();
                }
                // M120: worker realms share the tab's clock —
                // a worker timer created by a command gets
                // `due = fresh_now + delay` too.
                for runtime in tab.worker_runtimes.values_mut() {
                    runtime.runtime.borrow_mut().refresh_now();
                }
                // M179: frame realms share the tab's clock.
                let frame_runtimes: Vec<SharedRuntime> = tab
                    .frames
                    .registry
                    .borrow()
                    .frames
                    .values()
                    .map(|entry| entry.runtime.clone())
                    .collect();
                for runtime in frame_runtimes {
                    runtime.borrow_mut().refresh_now();
                }
            }
        }
    }

    /// Lay out before a JS entry point (M35):
    /// `getBoundingClientRect()` reads the geometry map, which
    /// is refreshed only on a layout rebuild — so an evaluate
    /// that follows a DOM mutation must see the post-mutation
    /// box. `layout()` is a no-op when the tree is clean (the
    /// cached tree is returned, `layout_count` unchanged —
    /// verified by the M35 regression test in `tests/js.rs`), so
    /// this costs nothing on the common path.
    fn layout_before_js(&mut self) {
        // M273 Fase 2: headless-lite defers layout before JS;
        // geometry APIs force it synchronously via the layout
        // hook (M232 flush). Normal/headless unchanged.
        if self.active_rendering_mode().is_lite() {
            if self.layout_engine.dirty {
                let ctx = self.active_context_id();
                let shared = self.rendering_shared_for(&ctx);
                shared.deferred.set(shared.deferred.get() + 1);
            }
            return;
        }
        self.force_layout();
    }

    /// Unconditional layout flush for non-JS boundaries
    /// (hit-test, mouse dispatch, output) — never deferred.
    fn force_layout(&mut self) {
        let (w, h) = (
            self.layout_engine.viewport.width,
            self.layout_engine.viewport.height,
        );
        let _ = self.layout(w, h);
    }

    /// Evaluate `source` as a script in the active document's JS
    /// context and return the completion value (M21 enabling work
    /// for the DevTools `Runtime.evaluate` domain). A throwing
    /// expression returns the `JsError`; with no loaded document
    /// (no runtime) it errors honestly instead of evaluating
    /// nowhere. Runs the same `after_js()` invalidation as every
    /// other JS entry point. This does NOT change `run_scripts`
    /// behaviour — scripts on load still go through `run_scripts`.
    /// Main-realm shorthand for `evaluate_js_in_realm` (M111).
    pub fn evaluate_js(&mut self, source: &str) -> Result<JsValue, JsError> {
        self.evaluate_js_in_realm(source, None)
    }

    /// Realm-aware evaluate (M111): `sandbox: Some(name)` runs
    /// the script in that sandbox realm (created lazily on first
    /// use), `None` in the main realm. The console / error diffs
    /// the actor takes afterwards must come from the same realm
    /// (`console_logs_in_realm` / `script_errors_in_realm`).
    pub fn evaluate_js_in_realm(
        &mut self,
        source: &str,
        sandbox: Option<&str>,
    ) -> Result<JsValue, JsError> {
        // M35: layout first, so `getBoundingClientRect()` sees
        // the current box (a no-op when the tree is clean).
        self.layout_before_js();
        // M121: no dispatch drain anymore — a dispatch queued
        // outside an eval (sandboxed preload script, sandbox
        // timer) already ran its main listeners synchronously
        // inside its own merged walk, so a read here sees the
        // handler's effects with nothing to replay first.
        if let Some(name) = sandbox {
            let tab_id = self.browser.active_tab().id;
            self.ensure_sandbox_runtime(tab_id, name)?;
        }
        let out = match Self::running_runtime(&mut *self.tab_js(), sandbox) {
            Some(runtime) => runtime.borrow_mut().eval(source, "<devtools>"),
            None => Err(JsError::new("no JavaScript runtime: no document loaded")),
        };
        self.after_js_in_realm(sandbox);
        out
    }

    /// Like `evaluate_js`, but when the completion value is a
    /// Promise it drains microtask jobs until the promise settles
    /// and returns the settled value (CDP `awaitPromise: true`).
    /// A promise that waits on a FUTURE timer or a fetch never
    /// settles here and errors instead of hanging — the engine is
    /// synchronous and Boa has no interrupt (see
    /// `BoaRuntime::eval_awaited`). (M35: while awaiting, the
    /// runtime also pumps `tick`, so a promise waiting on a
    /// tick-driven callback with no delay —
    /// `requestAnimationFrame`, an already-due timer — DOES
    /// settle; that is what Playwright's stability await needs.)
    /// M105: `wait: Some(bound)` lets the runtime sleep-slice
    /// until the promise settles or the bound elapses (BiDi
    /// only — the BiDi actor passes 30 s when `awaitPromise`
    /// is set); `None` is today's fast-error behavior, which
    /// every CDP call site keeps.
    /// Main-realm shorthand for `evaluate_js_awaited_in_realm`
    /// (M111).
    pub fn evaluate_js_awaited(
        &mut self,
        source: &str,
        wait: Option<Duration>,
    ) -> Result<JsValue, JsError> {
        self.evaluate_js_awaited_in_realm(source, wait, None)
    }

    /// Drive a pending awaited promise to settlement (M111 §2.9):
    /// the engine ticks ALL runtimes each round (main + sandboxes),
    /// then polls the awaiting runtime. A promise awaited in one
    /// realm that resolves on ANOTHER realm's timer (the WaitTask
    /// shape: isolated await, main `setTimeout`) can only settle
    /// this way — the old blocking await pumped the awaiting
    /// runtime's tick alone and starved the other realm, so
    /// `waitForSelector` (mutation AND interval polling) failed
    /// even though the node appeared. `wait: None` is the
    /// fast-error contract (no real-time waiting — the fast rounds
    /// already ran in the start call); `Some(bound)` sleep-slices
    /// until settlement or the bound. The stored promise is
    /// cancelled on the timeout path. The caller runs
    /// `after_js_in_realm` afterwards.
    fn drive_await(
        &mut self,
        id: u64,
        sandbox: Option<&str>,
        wait: Option<Duration>,
    ) -> Result<JsValue, JsError> {
        let Some(bound) = wait else {
            if let Some(runtime) = Self::running_runtime(&mut *self.tab_js(), sandbox) {
                runtime.borrow_mut().cancel_awaited(id);
            }
            return Err(JsError::new(
                "promise did not settle after draining jobs",
            )
            .with_filename("<devtools>"));
        };
        let deadline = Instant::now() + bound;
        loop {
            self.tick_js(Instant::now());
            let polled = match Self::running_runtime(&mut *self.tab_js(), sandbox) {
                Some(runtime) => runtime.borrow_mut().poll_awaited(id, "<devtools>"),
                None => None,
            };
            if let Some(result) = polled {
                return result;
            }
            if Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        if let Some(runtime) = Self::running_runtime(&mut *self.tab_js(), sandbox) {
            runtime.borrow_mut().cancel_awaited(id);
        }
        Err(JsError::new(
            "promise did not settle after draining jobs",
        )
        .with_filename("<devtools>"))
    }

    /// Realm-aware awaited evaluate (M111) — same contract as
    /// `evaluate_js_awaited`, in the sandbox realm for
    /// `Some(name)`.
    pub fn evaluate_js_awaited_in_realm(
        &mut self,
        source: &str,
        wait: Option<Duration>,
        sandbox: Option<&str>,
    ) -> Result<JsValue, JsError> {
        // M35: layout first (see `evaluate_js`).
        self.layout_before_js();
        // M121: no dispatch drain anymore (see
        // `evaluate_js_in_realm`).
        if let Some(name) = sandbox {
            let tab_id = self.browser.active_tab().id;
            self.ensure_sandbox_runtime(tab_id, name)?;
        }
        // M111 §2.9: start the await, then drive it engine-side
        // (ticking ALL runtimes each round) — the runtime's
        // blocking await would starve the other realms' timers.
        let start = match Self::running_runtime(&mut *self.tab_js(), sandbox) {
            Some(runtime) => runtime.borrow_mut().eval_awaited_start(source, "<devtools>"),
            None => Err(JsError::new("no JavaScript runtime: no document loaded")),
        };
        let out = match start {
            Ok(AwaitedStart::Settled(v)) => Ok(v),
            Ok(AwaitedStart::Pending(id)) => self.drive_await(id, sandbox, wait),
            Err(e) => Err(e),
        };
        self.after_js_in_realm(sandbox);
        out
    }

    // ---------------------------------------------------------------
    // Dedicated workers (M120)
    // ---------------------------------------------------------------

    /// Drain the engine's pending worker events (M120):
    /// lifecycle (`Created` / `Destroyed`) recorded by the
    /// worker lifecycle methods below. The actor calls this
    /// after every command and every idle tick and turns each
    /// event into a `TargetEvent`; it is also how the BiDi
    /// server learns a worker exists (the `realmCreated`
    /// broadcast) and when it dies (`realmDestroyed`).
    pub fn take_worker_events(&mut self) -> Vec<WorkerEvent> {
        std::mem::take(&mut self.worker_events)
    }

    /// Every live worker as the drivers see it (M120): one
    /// `WorkerInfo` per worker runtime across all tabs, in
    /// tab-id then worker-id order (deterministic for the
    /// drivers' target lists). `browser_context_id` is the
    /// OWNING tab's context — a worker target lives in its
    /// page's context (Playwright detaches a target whose
    /// info lacks it).
    pub fn workers(&self) -> Vec<WorkerInfo> {
        let mut tabs: Vec<u64> = self.js_runtimes.keys().copied().collect();
        tabs.sort_unstable();
        let mut out = Vec::new();
        for tab_id in tabs {
            let Some(tab) = self.js_runtimes.get(&tab_id) else {
                continue;
            };
            let ctx_id = self
                .browser
                .tabs()
                .iter()
                .find(|t| t.id == tab_id)
                .map(|t| t.browser_context_id.clone())
                .unwrap_or_else(|| "default".to_string());
            let mut ids: Vec<u64> = tab.worker_runtimes.keys().copied().collect();
            ids.sort_unstable();
            for worker_id in ids {
                let w = &tab.worker_runtimes[&worker_id];
                out.push(WorkerInfo {
                    tab_id,
                    worker_id,
                    target_id: w.target_id,
                    url: w.url.clone(),
                    browser_context_id: ctx_id.clone(),
                });
            }
        }
        out
    }

    /// Route a CDP worker target id to its (tab, worker)
    /// (M120): the CDP server resolves `Runtime.evaluate` /
    /// `callFunctionOn` on a worker session through this map
    /// BEFORE the tab lookup (worker target ids live in a
    /// separate space from tab ids — see
    /// `next_worker_target_id`).
    pub fn resolve_worker_target(&self, target_id: u64) -> Option<(u64, u64)> {
        self.worker_target_ids.get(&target_id).copied()
    }

    /// The worker runtime's console log (M120): empty when
    /// there is no such tab / worker. Used by the actor's
    /// per-worker console diff.
    // M121: owned snapshot, same reason as
    // `script_errors_in_realm`.
    pub fn console_logs_in_worker(&self, tab_id: u64, worker_id: u64) -> Vec<ConsoleEntry> {
        match self
            .js_runtimes
            .get(&tab_id)
            .and_then(|tab| tab.worker_runtimes.get(&worker_id))
        {
            Some(w) => w.runtime.borrow().console_logs().to_vec(),
            None => Vec::new(),
        }
    }

    /// The worker runtime's script errors (M120): empty when
    /// there is no such tab / worker. Used by the actor's
    /// per-worker error diff.
    // M121: owned snapshot, same reason as
    // `script_errors_in_realm`.
    pub fn script_errors_in_worker(&self, tab_id: u64, worker_id: u64) -> Vec<JsError> {
        match self
            .js_runtimes
            .get(&tab_id)
            .and_then(|tab| tab.worker_runtimes.get(&worker_id))
        {
            Some(w) => w.runtime.borrow().script_errors().to_vec(),
            None => Vec::new(),
        }
    }

    /// The runtime that owns a page-side `Worker` object
    /// (M120): the main runtime first, then each sandbox
    /// runtime — a `Worker` can be constructed in ANY realm
    /// of the tab (the constructor queues a realm-blind
    /// `WorkerAction`), so the engine finds the object by
    /// probing each runtime's refs for `__worker_<host_ref>`.
    /// The callback runs while that runtime is mutably
    /// borrowed; `None` = no runtime of this tab holds the
    /// object (a sandbox-created worker before its first
    /// bind — impossible in practice, since `Create` always
    /// binds first).
    #[cfg(feature = "js")]
    fn with_worker_object<F>(&mut self, tab_id: u64, host_ref: u64, mut f: F)
    where
        F: FnMut(&mut BoaRuntime),
    {
        let Some(tab) = self.js_runtimes.get_mut(&tab_id) else {
            return;
        };
        if let Some(mut main) = tab.runtime_mut() {
            if main.has_worker_object(host_ref) {
                f(&mut *main);
                return;
            }
        }
        for mut runtime in tab.sandbox_runtimes.values().map(|rc| rc.borrow_mut()) {
            if runtime.has_worker_object(host_ref) {
                f(&mut *runtime);
                return;
            }
        }
    }

    /// Fail a page-side `Worker` object (M120): dispatch its
    /// `error` event with the load failure message (the
    /// `Worker` stays inert — `postMessage` on it is a
    /// no-op). Runs on whichever runtime of the tab owns the
    /// object (see `with_worker_object`).
    #[cfg(feature = "js")]
    fn fail_worker_on_tab(&mut self, tab_id: u64, host_ref: u64, message: &str) {
        self.with_worker_object(tab_id, host_ref, |runtime| {
            runtime.fail_worker(host_ref, message);
        });
    }

    /// Create a dedicated worker for `tab_id` (M120):
    /// same-origin check, fetch the script through the
    /// resource loader, build the worker runtime, run the
    /// script, bind it back to its page-side `Worker` object,
    /// and record the `Created` event. `url` is the ABSOLUTE
    /// script URL (the constructor already resolved it).
    /// On a fetch / same-origin failure the worker is NOT
    /// created: the `Worker` object gets an `error` event
    /// instead (via `fail_worker`) and the error is returned
    /// (the drain swallows it — the page already has its
    /// `error` event). The owner realm is always the tab's
    /// default window realm (`realm-<tab>`) — the engine can
    /// only compute that id; sandbox-owned workers are a
    /// Tier 2 refinement. A script that THROWS at load still
    /// creates the realm (the throw is recorded in the worker
    /// runtime's `script_errors` and surfaces as the page's
    /// `pageerror` via the actor's per-worker error diff).
    #[cfg(feature = "js")]
    fn create_worker(&mut self, tab_id: u64, url: &str, host_ref: u64) -> Result<u64, String> {
        // M203 A200-H8: cap live dedicated workers per tab
        // (each is a full Boa runtime). Checked BEFORE the
        // script fetch so a constructor loop costs no
        // network either; the page-side object gets the
        // honest `error` event, like a load failure.
        let live_workers = self
            .js_runtimes
            .get(&tab_id)
            .map(|tab| tab.worker_runtimes.len())
            .unwrap_or(0);
        if live_workers >= MAX_WORKERS_PER_TAB {
            let msg = "Worker: too many live dedicated workers".to_string();
            self.fail_worker_on_tab(tab_id, host_ref, &msg);
            return Err(msg);
        }
        let (doc_url, ctx_id) = match self.browser.tabs().iter().find(|t| t.id == tab_id) {
            Some(tab) => (tab.url.clone(), tab.browser_context_id.clone()),
            None => return Err(format!("no such tab: {tab_id}")),
        };
        // M202: upgrade-insecure-requests for worker scripts.
        let upgraded_worker_url;
        let url = {
            let policy = self
                .js_runtimes
                .get(&tab_id)
                .map(|tab| tab.policy.clone())
                .unwrap_or_default();
            if policy.upgrade_insecure_requests() {
                upgraded_worker_url =
                    veyra_core::upgraded_url(url).unwrap_or_else(|| url.to_string());
                upgraded_worker_url.as_str()
            } else {
                url
            }
        };
        if !veyra_js::same_origin(url, &doc_url) {
            let msg = format!("Worker: cross-origin worker script not supported: {url}");
            self.fail_worker_on_tab(tab_id, host_ref, &msg);
            return Err(msg);
        }
        // M201 H3: CSP worker-src.
        let worker_policy = self
            .js_runtimes
            .get(&tab_id)
            .map(|tab| tab.policy.clone())
            .unwrap_or_default();
        if !worker_policy.allows_url("worker-src", &doc_url, url) {
            let msg = "Worker: blocked by Content Security Policy".to_string();
            self.fail_worker_on_tab(tab_id, host_ref, &msg);
            return Err(msg);
        }
        let loaded = {
            let loader_rc = self.active_loader();
            let mut loader = loader_rc.borrow_mut();
            loader.fetch(&ResourceRequest {
                url: url.to_string(),
                kind: ResourceKind::Script,
                referrer: doc_url.clone(),
                context_id: ctx_id,
                request_id: None,
                method: "GET".to_string(),
                body: None,
                // M142: a worker script is fetched as a CLASSIC
                // script (cross-origin workers are rejected
                // above, so no CORS check applies here) — the
                // worker's own module imports go through the
                // module hook, which carries the mode.
                module_credentials: None,
                referrer_policy: worker_policy.referrer_policy.clone(),
                top_level: Some(doc_url.clone()),
                headers: Vec::new(),
            })
        };
        let source = match loaded {
            Ok(loaded) => loaded.decoded_text(false),
            Err(err) => {
                let msg = format!("Worker: failed to load {url}: {}", err.reason);
                self.fail_worker_on_tab(tab_id, host_ref, &msg);
                return Err(msg);
            }
        };
        let worker_id = self.next_worker_id;
        self.next_worker_id += 1;
        let target_id = self.next_worker_target_id;
        self.next_worker_target_id += 1;
        // M121: the `Ref` temporary must die at the end of
        // its own statement — holding it across the `&mut self`
        // fail call below borrows `self` twice.
        let shared = self
            .js_runtimes
            .get(&tab_id)
            .and_then(|tab| tab.runtime_ref())
            .map(|main| main.shared_doc());
        let Some(shared) = shared else {
            let msg = "Worker: no JavaScript runtime: no document loaded".to_string();
            self.fail_worker_on_tab(tab_id, host_ref, &msg);
            return Err(msg);
        };
        let mut worker = match BoaRuntime::new_worker(&shared) {
            Ok(w) => w,
            Err(e) => {
                let msg = format!("Worker: failed to create worker runtime: {}", e.message);
                self.fail_worker_on_tab(tab_id, host_ref, &msg);
                return Err(msg);
            }
        };
        worker.set_worker_id(worker_id);
        // The load throw (if any) is recorded in the worker
        // runtime's `script_errors` — the realm still exists.
        let _ = worker.eval(&source, url);
        let record = WorkerRuntime {
            runtime: Rc::new(RefCell::new(worker)),
            url: url.to_string(),
            target_id,
            onerror_reported: 0,
        };
        match self.js_runtimes.get_mut(&tab_id) {
            Some(tab) => {
                tab.worker_runtimes.insert(worker_id, record);
            }
            None => {
                // The tab died between the fetch and the insert
                // (a navigation racing the drain): the runtime
                // drops here, no realm ever existed.
                return Err(format!("no such tab: {tab_id}"));
            }
        }
        self.worker_target_ids.insert(target_id, (tab_id, worker_id));
        self.worker_hosts.insert(worker_id, (tab_id, host_ref));
        // Bind the page-side object (whichever realm owns it)
        // — this moves its pending `postMessage`s into the
        // worker's inbound queue.
        self.with_worker_object(tab_id, host_ref, |runtime| {
            runtime.bind_worker(host_ref, worker_id);
        });
        self.worker_events.push(WorkerEvent::Created {
            tab_id,
            worker_id,
            target_id,
            url: url.to_string(),
            owner_realm: format!("realm-{tab_id}"),
        });
        Ok(worker_id)
    }

    /// Terminate a worker (M120): release its runtime, drop
    /// its CDP target id, and record the `Destroyed` event.
    /// The `worker_hosts` entry SURVIVES (see the field doc)
    /// so outbound messages posted before the terminate are
    /// still delivered. No-op for an unknown worker id.
    #[cfg(feature = "js")]
    fn terminate_worker(&mut self, tab_id: u64, worker_id: u64) {
        let removed = match self.js_runtimes.get_mut(&tab_id) {
            Some(tab) => tab.worker_runtimes.remove(&worker_id),
            None => None,
        };
        if let Some(w) = removed {
            w.runtime.borrow_mut().release_document();
            self.worker_target_ids.remove(&w.target_id);
            self.worker_events.push(WorkerEvent::Destroyed {
                tab_id,
                worker_id,
                target_id: w.target_id,
            });
            veyra_js::force_collect();
        }
    }

    /// Kill every worker of a tab (M120): navigation / tab
    /// close. Releases each runtime, drops each target id,
    /// records one `Destroyed` event per worker, and prunes
    /// the tab's `worker_hosts` entries (the page-side
    /// objects die with the document). One `force_collect`
    /// at the end, not per worker (the M47 discipline).
    #[cfg(feature = "js")]
    fn kill_workers_of_tab(&mut self, tab_id: u64) {
        let ids: Vec<u64> = match self.js_runtimes.get(&tab_id) {
            Some(tab) => tab.worker_runtimes.keys().copied().collect(),
            None => Vec::new(),
        };
        if ids.is_empty() {
            return;
        }
        let mut released = false;
        for worker_id in &ids {
            let mut target_id = 0;
            if let Some(tab) = self.js_runtimes.get_mut(&tab_id) {
                if let Some(w) = tab.worker_runtimes.remove(worker_id) {
                    // Capture the target id BEFORE dropping
                    // the mapping — the `Destroyed` event below
                    // is the last place it exists.
                    target_id = w.target_id;
                    w.runtime.borrow_mut().release_document();
                    self.worker_target_ids.remove(&w.target_id);
                    released = true;
                }
            }
            self.worker_events.push(WorkerEvent::Destroyed {
                tab_id,
                worker_id: *worker_id,
                target_id,
            });
        }
        self.worker_hosts.retain(|_, (t, _)| *t != tab_id);
        if released {
            veyra_js::force_collect();
        }
    }

    /// Drain the tab's queued worker actions (M120): the
    /// engine-side half of the `Worker` constructor /
    /// `terminate()` / worker `close()`. Loops like the
    /// history drain — a worker script evaluated by a `Create`
    /// may queue a `Terminate` (`close()`), which applies
    /// next, in order. Each iteration consumes ≥1 action and
    /// queues at most one `Terminate`, so the loop terminates.
    /// Called at the end of `after_js_for_in_realm`, after the
    /// history / submit / navigate drains.
    #[cfg(feature = "js")]
    fn drain_worker_actions(&mut self, tab_id: u64) {
        loop {
            let actions = match self
                .js_runtimes
                .get(&tab_id)
                .and_then(|tab| tab.runtime_ref())
            {
                Some(main) => main.take_worker_actions(),
                None => Vec::new(),
            };
            if actions.is_empty() {
                break;
            }
            for action in actions {
                match action {
                    WorkerAction::Create { url, host_ref } => {
                        let _ = self.create_worker(tab_id, &url, host_ref);
                    }
                    WorkerAction::Terminate { worker_id } => {
                        self.terminate_worker(tab_id, worker_id);
                    }
                    WorkerAction::TerminateHost { host_ref } => {
                        // The page-side `terminate()`: resolve
                        // the host ref to a live worker, else
                        // drop the still-pending `Create` for
                        // that object (a `terminate()` before
                        // the drain ever ran).
                        let live = self
                            .worker_hosts
                            .iter()
                            .find(|(_, (t, h))| *t == tab_id && *h == host_ref)
                            .map(|(id, _)| *id);
                        match live {
                            Some(worker_id) => self.terminate_worker(tab_id, worker_id),
                            None => {
                                if let Some(tab) = self.js_runtimes.get_mut(&tab_id) {
                                    if let Some(main) = tab.runtime_mut() {
                                        main.drop_pending_worker_create(host_ref);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// Drain the tab's queued worker outbound messages (M120):
    /// each `(worker_id, json)` is a `postMessage` from a
    /// worker to its page-side `Worker` object, dispatched as
    /// a `message` event there (whichever realm owns the
    /// object). Resolves through `worker_hosts`, which
    /// survives `terminate()` — a message posted before the
    /// terminate is still delivered. Called at the end of
    /// `after_js_for_in_realm`, after the actions drain.
    #[cfg(feature = "js")]
    fn drain_worker_outbound(&mut self, tab_id: u64) {
        let outbound = match self
            .js_runtimes
            .get(&tab_id)
            .and_then(|tab| tab.runtime_ref())
        {
            Some(main) => main.take_worker_outbound(),
            None => Vec::new(),
        };
        for (worker_id, payload) in &outbound {
            let Some((_, host_ref)) = self.worker_hosts.get(worker_id).copied() else {
                continue;
            };
            self.with_worker_object(tab_id, host_ref, |runtime| {
                runtime.dispatch_worker_message(host_ref, payload);
            });
        }
    }

    /// Report a worker runtime's NEW script errors to its
    /// `onerror` handler (M120): the M96 watermark
    /// (`onerror_reported`) diffed against
    /// `script_errors()` after every worker entry point. A
    /// load-time throw reaches here from `tick_js` (the
    /// worker's script runs inside a drain, not inside an
    /// evaluate the actor diffs) and from the worker
    /// evaluate / call paths below.
    #[cfg(feature = "js")]
    fn report_worker_errors(&mut self, tab_id: u64, worker_id: u64) {
        let messages: Vec<(String, String, u32, u32)> = match self
            .js_runtimes
            .get_mut(&tab_id)
            .and_then(|tab| tab.worker_runtimes.get_mut(&worker_id))
        {
            Some(w) => {
                let errors = w.runtime.borrow().script_errors().to_vec();
                let new = errors[w.onerror_reported.min(errors.len())..]
                    .iter()
                    // M175: the worker `onerror` message is the
                    // BARE message of the thrown value (WHATWG
                    // HTML §8.1.4.6), not the recorded
                    // `JsError.message` — that is Boa's formatted
                    // display (`Name: message (file:line:col)\n
                    // at ...`), kept verbatim in `script_errors`
                    // for automation. Only the `Name: message
                    // (location)` shape is stripped; anything
                    // else (a thrown string, a number, an
                    // unrecognized shape) passes through as its
                    // first line.
                    .map(|e| {
                        (
                            bare_worker_error_message(&e.message),
                            e.filename.clone().unwrap_or_default(),
                            e.line.unwrap_or(0),
                            e.column.unwrap_or(0),
                        )
                    })
                    .collect();
                w.onerror_reported = errors.len();
                new
            }
            None => Vec::new(),
        };
        for (message, filename, lineno, colno) in messages {
            if let Some(tab) = self.js_runtimes.get_mut(&tab_id) {
                if let Some(w) = tab.worker_runtimes.get_mut(&worker_id) {
                    w.runtime.borrow_mut().call_worker_onerror(&message);
                }
            }
            // M221: the same error as an ErrorEvent on the
            // parent realm's Worker object (onerror +
            // addEventListener('error')).
            if let Some((_, host_ref)) = self.worker_hosts.get(&worker_id).copied() {
                self.with_worker_object(tab_id, host_ref, |runtime| {
                    runtime.dispatch_worker_error(
                        host_ref, &message, &filename, lineno, colno,
                    );
                });
            }
        }
    }

    /// Evaluate a source in a worker realm (M120): the worker
    /// analogue of `evaluate_js_in_realm` — layout first,
    /// then the eval in the worker runtime, then the worker
    /// `onerror` diff, then the tab's `after_js` drains
    /// (a worker evaluate may `postMessage` to the page).
    /// No navigation hooks (a worker cannot navigate) and no
    /// sandbox pre-creation (the worker must already exist).
    #[cfg(feature = "js")]
    pub fn evaluate_js_in_worker(
        &mut self,
        tab_id: u64,
        worker_id: u64,
        source: &str,
    ) -> Result<JsValue, JsError> {
        self.layout_before_js();
        let out = match self
            .js_runtimes
            .get_mut(&tab_id)
            .and_then(|tab| tab.worker_runtimes.get_mut(&worker_id))
        {
            Some(w) => w.runtime.borrow_mut().eval(source, "<devtools>"),
            None => Err(JsError::new(format!("no such worker: {worker_id}"))),
        };
        self.report_worker_errors(tab_id, worker_id);
        self.after_js_for(tab_id);
        out
    }

    /// Awaited evaluate in a worker realm (M120): mirrors
    /// `evaluate_js_awaited_in_realm` with the worker
    /// runtime as the await owner. `wait: None` = the CDP
    /// fast-error path (10 fast rounds, then fail);
    /// `Some(d)` = the BiDi real-time path (30 s).
    #[cfg(feature = "js")]
    pub fn evaluate_js_awaited_in_worker(
        &mut self,
        tab_id: u64,
        worker_id: u64,
        source: &str,
        wait: Option<Duration>,
    ) -> Result<JsValue, JsError> {
        self.layout_before_js();
        let start = match self
            .js_runtimes
            .get_mut(&tab_id)
            .and_then(|tab| tab.worker_runtimes.get_mut(&worker_id))
        {
            Some(w) => w.runtime.borrow_mut().eval_awaited_start(source, "<devtools>"),
            None => Err(JsError::new(format!("no such worker: {worker_id}"))),
        };
        let out = match start {
            Ok(AwaitedStart::Settled(v)) => Ok(v),
            Ok(AwaitedStart::Pending(id)) => self.drive_await_worker(tab_id, worker_id, id, wait),
            Err(e) => Err(e),
        };
        self.report_worker_errors(tab_id, worker_id);
        self.after_js_for(tab_id);
        out
    }

    /// Drive a pending worker await (M120): the worker
    /// analogue of `drive_await` — ticks ALL runtimes each
    /// round (the worker's timers live on the shared clock)
    /// and polls the await on the worker runtime.
    #[cfg(feature = "js")]
    fn drive_await_worker(
        &mut self,
        tab_id: u64,
        worker_id: u64,
        id: u64,
        wait: Option<Duration>,
    ) -> Result<JsValue, JsError> {
        let Some(bound) = wait else {
            if let Some(tab) = self.js_runtimes.get_mut(&tab_id) {
                if let Some(w) = tab.worker_runtimes.get_mut(&worker_id) {
                    w.runtime.borrow_mut().cancel_awaited(id);
                }
            }
            return Err(JsError::new("promise did not settle after draining jobs")
                .with_filename("<devtools>"));
        };
        let deadline = Instant::now() + bound;
        loop {
            self.tick_js(Instant::now());
            let polled = match self
                .js_runtimes
                .get_mut(&tab_id)
                .and_then(|tab| tab.worker_runtimes.get_mut(&worker_id))
            {
                Some(w) => w.runtime.borrow_mut().poll_awaited(id, "<devtools>"),
                None => None,
            };
            if let Some(result) = polled {
                return result;
            }
            if Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        if let Some(tab) = self.js_runtimes.get_mut(&tab_id) {
            if let Some(w) = tab.worker_runtimes.get_mut(&worker_id) {
                w.runtime.borrow_mut().cancel_awaited(id);
            }
        }
        Err(JsError::new("promise did not settle after draining jobs").with_filename("<devtools>"))
    }

    /// Call a function in a worker realm (M120): the worker
    /// analogue of `call_function_on_in_realm`, without the
    /// node machinery — a worker has no document, so a node
    /// reference in `this` / arguments is an honest error
    /// (`"node references are not available in worker
    /// realms"`), and object handles are pre-validated
    /// against the worker runtime (the sandbox rule: a
    /// foreign id fails with `"no such handle: {id}"`, never
    /// a wrong object). `this: None` = the worker global.
    #[cfg(feature = "js")]
    pub fn call_function_in_worker(
        &mut self,
        tab_id: u64,
        worker_id: u64,
        function_source: &str,
        this: Option<CallArgument>,
        args: &[CallArgument],
        await_promise: bool,
        wait: Option<Duration>,
    ) -> Result<JsValue, JsError> {
        self.layout_before_js();
        let this_object: Option<JsObjectId> = match this {
            None => None,
            Some(CallArgument::ObjectId(id)) => Some(id),
            Some(CallArgument::NodeSharedId(_)) => {
                return Err(JsError::new(
                    "node references are not available in worker realms",
                ));
            }
            Some(CallArgument::Value(_)) | Some(CallArgument::Json(_)) => {
                return Err(JsError::new(
                    "callFunction `this` must be an object handle or a node reference",
                ));
            }
        };
        let mut resolved_args: Vec<CallArgument> = Vec::with_capacity(args.len());
        for arg in args {
            match arg {
                CallArgument::NodeSharedId(_) => {
                    return Err(JsError::new(
                        "node references are not available in worker realms",
                    ));
                }
                other => resolved_args.push(other.clone()),
            }
        }
        let start = match self
            .js_runtimes
            .get_mut(&tab_id)
            .and_then(|tab| tab.worker_runtimes.get_mut(&worker_id))
        {
            Some(w) => {
                if let Some(id) = this_object {
                    if !w.runtime.borrow_mut().object_exists(id) {
                        return Err(JsError::new(format!("no such handle: {id}")));
                    }
                }
                for arg in &resolved_args {
                    if let CallArgument::ObjectId(id) = arg {
                        if !w.runtime.borrow_mut().object_exists(*id) {
                            return Err(JsError::new(format!("no such handle: {id}")));
                        }
                    }
                }
                w.runtime.borrow_mut().call_function_on_start(
                    function_source,
                    this_object,
                    &resolved_args,
                    await_promise,
                )
            }
            None => Err(JsError::new(format!("no such worker: {worker_id}"))),
        };
        let out = match start {
            Ok(AwaitedStart::Settled(v)) => Ok(v),
            Ok(AwaitedStart::Pending(id)) => self.drive_await_worker(tab_id, worker_id, id, wait),
            Err(e) => Err(e),
        };
        self.report_worker_errors(tab_id, worker_id);
        self.after_js_for(tab_id);
        out
    }

    /// Serialize a JS object by its `__veyra_refs` id in a
    /// worker realm (M120): the worker analogue of
    /// `serialize_object_in_realm` (the handle is looked up
    /// in the worker runtime's refs — a foreign id yields
    /// `None`, never a wrong object).
    pub fn serialize_object_in_worker(
        &mut self,
        tab_id: u64,
        worker_id: u64,
        id: JsObjectId,
        max_depth: u32,
    ) -> Option<veyra_js::SerializedValue> {
        let tab = self.js_runtimes.get_mut(&tab_id)?;
        let w = tab.worker_runtimes.get_mut(&worker_id)?;
        w.runtime.borrow_mut().serialize_object(id, max_depth)
    }

    /// Call a function (given as source) with a `this` value and
    /// arguments — CDP `Runtime.callFunctionOn` (M21). `this` is
    /// `None` for the global object; object arguments pass by
    /// handle (`CallArgument::ObjectId`), plain values directly,
    /// JSON-serialized composites via `CallArgument::Json`. A
    /// BiDi node reference (`CallArgument::NodeSharedId`, M53)
    /// in `this` or in the arguments is resolved engine-side
    /// first (the node store lives here, not in the runtime);
    /// an unknown sharedId is the `"no such handle: …"` host
    /// error the BiDi dispatcher maps to the wire code. With
    /// `await_promise` a promise result is drained until it
    /// settles, like `evaluate_js_awaited`. A throw inside the
    /// called function is a `JsError` (the caller maps it to
    /// `exceptionDetails`), not a transport error. Does not
    /// change `run_scripts` behaviour. M105: `wait` is the
    /// real-time bound for the await path (`Some` = BiDi with
    /// `awaitPromise`, 30 s; `None` = the CDP fast-error path).
    /// Main-realm shorthand for `call_function_on_in_realm`
    /// (M111).
    pub fn call_function_on(
        &mut self,
        function_source: &str,
        this: Option<CallArgument>,
        args: &[CallArgument],
        await_promise: bool,
        wait: Option<Duration>,
    ) -> Result<JsValue, JsError> {
        self.call_function_on_in_realm(function_source, this, args, await_promise, wait, None)
    }

    /// Realm-aware `call_function_on` (M111): `sandbox:
    /// Some(name)` calls in that sandbox realm. Handles are
    /// realm-scoped (per-realm refs): an object handle from
    /// ANOTHER realm used as `this`/argument is pre-validated
    /// against the running runtime and fails honestly with
    /// `"no such handle: {id}"` (the BiDi dispatcher maps it
    /// to the wire code) — never a wrong object. Node
    /// references are the exception: they resolve by sharedId
    /// into a wrapper minted in the RUNNING realm (the sharedId
    /// is the realm-independent identity — Puppeteer's `page.$`
    /// passes the main-realm document handle into its internal
    /// sandbox realm, and that must work). Main-realm
    /// behaviour is byte-identical to before (no pre-validation:
    /// the runtime's own "Could not find object" error is
    /// pinned by CDP gates).
    pub fn call_function_on_in_realm(
        &mut self,
        function_source: &str,
        this: Option<CallArgument>,
        args: &[CallArgument],
        await_promise: bool,
        wait: Option<Duration>,
        sandbox: Option<&str>,
    ) -> Result<JsValue, JsError> {
        // M35: layout first (see `evaluate_js`).
        self.layout_before_js();
        // M121: no dispatch drain anymore (see
        // `evaluate_js_in_realm`).
        // M111: the sandbox runtime must exist BEFORE node
        // references resolve — they mint their wrapper in the
        // running realm.
        if let Some(name) = sandbox {
            let tab_id = self.browser.active_tab().id;
            self.ensure_sandbox_runtime(tab_id, name)?;
        }
        // M53: resolve node references before delegating — the
        // runtime only ever sees plain object ids.
        let this_object: Option<JsObjectId> = match this {
            None => None,
            Some(CallArgument::ObjectId(id)) => Some(id),
            Some(CallArgument::NodeSharedId(shared_id)) => {
                Some(self.resolve_node_shared_id(&shared_id, sandbox)?)
            }
            Some(CallArgument::Value(_)) | Some(CallArgument::Json(_)) => {
                return Err(JsError::new(
                    "callFunction `this` must be an object handle or a node reference",
                ));
            }
        };
        let mut resolved_args: Vec<CallArgument> = Vec::with_capacity(args.len());
        for arg in args {
            match arg {
                CallArgument::NodeSharedId(shared_id) => resolved_args.push(
                    CallArgument::ObjectId(
                        self.resolve_node_shared_id(shared_id, sandbox)?,
                    ),
                ),
                other => resolved_args.push(other.clone()),
            }
        }
        let start = match Self::running_runtime(&mut *self.tab_js(), sandbox) {
            Some(runtime) => {
                if sandbox.is_some() {
                    // M111: cross-realm handle pre-validation
                    // (see the doc comment above).
                    if let Some(id) = this_object {
                        if !runtime.borrow_mut().object_exists(id) {
                            return Err(JsError::new(format!("no such handle: {id}")));
                        }
                    }
                    for arg in &resolved_args {
                        if let CallArgument::ObjectId(id) = arg {
                            if !runtime.borrow_mut().object_exists(*id) {
                                return Err(JsError::new(format!("no such handle: {id}")));
                            }
                        }
                    }
                }
                runtime.borrow_mut().call_function_on_start(
                    function_source,
                    this_object,
                    &resolved_args,
                    await_promise,
                )
            }
            None => Err(JsError::new("no JavaScript runtime: no document loaded")),
        };
        // M111 §2.9: a pending await is driven engine-side
        // (ticking ALL runtimes each round — see `drive_await`).
        let out = match start {
            Ok(AwaitedStart::Settled(v)) => Ok(v),
            Ok(AwaitedStart::Pending(id)) => self.drive_await(id, sandbox, wait),
            Err(e) => Err(e),
        };
        self.after_js_in_realm(sandbox);
        out
    }

    /// Serialize a JS object (by its `__veyra_refs` id) to a JSON
    /// value — BiDi `script.evaluate` / `script.callFunction`
    /// results with `resultOwnership: "none"` (M23). `None` = no
    /// runtime, or the value is not JSON-shaped (function, DOM
    /// node, date, ...). Reading runs getters, so the dirty chain
    /// is re-checked afterwards, exactly like `call_function_on`.
    /// Main-realm shorthand for `serialize_object_in_realm`
    /// (M111).
    pub fn serialize_object(
        &mut self,
        id: JsObjectId,
        max_depth: u32,
    ) -> Option<veyra_js::SerializedValue> {
        self.serialize_object_in_realm(id, max_depth, None)
    }

    /// Realm-aware `serialize_object` (M111): the handle is
    /// looked up in the RUNNING realm's refs — a foreign id
    /// naturally yields `None` (never a wrong object).
    pub fn serialize_object_in_realm(
        &mut self,
        id: JsObjectId,
        max_depth: u32,
        sandbox: Option<&str>,
    ) -> Option<veyra_js::SerializedValue> {
        if let Some(name) = sandbox {
            let tab_id = self.browser.active_tab().id;
            if self.ensure_sandbox_runtime(tab_id, name).is_err() {
                return None;
            }
        }
        let out = match Self::running_runtime(&mut *self.tab_js(), sandbox) {
            Some(runtime) => runtime.borrow_mut().serialize_object(id, max_depth),
            None => None,
        };
        self.after_js_in_realm(sandbox);
        out
    }

    /// Register a script to evaluate before the document's own
    /// scripts on every document load after registration (CDP
    /// `Page.addScriptToEvaluateOnNewDocument`, BiDi
    /// `script.addPreloadScript`). Returns the script's
    /// identifier (for `remove_init_script`). A script
    /// registered after a document loaded does not run on that
    /// document — only on later loads. `contexts: None` runs on
    /// every tab; `Some(ids)` runs only on those tabs (M108).
    /// `from_bidi` selects the evaluate-then-call contract
    /// (M108); `false` executes as a classic script, as CDP
    /// does. `sandbox: Some(name)` (M111 Tier 2) runs the script
    /// in that sandbox realm; `None` is the main realm. A scoped
    /// script registered for a tab that later closes stays
    /// registered (harmless: it matches no live tab);
    /// `remove_init_script` still removes it. `owner` (M117)
    /// records who the script belongs to: `Global` for CDP
    /// scripts, `Session(id)` for BiDi scripts — the owner
    /// decides the script's lifetime (pruned at session end)
    /// and who may remove it via `removePreloadScript`.
    pub fn add_init_script(
        &mut self,
        source: String,
        contexts: Option<Vec<u64>>,
        from_bidi: bool,
        sandbox: Option<String>,
        owner: InitScriptOwner,
    ) -> String {
        self.add_init_script_scoped(source, contexts, None, from_bidi, sandbox, owner)
    }

    /// M204 A200-M17: `add_init_script` with a user-context
    /// scope (BiDi `userContexts`). A user-context-scoped
    /// script does NOT claim tabs for its session (the scope
    /// decides alone, like explicit `contexts`).
    pub fn add_init_script_scoped(
        &mut self,
        source: String,
        contexts: Option<Vec<u64>>,
        user_contexts: Option<Vec<String>>,
        from_bidi: bool,
        sandbox: Option<String>,
        owner: InitScriptOwner,
    ) -> String {
        // M202 H14: a session-global preload claims every
        // currently-unclaimed tab for its session (the tabs
        // it is about to navigate); tabs another session
        // already owns stay foreign to it.
        if contexts.is_none() && user_contexts.is_none() {
            if let InitScriptOwner::Session(session_id) = &owner {
                for tab_id in self.browser.tab_ids() {
                    self.init_tab_owners
                        .entry(tab_id)
                        .or_insert_with(|| session_id.clone());
                }
            }
        }
        self.add_init_script_channel(
            source, contexts, user_contexts, from_bidi, sandbox, owner, None,
        )
    }

    /// M245: `add_init_script_scoped` with a BiDi channel
    /// argument (`script.message`).
    #[allow(clippy::too_many_arguments)]
    pub fn add_init_script_channel(
        &mut self,
        source: String,
        contexts: Option<Vec<u64>>,
        user_contexts: Option<Vec<String>>,
        from_bidi: bool,
        sandbox: Option<String>,
        owner: InitScriptOwner,
        channel: Option<String>,
    ) -> String {
        if contexts.is_none() && user_contexts.is_none() {
            if let InitScriptOwner::Session(session_id) = &owner {
                for tab_id in self.browser.tab_ids() {
                    self.init_tab_owners
                        .entry(tab_id)
                        .or_insert_with(|| session_id.clone());
                }
            }
        }
        self.next_init_script_id += 1;
        let identifier = format!("init-{}", veyra_core::random_token());
        self.init_scripts.push(InitScript {
            id: identifier.clone(),
            source,
            contexts,
            user_contexts,
            from_bidi,
            sandbox,
            owner,
            channel,
        });
        identifier
    }

    /// Remove a script registered by `add_init_script`. Returns
    /// `false` when no script with that identifier exists.
    /// Owner-blind on purpose: the CDP path
    /// (`Page.removeScriptToEvaluateOnNewDocument`) has no
    /// session concept, so it removes by id alone (M117).
    pub fn remove_init_script(&mut self, identifier: &str) -> bool {
        let before = self.init_scripts.len();
        self.init_scripts
            .retain(|script| script.id.as_str() != identifier);
        self.init_scripts.len() != before
    }

    /// Remove a script registered by `add_init_script`, but only
    /// when its owner matches (M117 — the BiDi
    /// `script.removePreloadScript` path). Returns `false` when
    /// no script with that identifier exists AND when the
    /// identifier belongs to a different owner — the caller
    /// cannot distinguish the two, so one session cannot probe
    /// another session's scripts. A session-owned script is
    /// removable only by its own session; a `Global` script is
    /// removable only via the owner-blind `remove_init_script`
    /// (CDP), never via BiDi.
    pub fn remove_init_script_for_owner(
        &mut self,
        identifier: &str,
        owner: &InitScriptOwner,
    ) -> bool {
        let before = self.init_scripts.len();
        self.init_scripts.retain(|script| {
            !(script.id.as_str() == identifier && script.owner == *owner)
        });
        self.init_scripts.len() != before
    }

    /// Prune every script owned by one BiDi session (M117).
    /// Called on `session.end` and on connection close. Returns
    /// how many scripts were removed. `Global` (CDP) scripts
    /// are untouched.
    pub fn remove_init_scripts_of_session(&mut self, session_id: &str) -> usize {
        let before = self.init_scripts.len();
        self.init_scripts.retain(|script| {
            script.owner != InitScriptOwner::Session(session_id.to_string())
        });
        // M202 H14: release the session's tab claims too, so a
        // later session can claim those tabs for its preloads.
        self.init_tab_owners.retain(|_, owner| owner != session_id);
        before - self.init_scripts.len()
    }

    /// M202 H14: claim a tab for an automation session (a tab
    /// the session created). First claim wins — a tab another
    /// session owns is not stolen.
    pub fn claim_tab_for_session(&mut self, tab_id: u64, session_id: &str) {
        self.init_tab_owners
            .entry(tab_id)
            .or_insert_with(|| session_id.to_string());
    }

    /// M202 H14: whether an init script applies to a tab load.
    /// Explicit contexts decide alone; a session-global script
    /// (`contexts: None`, owner Session) applies only to tabs
    /// its session owns; Global applies everywhere. M204
    /// A200-M17: a user-context scope decides alone too — the
    /// tab's browser context must be in the list (a tab
    /// created after registration in that user context
    /// matches; every other user context's tabs do not).
    pub(crate) fn init_script_applies(&self, script: &InitScript, tab_id: u64) -> bool {
        if let Some(user_contexts) = &script.user_contexts {
            return self
                .browser
                .tabs()
                .iter()
                .find(|t| t.id == tab_id)
                .is_some_and(|t| user_contexts.iter().any(|u| u == &t.browser_context_id));
        }
        match &script.contexts {
            Some(ids) => ids.contains(&tab_id),
            None => match &script.owner {
                InitScriptOwner::Global => true,
                InitScriptOwner::Session(session_id) => {
                    self.init_tab_owners.get(&tab_id) == Some(session_id)
                }
            },
        }
    }

    /// Dispatch a synthetic event at `node` (bubbles, cancelable).
    /// Returns `false` when the event was cancelable and its
    /// default was prevented. Without a runtime this falls back
    /// to the Rust-only `veyra_dom::dispatch_event`.
    pub fn dispatch_event(&mut self, node: &NodeRef, event_type: &str) -> bool {
        let result = match self.tab_js().runtime_mut() {
            Some(mut runtime) => runtime.dispatch_event(node, event_type, true, true),
            None => {
                veyra_dom::dispatch_event(node, veyra_dom::Event::bubbling(event_type))
            }
        };
        self.after_js();
        result
    }

    /// Dispatch a synthetic `click` event at `node`.
    pub fn dispatch_click(&mut self, node: &NodeRef) -> bool {
        self.dispatch_event(node, "click")
    }

    /// The topmost element at CSS point `(x, y)` (M37), or `None`
    /// when no element's border box contains the point (or the
    /// point is non-finite). Layout runs first when dirty (the
    /// `layout_before_js` pattern), so the hit-test sees the
    /// current boxes. `document.elementFromPoint` is the same
    /// hit-test, reached from JS through the hit-test hook.
    pub fn element_from_point(&mut self, x: f64, y: f64) -> Option<NodeRef> {
        self.elements_from_point(x, y).into_iter().next()
    }

    /// All elements at CSS point `(x, y)`, topmost first (M37).
    /// `document.elementsFromPoint` is the same list, reached
    /// from JS through the hit-test hook.
    pub fn elements_from_point(&mut self, x: f64, y: f64) -> Vec<NodeRef> {
        if !x.is_finite() || !y.is_finite() {
            return Vec::new();
        }
        let Some(doc) = self.browser.active_tab().document.as_ref() else {
            return Vec::new();
        };
        let root = doc.root.clone();
        self.force_layout();
        // Clone the active tab's map Rc first (M41): the map
        // lives in the tab's `TabJs`, not on the engine. Bind
        // the result to a local — a tail-expression borrow of
        // the map does not outlive the temporary `Ref`.
        // M88: the same TabJs borrow yields the scroll maps;
        // the hit test is in viewport space, so the
        // layout-space rects are translated by the per-node
        // container `adjust` and the document offset. No
        // runtime → empty adjust + (0, 0), i.e. the M37 call.
        let tab = self.tab_js();
        let geometry_map = tab.geometry_map.clone();
        let scroll_maps = tab.runtime_ref().map(|rt| rt.scroll_maps());
        let hits = match &scroll_maps {
            Some(maps) => crate::dom::hit_test(
                &geometry_map.borrow(),
                &maps.adjust.borrow(),
                maps.doc_offset.get(),
                &root,
                x,
                y,
            ),
            // No runtime → no scrolls exist: empty adjust +
            // (0, 0) is the pre-M88 call.
            None => {
                let empty: HashMap<usize, (f32, f32)> = HashMap::new();
                crate::dom::hit_test(&geometry_map.borrow(), &empty, (0.0, 0.0), &root, x, y)
            }
        };
        hits
    }

    /// M184: hit-test `(x, y)` in `frame` (None = top),
    /// descending into nested child frames. Returns
    /// (target, owning frame, frame-local x, frame-local y).
    pub(crate) fn hit_in_frame(
        &mut self,
        frame: Option<u64>,
        x: f64,
        y: f64,
    ) -> Option<(NodeRef, Option<u64>, f64, f64)> {
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        let (root, scroll_maps) = match frame {
            Some(frame_id) => {
                let (_, runtime, root) = self.frame_runtime(frame_id)?;
                let maps = runtime.borrow().scroll_maps();
                (root, Some(maps))
            }
            None => {
                let root = self.browser.active_tab().document.as_ref()?.root.clone();
                let maps = self.tab_js().runtime_ref().map(|rt| rt.scroll_maps());
                (root, maps)
            }
        };
        let geometry_map = self.tab_js().geometry_map.clone();
        let hits = match &scroll_maps {
            Some(maps) => crate::dom::hit_test(
                &geometry_map.borrow(),
                &maps.adjust.borrow(),
                maps.doc_offset.get(),
                &root,
                x,
                y,
            ),
            None => {
                let empty: HashMap<usize, (f32, f32)> = HashMap::new();
                crate::dom::hit_test(&geometry_map.borrow(), &empty, (0.0, 0.0), &root, x, y)
            }
        };
        let target = hits.into_iter().next()?;
        // Descend: hit iframe/frame element with a live child.
        let child = self
            .frame_by_node()
            .get(&(Rc::as_ptr(&target) as usize))
            .copied();
        if let Some(child_id) = child {
            if let Some(rect) = geometry_map
                .borrow()
                .get(&(Rc::as_ptr(&target) as usize))
                .copied()
            {
                if let Some(hit) = self.hit_in_frame(
                    Some(child_id),
                    x - rect.x as f64,
                    y - rect.y as f64,
                ) {
                    return Some(hit);
                }
            }
        }
        Some((target, frame, x, y))
    }

    /// Dispatch a synthetic mouse event at CSS point `(x, y)`
    /// (M37 — the `Input.dispatchMouseEvent` path). Layout runs
    /// first, then the point is hit-tested; when no element is
    /// hit, NO event is dispatched and the call still succeeds
    /// (Chrome dispatches no element event for an empty point
    /// either). The event sequence per kind:
    /// - `Moved` → one `mousemove` on the target;
    /// - `Pressed` → one `mousedown` on the target;
    /// - `Released` → `mouseup`, then `click`, then `dblclick`
    ///   when `click_count == 2` (Chrome's behaviour for the
    ///   second press/release: a third rapid click is `click`
    ///   with `detail` 3 and fires NO second `dblclick` — M67
    ///   found the old `>= 2` rule double-firing it), all on
    ///   the target.
    /// `button` is the CDP button index (0 left, 1 middle, 2
    /// right); `buttons` is the CDP bitmask as-is (Playwright
    /// already sends the post-state mask); `detail` is
    /// `click_count` for press/release, 0 for move. Events are
    /// dispatched as trusted-looking host events with
    /// `bubbles: true, cancelable: true, composed: true` — but
    /// `isTrusted` is NEVER set: constructor-made and
    /// host-dispatched events are untrusted per spec, and the
    /// driver's hit-target interceptor ignores untrusted events
    /// without its marker (it returns `"done"`). A `mousedown`
    /// whose default was not prevented focuses the hit target
    /// when it is focusable (M126, HTML §6.6.4 — a user
    /// activating a click-focusable area runs the focusing
    /// steps with trigger `"click"`; a canceled mousedown
    /// prevents the focus, Pointer Events §"The `mousedown`
    /// event" note). No `mouseover` / `mouseenter` /
    /// `mouseout` / `mouseleave` / `PointerEvent` is dispatched
    /// (separate scope). Without a runtime the events fall back
    /// to the Rust-only plain-event dispatch (coordinates,
    /// button and `detail` have no observer there — the
    /// listeners still run) and no focus happens (the focus
    /// state lives in the JS runtime).
    pub fn dispatch_mouse_event(
        &mut self,
        kind: MouseEventKind,
        x: f64,
        y: f64,
        button: i32,
        buttons: i32,
        click_count: i32,
    ) {
        self.dispatch_mouse_event_in_frame(None, kind, x, y, button, buttons, click_count, 0);
    }

    /// M184: mouse dispatch with an optional child-frame
    /// context. `frame: Some(id)` = coordinates are frame-local
    /// (BiDi input.performActions on a child context);
    /// `None` = main-viewport coordinates (CDP), descending
    /// into a child frame when the hit target is its iframe
    /// element (translated to frame-local). Events dispatch in
    /// the owning frame's runtime; mousedown focus likewise.
    /// M264: set/clear a selector interaction flag on `target`
    /// + ancestors; returns the new chain. Marks styles dirty
    /// when the chain actually changed.
    fn set_interaction_chain(
        &mut self,
        old: Vec<NodeRef>,
        target: Option<&NodeRef>,
        flag: fn(&mut veyra_dom::Node) -> &mut bool,
    ) -> Vec<NodeRef> {
        let mut chain: Vec<NodeRef> = Vec::new();
        let mut cur = target.cloned();
        while let Some(n) = cur {
            if n.borrow().is_element() {
                chain.push(n.clone());
            }
            cur = veyra_dom::parent_node(&n);
        }
        let same = old.len() == chain.len()
            && old.iter().zip(&chain).all(|(a, b)| Rc::ptr_eq(a, b));
        if same {
            return old;
        }
        for n in &old {
            *flag(&mut n.borrow_mut()) = false;
        }
        for n in &chain {
            *flag(&mut n.borrow_mut()) = true;
        }
        self.mark_style_dirty();
        chain
    }

    pub fn dispatch_mouse_event_in_frame(
        &mut self,
        frame: Option<u64>,
        kind: MouseEventKind,
        x: f64,
        y: f64,
        button: i32,
        buttons: i32,
        click_count: i32,
        modifiers: u32,
    ) {
        self.force_layout();
        let (target, frame, x, y) = match self.hit_in_frame(frame, x, y) {
            Some(hit) => hit,
            None => {
                // M264: pointer left every element — :hover ends.
                let old_hover = std::mem::take(&mut self.hover_chain);
                self.hover_chain =
                    self.set_interaction_chain(old_hover, None, |n| &mut n.hover);
                return;
            }
        };
        let detail = match kind {
            MouseEventKind::Moved => 0,
            MouseEventKind::Pressed | MouseEventKind::Released => click_count.max(0),
        };
        let (movement_x, movement_y) = match self.last_mouse_pos {
            Some((lx, ly)) => (x - lx, y - ly),
            None => (0.0, 0.0),
        };
        self.last_mouse_pos = Some((x, y));
        // M264: :hover follows the hit target (+ ancestors) on
        // every mouse event; :active is set on press (before
        // mousedown handlers read style) and cleared after
        // release dispatch below.
        let old_hover = std::mem::take(&mut self.hover_chain);
        self.hover_chain = self.set_interaction_chain(old_hover, Some(&target), |n| &mut n.hover);
        if matches!(kind, MouseEventKind::Pressed) {
            let old_active = std::mem::take(&mut self.active_chain);
            self.active_chain =
                self.set_interaction_chain(old_active, Some(&target), |n| &mut n.active);
        }
        let init = MouseEventInit {
            bubbles: true,
            cancelable: true,
            composed: true,
            client_x: x,
            client_y: y,
            screen_x: x,
            screen_y: y,
            button,
            buttons: buttons.max(0) as u32,
            detail: detail as u32,
            modifiers,
            movement_x,
            movement_y,
        };
        let dispatch = |engine: &mut Self, event_type: &str| {
            let init = init.clone();
            match frame {
                Some(frame_id) => match engine.frame_runtime(frame_id) {
                    Some((_, runtime, _)) => {
                        runtime.borrow_mut().dispatch_mouse_event(&target, event_type, init)
                    }
                    None => true,
                },
                None => match engine.tab_js().runtime_mut() {
                    Some(mut runtime) => {
                        runtime.dispatch_mouse_event(&target, event_type, init)
                    }
                    None => {
                        veyra_dom::dispatch_event(
                            &target,
                            veyra_dom::Event::bubbling(event_type),
                        );
                        true
                    }
                },
            }
        };
        match kind {
            MouseEventKind::Moved => {
                dispatch(self, "mousemove");
            }
            MouseEventKind::Pressed => {
                let not_prevented = dispatch(self, "mousedown");
                // M126: focus the hit target on mousedown (HTML
                // §6.6.4 — a user activating a click-focusable
                // area runs the focusing steps with trigger
                // "click"; a canceled mousedown prevents the
                // focus). The dispatch returns false when the
                // event's default was prevented. `focus_node`
                // re-checks focusability/connectedness and
                // no-ops when already focused. No focus in the
                // Released arm — `el.click()` never focuses
                // (HTML §6.6.4 note).
                if not_prevented {
                    match frame {
                        Some(frame_id) => {
                            if let Some((_, runtime, _)) = self.frame_runtime(frame_id) {
                                runtime.borrow_mut().focus_node(&target);
                            }
                        }
                        None => {
                            if let Some(mut runtime) = self.tab_js().runtime_mut() {
                                runtime.focus_node(&target);
                            }
                        }
                    }
                }
            }
            MouseEventKind::Released => {
                dispatch(self, "mouseup");
                dispatch(self, "click");
                if click_count == 2 {
                    dispatch(self, "dblclick");
                }
                // M264: :active ends with the release.
                let old_active = std::mem::take(&mut self.active_chain);
                self.active_chain = self.set_interaction_chain(old_active, None, |n| &mut n.active);
            }
        }
        self.after_js();
    }

    /// Set the emulated touch state for `navigator.maxTouchPoints`
    /// (CDP `Emulation.setTouchEmulationEnabled`, M40 — the
    /// `set_color_scheme` pattern: engine-side field + forward to
    /// the live runtime). `enabled: false` → `0`;
    /// `enabled: true` → `max_touch_points.unwrap_or(1)`.
    /// The ACTIVE tab's version (M41); `set_touch_emulation_for`
    /// is the per-tab primary (the server arm passes the session
    /// target, so one page's emulation never leaks into another).
    pub fn set_touch_emulation(&mut self, enabled: bool, max_touch_points: Option<u32>) {
        let id = self.browser.active_tab().id;
        self.set_touch_emulation_for(id, enabled, max_touch_points);
    }

    /// Set the emulated touch state for one tab (M41): the count
    /// is stored in that tab's `TabJs` and forwarded to its live
    /// runtime, so it survives the tab's next navigation (via
    /// `setup_js_for`) without touching other tabs.
    pub fn set_touch_emulation_for(
        &mut self,
        tab_id: u64,
        enabled: bool,
        max_touch_points: Option<u32>,
    ) {
        let points = if enabled {
            max_touch_points.unwrap_or(1)
        } else {
            0
        };
        let tab = self.tab_js_for(tab_id);
        tab.max_touch_points = points;
        if let Some(mut runtime) = tab.runtime_mut() {
            runtime.set_max_touch_points(points);
        }
    }

    /// M215: set device pixel ratio for one tab (CDP
    /// deviceScaleFactor); forwarded to live runtime + paint.
    pub fn set_device_pixel_ratio_for(&mut self, tab_id: u64, dpr: f32) {
        let dpr = if dpr > 0.0 { dpr } else { 1.0 };
        let tab = self.tab_js_for(tab_id);
        tab.device_pixel_ratio = dpr;
        if let Some(mut runtime) = tab.runtime_mut() {
            runtime.set_device_pixel_ratio(dpr);
        }
        self.paint_engine.set_device_pixel_ratio(dpr);
    }
    pub fn set_device_pixel_ratio(&mut self, dpr: f32) {
        let id = self.browser.active_tab().id;
        self.set_device_pixel_ratio_for(id, dpr);
    }
    pub fn device_pixel_ratio(&self) -> f32 {
        self.js_runtimes.get(&self.browser.active_tab().id)
            .map(|t| t.device_pixel_ratio).unwrap_or(1.0)
    }

    /// Set the timezone override for `Date` (CDP
    /// `Emulation.setTimezoneOverride`, M147 — the
    /// `set_touch_emulation` pattern: engine-side field +
    /// forward to the live runtime). `Some(name)` overrides
    /// with that IANA zone, `None` clears back to system
    /// local time. The ACTIVE tab's version;
    /// `set_timezone_override_for` is the per-tab primary
    /// (the server arm passes the session target).
    pub fn set_timezone_override(&mut self, timezone: Option<String>) {
        let id = self.browser.active_tab().id;
        self.set_timezone_override_for(id, timezone);
    }

    /// Set the timezone override for one tab (M147): the zone
    /// NAME is stored in that tab's `TabJs` and forwarded to
    /// its live runtime, so it survives the tab's next
    /// navigation (via `setup_js_for`) without touching other
    /// tabs. The name is validated by the CDP arm before it
    /// reaches here; an unparsable name here clears the
    /// runtime override but keeps the stored name (the next
    /// rebuild retries the load).
    pub fn set_timezone_override_for(&mut self, tab_id: u64, timezone: Option<String>) {
        let tab = self.tab_js_for(tab_id);
        tab.timezone_override = timezone.clone();
        if let Some(mut runtime) = tab.runtime_mut() {
            runtime.set_timezone_override(timezone.as_deref());
        }
    }

    /// Dispatch a CDP touch event (M40 — the
    /// `Input.dispatchTouchEvent` path). The engine hit-tests
    /// each point and tracks the active touches itself:
    /// - `Start`: new points become active; one `touchstart`
    ///   per distinct hit target (`touches` = all active,
    ///   `targetTouches` = active on that target,
    ///   `changedTouches` = the new points for that target).
    ///   Whether the start was cancelled is recorded per touch.
    /// - `Move`: positions of known ids update (unknown ids are
    ///   ignored, never an error); one `touchmove` per distinct
    ///   hit target.
    /// - `End`: the listed points end (an empty list ends ALL
    ///   active — the shape the driver sends); one `touchend`
    ///   per distinct hit target, `touches` = the survivors.
    ///   When the last active touch lifts AND its start and end
    ///   were both uncancelled, the compatibility mouse sequence
    ///   runs once at that touch's last point (`mousemove` →
    ///   `mousedown` → `mouseup` → `click`, via the M37 path).
    /// - `Cancel`: like `End` but `touchcancel`, and it NEVER
    ///   triggers the compatibility mouse sequence.
    /// A point with no hit target is skipped entirely (never
    /// tracked, never dispatched — the mouse empty-point rule).
    /// Without a runtime the events fall back to the Rust-only
    /// plain-event dispatch (the touch lists have no observer
    /// there — the listeners still run; the fallback never
    /// reports a cancel, mirroring the mouse path).
    pub fn dispatch_touch_event(&mut self, kind: TouchEventKind, points: &[TouchPointInput]) {
        // One dispatch of a `TouchEvent` at `target`; returns
        // `false` when the event was cancelable and prevented
        // (the `dispatch_mouse_event` shape, one level thinner:
        // the init is built by the caller per target).
        fn dispatch(
            engine: &mut Engine,
            target: &NodeRef,
            event_type: &str,
            init: TouchEventInit,
        ) -> bool {
            match engine.tab_js().runtime_mut() {
                Some(mut runtime) => runtime.dispatch_touch_event(target, event_type, init),
                None => {
                    veyra_dom::dispatch_event(&target, veyra_dom::Event::bubbling(event_type));
                    true
                }
            }
        }

        // Group points by hit-target pointer, keeping the
        // target node alongside.
        fn group_by_target(
            items: Vec<(NodeRef, TouchPoint)>,
        ) -> Vec<(NodeRef, Vec<TouchPoint>)> {
            let mut groups: Vec<(NodeRef, Vec<TouchPoint>)> = Vec::new();
            for (target, point) in items {
                let key = Rc::as_ptr(&target) as usize;
                match groups
                    .iter_mut()
                    .find(|(t, _)| Rc::as_ptr(t) as usize == key)
                {
                    Some((_, list)) => list.push(point),
                    None => groups.push((target, vec![point])),
                }
            }
            groups
        }

        // The touch lists for one target's event: `touches` =
        // all active, `targetTouches` = active on this target.
        // Takes the ACTIVE tab's touches map as a parameter
        // (M41): the closure cannot borrow `engine` while the
        // dispatch closures need `&mut Engine`.
        let lists_for =
            |active_touches: &HashMap<i64, ActiveTouch>, target: &NodeRef| -> (Vec<TouchPoint>, Vec<TouchPoint>) {
                let key = Rc::as_ptr(target) as usize;
                let all: Vec<TouchPoint> = active_touches
                    .values()
                    .map(|a| a.point.clone())
                    .collect();
                let on_target: Vec<TouchPoint> = active_touches
                    .values()
                    .filter(|a| Rc::as_ptr(&a.target) as usize == key)
                    .map(|a| a.point.clone())
                    .collect();
                (all, on_target)
            };

        match kind {
            TouchEventKind::Start => {
                let mut fresh: Vec<(NodeRef, TouchPoint)> = Vec::new();
                for input in points {
                    let Some(target) = self.element_from_point(input.x, input.y) else {
                        continue;
                    };
                    let point = TouchPoint {
                        identifier: input.id,
                        target: Some(target.clone()),
                        client_x: input.x,
                        client_y: input.y,
                        page_x: input.x,
                        page_y: input.y,
                        screen_x: input.x,
                        screen_y: input.y,
                        radius_x: input.radius_x,
                        radius_y: input.radius_y,
                        rotation_angle: input.rotation_angle,
                        force: input.force,
                    };
                    // A re-start of an already-active id replaces
                    // the tracked touch (fresh start, fresh
                    // cancel state).
                    self.tab_js().active_touches.insert(
                        input.id,
                        ActiveTouch {
                            point: point.clone(),
                            target: target.clone(),
                            start_cancelled: false,
                        },
                    );
                    fresh.push((target, point));
                }
                for (target, changed) in group_by_target(fresh) {
                    let (touches, target_touches) =
                        lists_for(&self.tab_js().active_touches, &target);
                    let cancelled = !dispatch(
                        self,
                        &target,
                        "touchstart",
                        TouchEventInit {
                            touches,
                            target_touches,
                            changed_touches: changed.clone(),
                            bubbles: true,
                            cancelable: true,
                            composed: true,
                            ..Default::default()
                        },
                    );
                    for point in changed {
                        if let Some(active) =
                            self.tab_js().active_touches.get_mut(&point.identifier)
                        {
                            active.start_cancelled = cancelled;
                        }
                    }
                }
            }
            TouchEventKind::Move => {
                let mut moved: Vec<(NodeRef, TouchPoint)> = Vec::new();
                for input in points {
                    let Some(active) = self.tab_js().active_touches.get_mut(&input.id) else {
                        continue;
                    };
                    active.point.client_x = input.x;
                    active.point.client_y = input.y;
                    active.point.page_x = input.x;
                    active.point.page_y = input.y;
                    active.point.screen_x = input.x;
                    active.point.screen_y = input.y;
                    active.point.radius_x = input.radius_x;
                    active.point.radius_y = input.radius_y;
                    active.point.rotation_angle = input.rotation_angle;
                    active.point.force = input.force;
                    moved.push((active.target.clone(), active.point.clone()));
                }
                for (target, changed) in group_by_target(moved) {
                    let (touches, target_touches) =
                        lists_for(&self.tab_js().active_touches, &target);
                    dispatch(
                        self,
                        &target,
                        "touchmove",
                        TouchEventInit {
                            touches,
                            target_touches,
                            changed_touches: changed,
                            bubbles: true,
                            cancelable: true,
                            composed: true,
                            ..Default::default()
                        },
                    );
                }
            }
            TouchEventKind::End | TouchEventKind::Cancel => {
                let event_type = match kind {
                    TouchEventKind::End => "touchend",
                    _ => "touchcancel",
                };
                // Empty list ends every active touch (the driver
                // shape); otherwise only the listed, known ids.
                let ending_ids: Vec<i64> = if points.is_empty() {
                    self.tab_js().active_touches.keys().copied().collect()
                } else {
                    points
                        .iter()
                        .map(|p| p.id)
                        .filter(|id| self.tab_js().active_touches.contains_key(id))
                        .collect()
                };
                let mut ending: Vec<ActiveTouch> = Vec::new();
                for id in ending_ids {
                    if let Some(active) = self.tab_js().active_touches.remove(&id) {
                        ending.push(active);
                    }
                }
                // Deterministic order: the lowest identifier is
                // the "first" finger (Chrome generates the
                // compatibility mouse sequence from the first
                // touch), and an empty `touchEnd` would otherwise
                // leave the order to the `HashMap` iteration.
                ending.sort_by_key(|a| a.point.identifier);
                let mut end_cancelled: HashMap<i64, bool> = HashMap::new();
                let grouped: Vec<(NodeRef, TouchPoint)> = ending
                    .iter()
                    .map(|a| (a.target.clone(), a.point.clone()))
                    .collect();
                for (target, changed) in group_by_target(grouped) {
                    let (touches, target_touches) =
                        lists_for(&self.tab_js().active_touches, &target);
                    let cancelled = !dispatch(
                        self,
                        &target,
                        event_type,
                        TouchEventInit {
                            touches,
                            target_touches,
                            changed_touches: changed.clone(),
                            bubbles: true,
                            cancelable: true,
                            composed: true,
                            ..Default::default()
                        },
                    );
                    for point in changed {
                        end_cancelled.insert(point.identifier, cancelled);
                    }
                }
                // Compatibility mouse sequence (M40 §3.2): only
                // for `touchEnd`, only when the last active touch
                // has lifted, only once, at the first ending
                // touch whose start AND end were both
                // uncancelled. `touchCancel` never triggers it.
                if kind == TouchEventKind::End && self.tab_js().active_touches.is_empty() {
                    if let Some(active) = ending.iter().find(|a| {
                        !a.start_cancelled
                            && !end_cancelled.get(&a.point.identifier).copied().unwrap_or(false)
                    }) {
                        let (x, y) = (active.point.client_x, active.point.client_y);
                        self.dispatch_mouse_event(MouseEventKind::Moved, x, y, 0, 0, 0);
                        self.dispatch_mouse_event(MouseEventKind::Pressed, x, y, 0, 1, 1);
                        self.dispatch_mouse_event(MouseEventKind::Released, x, y, 0, 0, 1);
                    }
                }
            }
        }
        self.after_js();
    }

    /// Dispatch a CDP key event (M38 — the `dispatch_mouse_event`
    /// shape, one level thinner: the whole sequence lives in
    /// `BoaRuntime::dispatch_key_event`; the engine only routes
    /// and polls `after_js()`). Without a runtime this is a
    /// no-op (there is no JS listener and no value model to
    /// edit).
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
        self.dispatch_key_event_in_frame(None, kind, key, code, text, vk_code, location, modifiers);
    }

    /// M184: key dispatch to a child frame (`Some`, BiDi
    /// context) or, for CDP (`None`), to the frame holding
    /// focus when the top document's active element is not an
    /// editable/focused element of its own.
    pub fn dispatch_key_event_in_frame(
        &mut self,
        frame: Option<u64>,
        kind: KeyEventKind,
        key: &str,
        code: &str,
        text: &str,
        vk_code: i32,
        location: i32,
        modifiers: u32,
    ) {
        match frame.or_else(|| self.focused_frame()) {
            Some(frame_id) => {
                if let Some((_, runtime, _)) = self.frame_runtime(frame_id) {
                    runtime.borrow_mut().dispatch_key_event(kind, key, code, text, vk_code, location, modifiers);
                }
            }
            None => {
                if let Some(mut runtime) = self.tab_js().runtime_mut() {
                    runtime.dispatch_key_event(kind, key, code, text, vk_code, location, modifiers);
                }
            }
        }
        self.after_js();
    }

    /// M184: the child frame whose runtime holds a focused
    /// element while the top runtime's active element is
    /// absent/body/iframe — CDP keyboard routing.
    pub(crate) fn focused_frame(&mut self) -> Option<u64> {
        let top_active = self
            .tab_js()
            .runtime_ref()
            .and_then(|rt| rt.active_element_node());
        if let Some(node) = &top_active {
            let tag = match &node.borrow().kind {
                veyra_dom::NodeKind::Element(data) => data.tag.clone(),
                _ => String::new(),
            };
            if !matches!(tag.as_str(), "body" | "html" | "iframe" | "frame" | "") {
                return None;
            }
        }
        let tab_id = self.browser.active_tab().id;
        let registry = self.js_runtimes.get(&tab_id)?.frames.registry.clone();
        let frames: Vec<(u64, SharedRuntime)> = registry
            .borrow()
            .frames
            .iter()
            .map(|(id, e)| (*id, e.runtime.clone()))
            .collect();
        frames.into_iter().find_map(|(id, runtime)| {
            runtime
                .borrow()
                .active_element_node()
                .map(|_| id)
        })
    }

    /// Insert text at the caret of the focused editable element
    /// (M38 — CDP `Input.insertText`; the whole sequence lives
    /// in `BoaRuntime::insert_text`). Returns `false` when there
    /// is no editable target or `beforeinput` was prevented.
    /// Without a runtime this is a no-op returning `false`.
    pub fn insert_text(&mut self, text: &str) -> bool {
        self.insert_text_in_frame(None, text)
    }

    /// M184: insertText to a child frame / focused frame
    /// (the dispatch_key_event_in_frame routing).
    pub fn insert_text_in_frame(&mut self, frame: Option<u64>, text: &str) -> bool {
        let inserted = match frame.or_else(|| self.focused_frame()) {
            Some(frame_id) => match self.frame_runtime(frame_id) {
                Some((_, runtime, _)) => runtime.borrow_mut().insert_text(text),
                None => false,
            },
            None => match self.tab_js().runtime_mut() {
                Some(mut runtime) => runtime.insert_text(text),
                None => false,
            },
        };
        self.after_js();
        inserted
    }

    /// How many times the display list was actually rebuilt.
    pub fn paint_count(&self) -> usize {
        self.paint_engine.paint_count
    }

    pub fn layout_count(&self) -> u64 {
        self.layout_engine.layout_count
    }

    pub fn style_engine(&self) -> &StyleEngine {
        &self.style_engine
    }

    /// Computed styles for the active document, recomputed only when
    /// the document changed or the style engine is dirty.
    pub fn computed_styles(&mut self) -> &StyleMap {
        // M250: active tab's media override drives the pass.
        self.sync_active_media();
        // M264: :target fragment sync (initial load and any
        // navigation path that did not go through
        // apply_fragment_only).
        {
            let root = self
                .browser
                .active_tab()
                .document
                .as_ref()
                .map(|doc| doc.root.clone());
            let url = self.browser.active_tab().url.clone();
            if let Some(root) = root {
                if sync_document_fragment(&root, &url) {
                    self.mark_style_dirty();
                }
            }
        }
        let Some(doc) = self.browser.active_tab().document.as_ref() else {
            // No document: return an empty map stored in self.
            if self.style_map.is_none() {
                self.style_map = Some(StyleMap::default());
            }
            return self.style_map.as_ref().unwrap();
        };
        let ptr = Rc::as_ptr(&doc.root) as usize;
        let needs = self.style_map.is_none()
            || self.style_doc_ptr != ptr
            || self.style_engine.is_dirty();
        if needs {
            // Rebuild the engine's sheet list: UA first, then
            // author sheets in document order. An external sheet
            // takes its document position (M8): the fetched + parsed
            // sheet replaces the `External` entry in place, and a
            // sheet whose `media` does not apply (or that failed to
            // fetch) is skipped — the fetch error is recorded in
            // `resource_errors()`.
            let mut sheets: Vec<(Stylesheet, veyra_style::Origin)> =
                vec![(user_agent_stylesheet(), veyra_style::Origin::UserAgent)];
            // M219: external sheets actually used, for the
            // live style hook's synchronous recompute.
            let mut live_external: HashMap<String, Stylesheet> = HashMap::new();
            // M202: CSP style-src-elem (nonce/unsafe-inline)
            // + style-src-attr gate for this document.
            let doc_policy = self
                .js_runtimes
                .get(&self.browser.active_tab().id)
                .map(|t| t.policy.clone())
                .unwrap_or_default();
            self.style_engine
                .set_inline_style_attr_allowed(doc_policy.allows_inline_style_attr());
            for sheet in collect_author_stylesheets_ordered(doc) {
                match sheet {
                    AuthorSheet::Inline { sheet, nonce, node } => {
                        if doc_policy
                            .allows_inline_style_elem(nonce.as_deref())
                        {
                            // M213: @import-expanded inline
                            // sheet when load_subresources
                            // fetched its imports.
                            // M219: the expanded sheet is only
                            // valid for the exact source it was
                            // expanded from — a dynamic text
                            // update must not serve stale rules.
                            let sheet = match self.inline_expanded_sheets.get(&node) {
                                Some((fp, expanded))
                                    if *fp == sheet_fingerprint(&sheet) =>
                                {
                                    expanded.clone()
                                }
                                _ => sheet,
                            };
                            sheets.push((sheet, veyra_style::Origin::Author));
                        }
                    }
                    AuthorSheet::External(ext) => {
                        let vp = self.layout_engine.viewport;
                        let viewport = Viewport::new(vp.width, vp.height)
                            .with_color_scheme(self.color_scheme)
                            .with_reduced_motion(self.reduced_motion);
                        if !media_applies(&ext.media, &viewport) {
                            continue;
                        }
                        // M213: external sheets resolve against
                        // the document base URL (<base href>),
                        // matching collect_resources' fetch URL.
                        let resolved = doc
                            .url
                            .as_deref()
                            .map(|url| document_base_url(doc, url))
                            .and_then(|base| parse_url(&base).ok())
                            .and_then(|b| b.resolve(&ext.href).ok())
                            .map(|u| u.to_display())
                            .or_else(|| parse_url(&ext.href).ok().map(|u| u.to_display()));
                        if let Some(url) = resolved {
                            // M42: the memo is keyed by
                            // (context, URL).
                            let ctx = self.active_context_id();
                            if let Some(sheet) = self
                                .fetched_sheets
                                .get(&ctx)
                                .and_then(|m| m.get(&url))
                            {
                                live_external.insert(url.clone(), sheet.clone());
                                sheets.push((sheet.clone(), veyra_style::Origin::Author));
                            }
                        }
                    }
                    // M239: adopted constructed sheets.
                    AuthorSheet::Adopted(sheet) => {
                        sheets.push((sheet, veyra_style::Origin::Author));
                    }
                }
            }
            self.style_engine.set_stylesheets(sheets);
            // M47 Phase 2: drop everything that pins the OLD styles
            // BEFORE the new map is built — otherwise old + new
            // coexist through the whole `compute_map` build (the
            // transient double-buffering peak, ~+134 MB on Wikipedia
            // post-Phase 1). `StyleEngine::compute` drops its own
            // `cached` the same way (see `computed.rs`); the rest
            // lives here:
            //   - The old style map itself: already `None` on the
            //     navigation path (`mark_style_dirty`), but other
            //     recompute paths (viewport change, tab switch,
            //     `recompute_styles`) reach here with it set, so
            //     take it explicitly.
            //   - The JS style snapshot holds `Rc` clones of the
            //     same styles: clear the map (the `Rc` itself
            //     survives and is repopulated below; JS cannot run
            //     during the synchronous compute). No entry is
            //     created when the tab never ran JS (`get_mut`).
            //   - The layout tree's boxes hold `Rc<ComputedStyle>`:
            //     drop the tree; the next `layout()` rebuilds and
            //     bumps `layout_count`.
            //   - The paint cached list holds the old document's
            //     resolved runs: clear it (also removes the
            //     stale-list hazard of the tree-root-pointer cache
            //     key, since a rebuilt tree can reuse the old
            //     root's address).
            //   - The compositor layers are built from the display
            //     list, so they go stale too: schedule a rebuild.
            //     (`mark_style_dirty` already sets this on the
            //     navigation/mutation paths; the viewport-change
            //     and tab-switch paths reach here without it —
            //     `Browser::switch_to_tab` flips the active index
            //     with no invalidation at all.)
            // The engine is synchronous and single-threaded, and
            // every CDP/BiDi command runs to completion on the one
            // engine thread (`engine_thread_main` in
            // `veyra-devtools/src/actor.rs`) before the next is
            // dequeued, so no reader can observe the dropped state
            // mid-compute. `fallback_tree` is a separate field with
            // a `None` root and is never touched.
            self.style_map = None;
            self.style_doc_ptr = 0;
            {
                let tab_id = self.browser.active_tab().id;
                if let Some(tab) = self.js_runtimes.get_mut(&tab_id) {
                    tab.style_snapshot.borrow_mut().clear();
                }
            }
            self.layout_engine.drop_tree();
            self.paint_engine.clear_cache();
            self.compositor_dirty = true;
            let map = self.style_engine.compute(doc);
            // M37: populate the style snapshot the JS style hook
            // reads. `Rc::clone` per entry — the map values are
            // the SAME `Rc<ComputedStyle>` the style map owns, so
            // the snapshot costs one pointer per element, not a
            // copy of the ~72-entry map. The snapshot lives in
            // the ACTIVE tab's `TabJs` (M41) — clone its Rc
            // first, the map is the tab's.
            // M219: publish live-style state for the hook.
            {
                let live_fp = style_elements_fingerprint(&doc.root);
                let live_quirks = doc.quirks_mode;
                let live = self.tab_js().style_live.clone();
                live.fingerprint.set(live_fp);
                live.root_ptr.set(ptr);
                *live.external.borrow_mut() = live_external;
                *live.expanded.borrow_mut() = self.inline_expanded_sheets.clone();
                live.quirks.set(live_quirks);
                live.viewport.set((
                    self.layout_engine.viewport.width,
                    self.layout_engine.viewport.height,
                ));
                live.scheme.set(self.color_scheme);
                live.motion.set(self.reduced_motion);
                // M260: generation keys are per-runtime; a
                // fresh engine pass (navigation) must not
                // serve the previous document's cached map.
                *live.cache.borrow_mut() = None;
                *live.engine.borrow_mut() = StyleEngine::new();
                *live.last_sheets.borrow_mut() = None;
                *live.last_layout.borrow_mut() = None;
            }
            let style_snapshot = self.tab_js().style_snapshot.clone();
            *style_snapshot.borrow_mut() = map
                .entries
                .iter()
                .map(|(node, style)| (Rc::as_ptr(node) as usize, Rc::clone(style)))
                .collect();
            self.style_map = Some(map);
            self.style_doc_ptr = ptr;
        }
        self.style_map.as_ref().unwrap()
    }

    pub fn computed_style_for(&mut self, node: &NodeRef) -> Option<ComputedStyle> {
        self.computed_styles().get(node).cloned()
    }

    /// `<link rel="stylesheet">` elements in the active document.
    /// Recorded only — never fetched (no networking in M2).
    pub fn external_stylesheets(&self) -> Vec<ExternalStylesheet> {
        match self.browser.active_tab().document.as_ref() {
            Some(doc) => collect_author_stylesheets(doc).1,
            None => Vec::new(),
        }
    }

    /// Parse a stylesheet without touching engine state.
    pub fn parse_stylesheet(&self, css: &str) -> Stylesheet {
        Stylesheet::parse(css)
    }

    pub fn info() -> EngineInfo {
        EngineInfo {
            browser_name: BROWSER_NAME,
            engine_name: ENGINE_NAME,
            version: env!("CARGO_PKG_VERSION"),
            branding: BRANDING,
            tagline: TAGLINE,
        }
    }

    pub fn version() -> &'static str {
        env!("CARGO_PKG_VERSION")
    }

    /// Install / clear the M44 navigation-milestone sink.
    /// Actor-owned lifecycle: the actor sets it before
    /// `navigate_with_loader` and clears it the moment that
    /// call returns (both the Ok and the Err path), so a
    /// milestone can never leak into a later navigation.
    pub fn set_navigation_hook(&mut self, hook: Option<NavigationHook>) {
        self.navigation_hook = hook;
    }

    /// Install / clear the M50 interception hook. Same
    /// actor-owned lifecycle as `set_navigation_hook`.
    pub fn set_interception_hook(&mut self, hook: Option<InterceptionHook>) {
        self.interception_hook = hook;
    }

    /// Whether request interception is armed for the current
    /// navigation (a hook is installed). The loader and the
    /// preload check this, not the hook itself.
    pub fn interception_enabled(&self) -> bool {
        self.interception_hook.is_some()
    }

    /// Set / clear `Network.setCacheDisabled` for one tab (M50).
    /// The flag is read by `navigate_network` and
    /// `fetch_many_logged` on the active tab; it is NOT a
    /// per-context setting (two tabs in one context may differ).
    /// M270: set the profile dir — enables SW + cache disk
    /// persistence for the default context (automation
    /// contexts stay clean unless explicitly enabled).
    pub fn set_profile_dir(&mut self, dir: std::path::PathBuf) {
        self.sw_store.borrow_mut().set_profile_dir(dir);
    }

    /// M270: per-context SW disk persistence toggle.
    pub fn set_sw_disk_enabled(&mut self, context: &str, enabled: bool) {
        self.sw_store.borrow_mut().set_disk_enabled(context, enabled);
    }

    pub fn sw_store(&self) -> Rc<RefCell<SwStore>> {
        self.sw_store.clone()
    }

    pub fn set_cache_disabled_for_tab(&mut self, target_id: u64, disabled: bool) {
        if disabled {
            self.cache_disabled_tabs.insert(target_id);
        } else {
            self.cache_disabled_tabs.remove(&target_id);
        }
    }

    /// Whether the active tab's HTTP cache is disabled (M50).
    fn active_tab_cache_disabled(&self) -> bool {
        self.cache_disabled_tabs
            .contains(&self.browser.active_tab().id)
    }

    /// Read-only view of one tab's cache flag (M62: the BiDi
    /// `network.setCacheBehavior` Gate 0 test asserts the flag
    /// flips; there was no read path before — this adds one,
    /// no behaviour change).
    /// M271: BiDi browsingContext.setBypassCSP per tab.
    pub fn set_bypass_csp_for_tab(&mut self, target_id: u64, bypass: bool) {
        if bypass {
            self.bypass_csp_tabs.insert(target_id);
        } else {
            self.bypass_csp_tabs.remove(&target_id);
        }
    }
    pub fn is_bypass_csp_for_tab(&self, target_id: u64) -> bool {
        self.bypass_csp_tabs.contains(&target_id)
    }

    pub fn is_cache_disabled_for_tab(&self, target_id: u64) -> bool {
        self.cache_disabled_tabs.contains(&target_id)
    }

    /// M218: set offline emulation for one tab; forwards to
    /// live runtime (dispatches online/offline on change).
    pub fn set_offline_for_tab(&mut self, target_id: u64, offline: bool) {
        if offline { self.offline_tabs.insert(target_id); } else { self.offline_tabs.remove(&target_id); }
        // M250: re-apply so the runtime flag is the merged
        // CDP-or-BiDi effective value, never one clobbering
        // the other.
        self.apply_emulation_to_tab(target_id);
    }
    pub fn is_offline_for_tab(&self, target_id: u64) -> bool {
        if self.offline_tabs.contains(&target_id) {
            return true;
        }
        let ctx = self
            .browser
            .tabs()
            .iter()
            .find(|t| t.id == target_id)
            .map(|t| t.browser_context_id.clone())
            .unwrap_or_default();
        self.emulation.borrow().network.resolve(Some(target_id), &ctx) == Some(true)
    }

    /// Clear one tab's browser-context HTTP cache (M50:
    /// `Network.clearBrowserCache`). Cookies are untouched.
    /// Unknown tab → no-op (the caller already validated the
    /// target; an engine-level no-op is the honest fallback).
    pub fn clear_cache_for_tab(&mut self, target_id: u64) {
        if let Some(tab) = self.browser.tabs().iter().find(|t| t.id == target_id) {
            let ctx = tab.browser_context_id.clone();
            self.http_client.borrow_mut().clear_cache_for_context(&ctx);
        }
    }

    /// Fire one milestone into the installed hook, if any.
    /// Synchronous, no-op without a hook.
    fn fire_milestone(&mut self, milestone: NavigationMilestone) {
        if let Some(hook) = self.navigation_hook.as_mut() {
            hook(milestone);
        }
    }

    /// Fire the M98 commit milestone for the active tab's
    /// current document. The caller passes the FINAL url
    /// (post-redirect). Called from `load_html_impl` (top,
    /// before parse) and from the non-network `navigate()`
    /// path after `browser.navigate` succeeds, before
    /// `setup_js_for` (which precedes DCL).
    fn fire_navigation_committed(&mut self, url: &str) {
        let loader_id = self.current_loader_id().to_string();
        self.fire_milestone(NavigationMilestone::Committed {
            loader_id,
            url: url.to_string(),
        });
    }

    /// Fire the M44 early-DCL milestone for the active tab's
    /// current document (its FINAL url — set by
    /// `browser.load_html_in_active` / `browser.navigate`
    /// before this is called). Called from `load_html` and
    /// from the non-network `navigate()` path, after
    /// `setup_js_for`, before `load_subresources`.
    fn fire_dom_content_loaded(&mut self) {
        let url = self
            .browser
            .active_tab()
            .document
            .as_ref()
            .and_then(|d| d.url.clone())
            .unwrap_or_else(|| "about:blank".to_string());
        let loader_id = self.current_loader_id().to_string();
        self.fire_milestone(NavigationMilestone::DomContentLoaded { loader_id, url });
        // M80: the document is parsed and the runtime exists
        // (both call sites run after `setup_js_for`) — the
        // document is now `"interactive"`.
        self.set_ready_state_for_active_tab(ReadyState::Interactive);
    }

    /// M80: drive `document.readyState` on the active tab's
    /// runtime. No-op when the tab has no runtime yet (fresh
    /// tab, or a failed navigation that never built one) —
    /// the state lives in the runtime, and a fresh runtime
    /// starts at `Loading` by construction.
    fn set_ready_state_for_active_tab(&mut self, state: ReadyState) {
        let tab_id = self.browser.active_tab().id;
        if let Some(tab) = self.js_runtimes.get_mut(&tab_id) {
            if let Some(mut rt) = tab.runtime_mut() {
                rt.set_ready_state(state);
                // M110: `readystatechange` fires on the Complete
                // flip, right after the state lands, so the
                // handler reads the NEW value. The Interactive
                // flip does NOT dispatch here: it happens at
                // step 3, before any page script could register
                // a handler, so an in-flip dispatch would fire
                // into an empty room (the same ordering trap as
                // DCL — and the plan's §4.1 gate asserts BOTH
                // flips are observable). The Interactive
                // notification is deferred to the post-`run_scripts`
                // site instead (`dispatch_js_readystatechange`,
                // called just before the deferred DCL dispatch),
                // so the page observes `readystatechange`
                // (interactive) → DCL → `readystatechange`
                // (complete) → `load` in spec order. This is the
                // only place readyState changes, so both flips
                // are covered and no call site can forget one.
                if state == ReadyState::Complete {
                    rt.dispatch_readystatechange();
                }
            }
        }
    }

    /// M110: deferred `readystatechange` notification for the
    /// Interactive flip (see `set_ready_state_for_active_tab`).
    /// No-op when the tab has no runtime yet.
    fn dispatch_js_readystatechange(&mut self) {
        let tab_id = self.browser.active_tab().id;
        if let Some(tab) = self.js_runtimes.get_mut(&tab_id) {
            if let Some(mut rt) = tab.runtime_mut() {
                rt.dispatch_readystatechange();
            }
        }
    }

    /// M110: deferred JS `DOMContentLoaded` dispatch for the
    /// active tab — after `run_scripts()`, never at the step-3
    /// protocol DCL (no page listener is registered yet there).
    /// No-op when the tab has no runtime yet.
    fn dispatch_js_dom_content_loaded(&mut self) {
        let tab_id = self.browser.active_tab().id;
        if let Some(tab) = self.js_runtimes.get_mut(&tab_id) {
            if let Some(mut rt) = tab.runtime_mut() {
                rt.dispatch_dom_content_loaded();
            }
        }
    }

    /// M110: JS `load` dispatch for the active tab — after the
    /// readyState flip to Complete. No-op when the tab has no
    /// runtime yet.
    fn dispatch_js_load(&mut self) {
        let tab_id = self.browser.active_tab().id;
        if let Some(tab) = self.js_runtimes.get_mut(&tab_id) {
            if let Some(mut rt) = tab.runtime_mut() {
                rt.dispatch_load();
            }
            // M119: deliver the engine-driven `load` into each
            // live sandbox realm AFTER the main dispatch — the
            // sandbox's own window `load` listeners and
            // `window.onload` fire against the sandbox global.
            // The delivery is one-way (no drain entry: the main
            // `load` already ran) and a sandbox `onload` set
            // AFTER the load never retro-fires. Order across
            // realms is `HashMap` order — the realms are
            // independent, so no cross-realm order is
            // observable.
            for mut srt in tab.sandbox_runtimes.values().map(|rc| rc.borrow_mut()) {
                srt.dispatch_load_in_sandbox();
            }
        }
    }

    /// Navigate the active tab. Local schemes behave as in
    /// Milestone 1; `http(s)` — including search queries, which
    /// resolve to a search-engine `https` URL — goes through the
    /// network path (`navigate_network`).
    /// Navigate with a caller-minted loader id (M39): the
    /// DevTools actor mints the id BEFORE the fetch, so the
    /// document request's requestId and the `loaderId` in every
    /// Network event of this navigation are known up front.
    pub fn navigate_with_loader(
        &mut self,
        input: &str,
        loader_id: String,
    ) -> Result<String, NavigationError> {
        self.pending_loader_id = Some(loader_id);
        self.navigate(input)
    }

    /// Drain the pending CDP Network events (M39): the DevTools
    /// actor broadcasts them after each engine call that can
    /// fetch. The ACTIVE tab's version (M41);
    /// `take_network_events_for` is the per-tab primary.
    pub fn take_network_events(&mut self) -> Vec<NetworkEvent> {
        let id = self.browser.active_tab().id;
        self.take_network_events_for(id)
    }

    /// Drain one tab's pending CDP Network events (M41). A tab
    /// with no entry has no events — no entry is created here.
    pub fn take_network_events_for(&mut self, tab_id: u64) -> Vec<NetworkEvent> {
        match self.js_runtimes.get_mut(&tab_id) {
            Some(tab) => tab.network_log.take_pending_events(),
            None => Vec::new(),
        }
    }

    /// Body lookup for CDP `Network.getResponseBody` (M39):
    /// `(body, base64Encoded)` — `base64Encoded` is `true`
    /// when the body is not valid UTF-8. Errors: `"unknown
    /// request id"` / `"body not retained"`. The ACTIVE tab's
    /// version (M41); `get_response_body_for` is the per-tab
    /// primary.
    pub fn get_response_body(&self, request_id: &str) -> Result<(String, bool), String> {
        let id = self.browser.active_tab().id;
        self.get_response_body_for(id, request_id)
    }

    /// Body lookup for one tab's network log (M41). A tab with
    /// no entry has no bodies — `"unknown request id"`.
    /// M147: text bodies decode per the record's `Content-Type`
    /// (the record keeps the response headers); non-text
    /// bodies keep the base64 form.
    pub fn get_response_body_for(
        &self,
        tab_id: u64,
        request_id: &str,
    ) -> Result<(String, bool), String> {
        let log = match self.js_runtimes.get(&tab_id) {
            Some(tab) => &tab.network_log,
            None => return Err("unknown request id".to_string()),
        };
        match log.get_response_body_decoded(request_id) {
            Ok((text, base64)) => Ok((text, base64)),
            Err(ResponseBodyError::UnknownRequest) => Err("unknown request id".to_string()),
            Err(ResponseBodyError::NotRetained) => Err("body not retained".to_string()),
        }
    }

    /// Request-body lookup for one tab's network log (M65): the
    /// mirror of `get_response_body_for`, for `network.getData`
    /// with `dataType: "request"`. A known request always yields
    /// bytes — a GET's body is empty (`""`), never an error — so
    /// there is no `NotRetained` branch: the body is capped at
    /// entry (client `max_body_bytes`), never evicted from the
    /// store. Errors: `"unknown request id"` only.
    pub fn get_request_body(&self, request_id: &str) -> Result<(String, bool), String> {
        let id = self.browser.active_tab().id;
        self.get_request_body_for(id, request_id)
    }

    /// Request-body lookup for one tab (M65). A tab with no
    /// entry has no bodies — `"unknown request id"`.
    pub fn get_request_body_for(
        &self,
        tab_id: u64,
        request_id: &str,
    ) -> Result<(String, bool), String> {
        let log = match self.js_runtimes.get(&tab_id) {
            Some(tab) => &tab.network_log,
            None => return Err("unknown request id".to_string()),
        };
        match log.get_request_body(request_id) {
            Ok((body, base64)) => Ok((
                if base64 {
                    encode_base64(&body)
                } else {
                    // M147: stays lossy — the retained record
                    // keeps the RESPONSE headers, not the
                    // request content-type, so there is no
                    // charset to decode a request body with.
                    String::from_utf8_lossy(&body).into_owned()
                },
                base64,
            )),
            Err(ResponseBodyError::UnknownRequest) => Err("unknown request id".to_string()),
            Err(ResponseBodyError::NotRetained) => Err("body not retained".to_string()),
        }
    }

    /// Begin a navigation (M39): take the actor-supplied loader
    /// id when present, else mint one, and empty the network
    /// log — a new document starts with no records, no pending
    /// events, and an empty body store.
    ///
    /// M41: the id + the empty log are written into the ACTIVE
    /// tab's entry WITHOUT creating a runtime (a fresh empty
    /// entry when none exists — `setup_js_for` preserves both
    /// when it builds the runtime for the new document).
    ///
    /// M44: fires `NavigationMilestone::Started` at the end
    /// (the loader id is assigned by then) with the REQUESTED
    /// url — pre-redirect, Chrome-faithful.
    fn begin_navigation(&mut self, requested_url: &str) {
        let loader_id = self
            .pending_loader_id
            .take()
            .unwrap_or_else(mint_loader_id);
        let tab_id = self.browser.active_tab().id;
        match self.js_runtimes.get_mut(&tab_id) {
            Some(tab) => {
                tab.current_loader_id = loader_id.clone();
                tab.network_log.clear();
            }
            None => {
                let mut tab = TabJs::new_empty();
                tab.current_loader_id = loader_id.clone();
                self.js_runtimes.insert(tab_id, tab);
            }
        }
        self.fire_milestone(NavigationMilestone::Started {
            loader_id,
            url: requested_url.to_string(),
        });
    }

    pub fn navigate(&mut self, input: &str) -> Result<String, NavigationError> {
        if let Ok(url) = veyra_core::resolve_input(input, &self.browser.config) {
            if matches!(url.scheme.as_str(), "http" | "https") {
                return self.navigate_network(input);
            }
        }
        self.begin_navigation(input);
        // M181: park the outgoing document (push semantics).
        // Only for schemes `browser.navigate` will accept —
        // a failed navigation must not fire pagehide or park.
        {
            let tab_id = self.browser.active_tab().id;
            let acceptable = veyra_core::resolve_input(input, &self.browser.config)
                .is_ok_and(|u| {
                    matches!(
                        (u.scheme.as_str(), u.path.as_str()),
                        ("about", "blank") | ("veyra", "home")
                    ) || u.scheme == "data"
                });
            if acceptable {
                if let Some(index) = self.browser.active_tab().history.current_index() {
                    self.park_current_document(tab_id, index, true);
                }
            }
        }
        let result = self.browser.navigate(input);
        if result.is_ok() {
            // M98: the commit — `browser.navigate` succeeded,
            // so the new document will load; the active tab's
            // url is the final one. Before `setup_js_for`
            // (which precedes DCL), mirroring `load_html_impl`.
            let url = self.browser.active_tab().url.clone();
            self.fire_navigation_committed(&url);
            self.mark_style_dirty();
            // `setup_js_for` replaces the tab's entry with a
            // fresh one (fresh DOM registry, geometry map, style
            // snapshot, runtime) while preserving the loader id
            // `begin_navigation` just set.
            self.setup_js_for(self.browser.active_tab().id);
            // M44: early DCL, same point as `load_html`.
            self.fire_dom_content_loaded();
            // Subresources (M8) before scripts: external
            // stylesheets and script sources must be fetched before
            // `run_scripts` collects the queue.
            self.load_subresources();
            // Scripts run automatically when enabled (plan §Engine);
            // without the `js` feature, or when disabled, this is a
            // no-op and the DOM stays exactly as parsed.
            let _outcome = self.run_scripts();
            // M110: deferred JS `DOMContentLoaded` — AFTER
            // `run_scripts()` (page listeners register at step
            // 5; a step-3 dispatch would fire into an empty
            // room). The Interactive `readystatechange`
            // notification is deferred here too, ahead of DCL
            // (see `set_ready_state_for_active_tab`). Then the
            // Complete flip (which fires `readystatechange`)
            // and the JS `load` dispatch.
            self.dispatch_js_readystatechange();
            self.dispatch_js_dom_content_loaded();
            // M80: the local-scheme load finished (this path
            // does not go through `load_html_impl`).
            self.set_ready_state_for_active_tab(ReadyState::Complete);
            self.dispatch_js_load();
            // M181: fresh-load pageshow (see load_html_impl).
            let tab_id = self.browser.active_tab().id;
            self.dispatch_pageshow(tab_id, false);
        }
        result
    }

    /// The engine's HTTP client (for shells and tests). Shared
    /// with the resource loader and the `fetch()` hook: swapping
    /// it with `set_http_client` swaps it for all three at once.
    /// Returns a `RefMut` so existing call sites keep working
    /// via `DerefMut`.
    pub fn http_client(&mut self) -> RefMut<'_, Box<dyn HttpClient>> {
        self.http_client.borrow_mut()
    }

    /// Replace the engine's HTTP client (for tests and shells that
    /// need a counting / stub client, e.g. to prove a resource is
    /// never fetched). Swaps the inner client, not the `Rc`: the
    /// resource loader shares this `Rc`, so it sees the
    /// replacement too.
    pub fn set_http_client(&mut self, client: Box<dyn HttpClient>) {
        *self.http_client.borrow_mut() = client;
        // M208: forked per-context loaders hold the OLD client;
        // drop them so the next use re-forks the replacement.
        self.resource_loaders.borrow_mut().clear();
    }

    /// HTTP status of the last network navigation, if any.
    pub fn last_http_status(&self) -> Option<u16> {
        self.last_http_status
    }

    /// M72: per-phase timings of the last successful network
    /// navigation, if any. `None` before the first one.
    pub fn navigation_timings(&self) -> Option<NavigationTimings> {
        self.last_navigation_timings
    }

    /// M72: arm the phase accumulator for a network navigation.
    /// Only the network-gated `navigate_network_impl` calls it.
    #[cfg(feature = "network")]
    fn nav_timing_begin(&mut self) {
        self.nav_timing_accum = Some(NavigationTimings::default());
    }

    /// M72: add a phase duration to the armed accumulator; a
    /// no-op when no navigation is being timed (traversals and
    /// local-scheme loads run the same `load_html_impl` /
    /// `load_subresources` code unarmed).
    fn nav_timing_record(&mut self, phase: NavPhase, dur: Duration) {
        let Some(acc) = self.nav_timing_accum.as_mut() else {
            return;
        };
        match phase {
            NavPhase::DocumentFetch => acc.document_fetch = dur,
            NavPhase::Parse => acc.parse = dur,
            NavPhase::SetupJs => acc.setup_js = dur,
            NavPhase::Style => acc.style = dur,
            NavPhase::SubresourceBatch1 => acc.subresource_batch1 = dur,
            NavPhase::PreloadJoin => acc.preload_join = dur,
            NavPhase::SubresourceBatch2 => acc.subresource_batch2 = dur,
            NavPhase::ImagesTotal => acc.images_total = dur,
            NavPhase::Js => acc.js = dur,
        }
    }

    /// M72: close the accumulator with the navigation's total
    /// wall time and publish it as the last navigation's
    /// timings. Only the success path calls this; a failed
    /// navigation leaves the previous reading in place.
    /// Only the network-gated `navigate_network_impl` calls it.
    #[cfg(feature = "network")]
    fn nav_timing_finish(&mut self, total: Duration) {
        if let Some(mut acc) = self.nav_timing_accum.take() {
            acc.total = total;
            self.last_navigation_timings = Some(acc);
        }
    }

    /// Fetch `input` over `http(s)` and load the response as the
    /// active tab's document. Returns the page title. With the
    /// `network` feature off this is the honest M1 refusal
    /// (`NetworkNotImplemented`).
    ///
    /// M39: the fetch is `fetch_raw` — a 4xx/5xx status LOADS as
    /// the document (Chrome: a 404 is a page, not a navigation
    /// failure; the driver expects `loadingFinished` with the
    /// status, and `requestfailed` stays empty). Only a
    /// transport failure (DNS / connect / TLS / timeout) fails
    /// the navigation, recorded as `requestWillBeSent` +
    /// `loadingFailed` with the mapped `net::ERR_*` text. The
    /// document triplet is recorded AFTER `load_html` returns,
    /// prepended ahead of the subresource events — UNLESS a
    /// navigation hook is installed (M44): then it is recorded
    /// + fired LIVE before `load_html` (`DocumentNetwork`
    /// milestone; the body is re-stored afterwards, events are
    /// not re-emitted — see the success path below).
    #[cfg(feature = "network")]
    pub fn navigate_network(&mut self, input: &str) -> Result<String, NavigationError> {
        self.navigate_network_impl(input, true, "GET", None, None, None)
    }

    /// The no-push twin of `navigate_network` (M52): a
    /// stripped history entry is re-fetched and loaded with
    /// `replace_current`, never pushing — the forward stack
    /// and the index the caller already moved stay intact.
    #[cfg(feature = "network")]
    fn navigate_network_no_push(&mut self, input: &str) -> Result<String, NavigationError> {
        self.navigate_network_impl(input, false, "GET", None, None, None)
    }

    /// Fetch `input` over `http(s)` with an explicit method +
    /// body and load the response as the active tab's document
    /// (M66: the form-submission entry point — the drain in
    /// `after_js_for` calls this). GET is `navigate_network`
    /// with `("GET", None)`; a POST form submission passes the
    /// urlencoded body (content-type
    /// `application/x-www-form-urlencoded`, POST never touches
    /// the cache — both enforced by `fetch_raw_with_method`).
    #[cfg(feature = "network")]
    pub fn navigate_with_body(
        &mut self,
        input: &str,
        method: &str,
        body: Option<Vec<u8>>,
    ) -> Result<String, NavigationError> {
        let initiator = Some(self.browser.active_tab().url.clone());
        self.navigate_network_impl(input, true, method, body.as_deref(), None, initiator)
    }

    /// M195: `navigate_with_body` with an explicit POST
    /// content-type (multipart form submissions carry their
    /// boundary); `None` keeps the urlencoded default.
    #[cfg(feature = "network")]
    pub fn navigate_with_body_typed(
        &mut self,
        input: &str,
        method: &str,
        body: Option<Vec<u8>>,
        content_type: Option<&str>,
    ) -> Result<String, NavigationError> {
        let initiator = Some(self.browser.active_tab().url.clone());
        self.navigate_network_impl(input, true, method, body.as_deref(), content_type, initiator)
    }

    /// The replace twin of `navigate_with_body` (M174):
    /// `location.replace()` navigates with REPLACEMENT — the
    /// current history entry is replaced, never pushed (length
    /// unchanged, forward stack intact), via
    /// `navigate_network_impl` with `push: false`.
    #[cfg(feature = "network")]
    pub fn navigate_with_body_replace(
        &mut self,
        input: &str,
        method: &str,
        body: Option<Vec<u8>>,
    ) -> Result<String, NavigationError> {
        let initiator = Some(self.browser.active_tab().url.clone());
        self.navigate_network_impl(input, false, method, body.as_deref(), None, initiator)
    }

    /// M68: re-issue the navigation's request with an
    /// `Authorization` header — the SAME method + body (a form
    /// POST keeps its method, body and urlencoded
    /// content-type; this fixes the §2.3 GET-only retry bug
    /// for the Basic path too), the SAME URL, under the SAME
    /// loader id. `cache_disabled` is honored through
    /// `fetch_raw_with_method_no_cache` so the retried 200 is
    /// not cached on a cache-disabled tab (a 401 is never
    /// cached, so the retry always hits the network).
    #[cfg(feature = "network")]
    fn retry_navigation_with_auth(
        &mut self,
        url: &str,
        method: &str,
        body: Option<&[u8]>,
        content_type: Option<&str>,
        cache_disabled: bool,
        auth: String,
        initiator: Option<String>,
    ) -> Result<HttpResponse, NetError> {
        let ctx = self.active_context_id();
        let mut headers = vec![("authorization".to_string(), auth)];
        if method.eq_ignore_ascii_case("post") {
            // The form POST's content-type (the same header the
            // original navigation sent — M66 request-phase
            // branch); without it the server sees a body with
            // no content-type.
            headers.push((
                "content-type".to_string(),
                content_type
                    .unwrap_or("application/x-www-form-urlencoded")
                    .to_string(),
            ));
        }
        let mut fr = FetchRequest::new(ctx, url);
        fr.method = method.to_string();
        fr.headers = headers;
        fr.body = body.map(|b| b.to_vec());
        fr.use_cache = !cache_disabled;
        fr.req_ctx = RequestContext::new(initiator.clone(), RequestKind::TopNavigation)
            .with_top_level(initiator);
        self.http_client.borrow_mut().fetch_request(&fr)
    }

    #[cfg(feature = "network")]
    fn navigate_network_impl(
        &mut self,
        input: &str,
        push: bool,
        // M66: the navigation's method + body — `"GET"` +
        // `None` for a plain navigation, `"POST"` + the
        // urlencoded body for a form submission.
        method: &str,
        body: Option<&[u8]>,
        // M195: explicit POST content-type (multipart);
        // `None` = the urlencoded form default.
        content_type: Option<&str>,
        // M201: page-initiated navigation initiator (link/form/
        // location); `None` = browser/automation navigation.
        initiator: Option<String>,
    ) -> Result<String, NavigationError> {
        // M66: upper-cased once, here — the hook queries, the
        // fetch, and the network record all read this one.
        let method = method.to_ascii_uppercase();
        let method = method.as_str();
        // M72: arm the phase timer; `total` spans entry to the
        // successful return (see `nav_timing_finish`).
        let nav_t0 = Instant::now();
        self.nav_timing_begin();
        self.begin_navigation(input);
        let url = veyra_core::resolve_input(input, &self.browser.config)?;
        if !matches!(url.scheme.as_str(), "http" | "https") {
            return Err(NavigationError::UnsupportedScheme(url.scheme.clone()));
        }
        // M218: offline emulation — navigation fails honestly.
        if self.is_offline_for_tab(self.browser.active_tab().id) {
            return Err(NavigationError::Network(
                "net::ERR_INTERNET_DISCONNECTED".to_string(),
            ));
        }
        // M100: the fragment never goes on the wire, so it is
        // carried AROUND the fetch and re-attached when minting
        // the document URL below.
        let requested_fragment = url.fragment.clone();
        let display = url.to_display();
        let loader_id = self.current_loader_id().to_string();
        let cache_disabled = self.active_tab_cache_disabled();
        // M202: element referrerpolicy override wins over
        // the document policy.
        let nav_referrer_policy = if initiator.is_some() {
            self.next_nav_referrer_policy.take().or_else(|| {
                self.js_runtimes
                    .get(&self.browser.active_tab().id)
                    .and_then(|tab| tab.policy.referrer_policy.clone())
            })
        } else {
            self.next_nav_referrer_policy = None;
            None
        };
        let intercepted = self.interception_hook.is_some();
        let live = self.navigation_hook.is_some();
        // M50: when interception is armed AND the navigation
        // hook is live, emit the document's `requestWillBeSent`
        // BEFORE the hook is consulted — the driver pairs the
        // pause that follows with this event, and the engine
        // cannot emit it while blocked in the hook, so the order
        // is load-bearing. Without a live hook nothing is drained
        // before `load_html` (which clears the log) anyway, so
        // the pre-load recording is skipped and
        // `record_document_ok` after `load_html` reproduces the
        // exact chain, started first.
        if intercepted && live {
            self.tab_js().network_log.record_request_started(
                &loader_id,
                &loader_id,
                &display,
                NetworkKind::Document,
                &display,
                // M66: a form POST navigation is a document
                // navigation with a method + body (the M65
                // comment it replaces said it was always GET).
                method,
                body.map(|b| b.len()).unwrap_or(0),
            );
            let events = self.tab_js().network_log.take_pending_events();
            self.fire_milestone(NavigationMilestone::DocumentNetwork { events });
        }
        // Scope the client borrow: the `RefMut` must be dropped
        // before the error paths below touch the tab state
        // (`tab_js()` borrows all of `self`, which conflicts
        // with the outstanding client borrow — the old code
        // reached the log through a disjoint FIELD access).
        // M72: document-fetch phase starts here.
        let fetch_t0 = Instant::now();
        // M270: SW navigation interception (GET only, not
        // when automation interception is armed).
        let sw_resp = if method == "GET" && !intercepted {
            let ctx = self
                .sw_store
                .borrow()
                .effective_context(&self.active_context_id());
            veyra_js::sw_intercept_fetch(&self.sw_store, &ctx, &display, "navigate")
        } else {
            None
        };
        let resp = if let Some(sw_result) = sw_resp {
            match sw_result {
                Ok(fr) => Ok(HttpResponse::synthetic(
                    &fr.final_url,
                    fr.status,
                    fr.headers,
                    fr.body,
                )),
                Err(e) => Err(NetError::Io(e)),
            }
        } else {
            // M42: the document fetch runs in the ACTIVE tab's
            // browser context (its jar + cache).
            let ctx = self.active_context_id();
            let mut client = self.http_client.borrow_mut();
            if intercepted {
                // M50: consult the hook; the engine thread BLOCKS
                // inside it until the server resolves the pause
                // (continue / fulfill / fail). The hook closure
                // knows its target tab; the query carries the
                // loader id as the Network request id.
                let query = InterceptQuery {
                    url: display.clone(),
                    method: method.to_string(),
                    headers: vec![],
                    resource_type: "Document".to_string(),
                    network_request_id: loader_id.clone(),
                    phase: InterceptPhase::Request,
                    response: None,
                    auth_challenges: vec![],
                };
                let hook = self
                    .interception_hook
                    .as_mut()
                    .expect("intercepted checked above");
                match hook(query) {
                    InterceptDecision::Continue {
                        url,
                        method: override_method,
                        headers,
                        post_data,
                    } => {
                        // M66: the navigation carries its OWN
                        // method + body (a form POST). A method
                        // override that disagrees with it, or a
                        // postData override, is refused honestly
                        // instead of silently fetched (the M50
                        // rule, generalized: for a GET navigation
                        // this is exactly the old refusal). The
                        // refusal is a fetch error: it flows into
                        // the `Err(e)` arm below, which records
                        // the failed attempt like any other.
                        let bad_method = override_method
                            .as_deref()
                            .is_some_and(|m| !m.eq_ignore_ascii_case(method));
                        if bad_method {
                            Err(NetError::Io(
                                "method override not supported".to_string(),
                            ))
                        } else if post_data.is_some() {
                            Err(NetError::Io(
                                "postData override not supported".to_string(),
                            ))
                        } else {
                            let fetch_url = url.unwrap_or_else(|| display.clone());
                            // A form POST's content-type is the
                            // default headers when the decision
                            // provides none (an interceptor that
                            // overrides the headers owns them).
                            let form_headers: Vec<(String, String)> =
                                if method == "POST" {
                                    vec![(
                                        "content-type".to_string(),
                                        content_type
                                            .unwrap_or("application/x-www-form-urlencoded")
                                            .to_string(),
                                    )]
                                } else {
                                    Vec::new()
                                };
                            let fetch_headers = headers.unwrap_or(form_headers);
                            let mut fr = FetchRequest::new(ctx.clone(), fetch_url);
                            fr.method = method.to_string();
                            fr.headers = merge_extra_headers(
                                &merge_extra_headers(
                                    &fetch_headers,
                                    &self.emulation.borrow().headers(
                                        Some(self.browser.active_tab().id),
                                        &ctx,
                                    ),
                                ),
                                &self.extra_headers_for(
                                    Some(self.browser.active_tab().id),
                                    &ctx,
                                ),
                            );
                            fr.body = body.map(|b| b.to_vec());
                            fr.use_cache = !cache_disabled;
                            fr.req_ctx = RequestContext::new(
                                initiator.clone(),
                                RequestKind::TopNavigation,
                            )
                            .with_top_level(initiator.clone());
                            fr.req_ctx.referrer_policy = nav_referrer_policy.clone();
                            client.fetch_request(&fr)
                        }
                    }
                    InterceptDecision::ContinueResponse { .. } => {
                        // A `ContinueResponse` at the request phase
                        // is a programming error: the dispatch layer
                        // rejects `continueResponse` there before it
                        // ever becomes a decision. Refuse honestly
                        // instead of silently continuing (same shape
                        // as the method-override refusal above).
                        Err(NetError::Io(
                            "continueResponse is only valid at the response phase"
                                .to_string(),
                        ))
                    }
                    InterceptDecision::ContinueWithAuth { .. } => {
                        // A `ContinueWithAuth` at the request phase
                        // is a programming error: the dispatch layer
                        // rejects `continueWithAuth` there before it
                        // ever becomes a decision. Refuse honestly
                        // instead of silently continuing.
                        Err(NetError::Io(
                            "continueWithAuth is only valid at the auth phase".to_string(),
                        ))
                    }
                    InterceptDecision::Fulfill {
                        status,
                        headers,
                        body,
                    } => {
                        // Synthetic response: the body is data —
                        // it still flows through the MIME gate
                        // below, so a fulfilled non-HTML body is
                        // refused exactly like a fetched one.
                        Ok(HttpResponse::synthetic(&display, status, headers, body))
                    }
                    InterceptDecision::Fail { error_reason } => {
                        Err(match error_reason.as_str() {
                            "Aborted" => NetError::Aborted,
                            other => NetError::Io(format!(
                                "request failed by interceptor: {other}"
                            )),
                        })
                    }
                }
            } else {
                let mut fr = FetchRequest::new(ctx.clone(), display.clone());
                fr.method = method.to_string();
                if method == "GET" {
                    // M270 freshness (El: every website always
                    // fresh): documents always revalidate.
                    fr.headers = vec![(
                        "cache-control".to_string(),
                        "no-cache".to_string(),
                    )];
                }
                if method != "GET" {
                    fr.headers = vec![(
                        "content-type".to_string(),
                        content_type
                            .unwrap_or("application/x-www-form-urlencoded")
                            .to_string(),
                    )];
                    fr.body = body.map(|b| b.to_vec());
                }
                fr.headers = merge_extra_headers(
                    &merge_extra_headers(
                        &fr.headers,
                        &self
                            .emulation
                            .borrow()
                            .headers(Some(self.browser.active_tab().id), &ctx),
                    ),
                    &self.extra_headers_for(Some(self.browser.active_tab().id), &ctx),
                );
                fr.use_cache = !cache_disabled;
                fr.req_ctx = RequestContext::new(
                    initiator.clone(),
                    RequestKind::TopNavigation,
                )
                .with_top_level(initiator.clone());
                fr.req_ctx.referrer_policy = nav_referrer_policy.clone();
                client.fetch_request(&fr)
            }
        };
        // M72: document-fetch phase (wire + intercept consults
        // + auth retry, all inside the block above).
        self.nav_timing_record(NavPhase::DocumentFetch, fetch_t0.elapsed());
        let mut resp = match resp {
            Ok(resp) => resp,
            Err(e) => {
                // No response was received: record the failed
                // attempt (the actor still drains + broadcasts
                // it) and fail the navigation honestly.
                if intercepted && live {
                    self.tab_js()
                        .network_log
                        .record_document_failed_rest(&display, &e, &loader_id, method, body);
                    let events = self.tab_js().network_log.take_pending_events();
                    self.fire_milestone(NavigationMilestone::DocumentNetwork { events });
                } else {
                    self.tab_js()
                        .network_log
                        .record_document_failed(&display, &e, &loader_id, &display, method, body);
                }
                return Err(match e {
                    NetError::HttpStatus(status) => NavigationError::HttpStatus(status),
                    other => NavigationError::Network(other.to_string()),
                });
            }
        };
        // M61: the response-phase consult — the pause gates
        // CONSUMPTION, not the wire (the response is already in
        // memory). Consulted for every response, including a
        // cached one and a request-phase `Fulfill` synthetic
        // (the synthetic IS a response); never for a fetch error
        // (the `Err(e)` arm above returned already). The
        // decision is applied to `resp` IN PLACE, so the record
        // below (`record_document_response` / `record_document_ok`)
        // and the MIME gate that follows both see the
        // POST-decision response — a `continueResponse`
        // content-type override can change the gate outcome.
        if intercepted {
            let query = InterceptQuery {
                url: resp.final_url.clone(),
                method: method.to_string(),
                headers: vec![],
                resource_type: "Document".to_string(),
                network_request_id: loader_id.clone(),
                phase: InterceptPhase::Response,
                response: Some(InterceptResponse {
                    status: resp.status,
                    headers: resp.headers.clone(),
                    from_cache: resp.from_cache,
                    version: resp.version.clone(),
                    redirect_count: resp.redirects.len() as u32,
                    body_len: resp.body.len(),
                }),
                auth_challenges: vec![],
            };
            let hook = self
                .interception_hook
                .as_mut()
                .expect("intercepted checked above");
            match hook(query) {
                // Plain continue: the request already went out,
                // so a re-target / re-head cannot apply. Only
                // the plain form can arrive here — the dispatch
                // layer rejects `continueRequest` at response
                // phase before it becomes a decision, and the
                // closed-channel default is plain — so any
                // override fields are ignored, not applied.
                InterceptDecision::Continue { .. } => {}
                InterceptDecision::ContinueResponse { status, headers } => {
                    if let Some(status) = status {
                        resp.status = status;
                    }
                    // Spec "update the response" step 9: the
                    // given headers REPLACE the response's header
                    // list entirely (absent = keep).
                    if let Some(headers) = headers {
                        resp.headers = headers;
                    }
                }
                InterceptDecision::Fulfill {
                    status,
                    headers,
                    body,
                } => {
                    // Full body replacement at response phase:
                    // the fulfilled body is data for the URL the
                    // fetch actually landed on, so `final_url`
                    // is kept (unlike the request-phase fulfill,
                    // which never fetched and uses `display`).
                    resp = HttpResponse {
                        status,
                        headers,
                        body,
                        final_url: resp.final_url.clone(),
                        from_cache: false,
                        version: "http/1.1".to_string(),
                        redirects: Vec::new(),
                    };
                }
                InterceptDecision::ContinueWithAuth { .. } => {
                    // A `ContinueWithAuth` at the response phase
                    // is a programming error: the dispatch layer
                    // rejects `continueWithAuth` there before it
                    // ever becomes a decision. Refuse honestly
                    // instead of silently continuing (same shape
                    // as the request-phase refusal).
                    return Err(NavigationError::Network(
                        "continueWithAuth is only valid at the auth phase".to_string(),
                    ));
                }
                InterceptDecision::Fail { error_reason } => {
                    let e = match error_reason.as_str() {
                        "Aborted" => NetError::Aborted,
                        other => NetError::Io(format!(
                            "request failed by interceptor: {other}"
                        )),
                    };
                    if live {
                        self.tab_js()
                            .network_log
                            .record_document_failed_rest(&display, &e, &loader_id, method, body);
                        let events = self.tab_js().network_log.take_pending_events();
                        self.fire_milestone(NavigationMilestone::DocumentNetwork { events });
                    } else {
                        self.tab_js()
                            .network_log
                            .record_document_failed(&display, &e, &loader_id, &display, method, body);
                    }
                    return Err(match e {
                        NetError::HttpStatus(status) => NavigationError::HttpStatus(status),
                        other => NavigationError::Network(other.to_string()),
                    });
                }
            }
        }
        // M68: the THIRD consult — the auth phase. Only when
        // the response is a 401 carrying at least one parseable
        // `WWW-Authenticate` challenge (all such headers are
        // parsed, in order). The decision is applied to the
        // FETCH, not to `resp` in place: `provideCredentials`
        // re-issues the SAME request with an `Authorization`
        // header — Digest first (computed here from the full
        // challenge params), Basic second — and the retried
        // response replaces `resp` wholesale; the record below
        // (and the MIME gate) then see the retried response,
        // under the SAME loader id. A Digest retry whose 401
        // answers `stale=true` with a fresh nonce gets ONE
        // bounded engine-internal re-retry (§3.4). Anything
        // else resumes with the 401. The consult runs once per
        // navigation, so a second 401 loads as a normal
        // document — a wrong password cannot loop. The engine
        // checks the challenges itself, it does not trust the
        // decision alone. A 401 is never cached (only 200s are
        // — client.rs `fetch_async`), so the retry always hits
        // the network with the header; the retried 200 is kept
        // out of the cache on a cache-disabled tab through
        // `fetch_raw_with_method_no_cache`.
        if intercepted && resp.status == 401 {
            let challenges: Vec<(String, String)> = resp
                .headers
                .iter()
                .filter(|(name, _)| name.eq_ignore_ascii_case("www-authenticate"))
                .flat_map(|(_, value)| parse_auth_challenges(value))
                .collect();
            if !challenges.is_empty() {
                let query = InterceptQuery {
                    url: resp.final_url.clone(),
                    method: method.to_string(),
                    headers: vec![],
                    resource_type: "Document".to_string(),
                    network_request_id: loader_id.clone(),
                    phase: InterceptPhase::Auth,
                    response: Some(InterceptResponse {
                        status: resp.status,
                        headers: resp.headers.clone(),
                        from_cache: resp.from_cache,
                        version: resp.version.clone(),
                        redirect_count: resp.redirects.len() as u32,
                        body_len: resp.body.len(),
                    }),
                    auth_challenges: challenges.clone(),
                };
                let hook = self
                    .interception_hook
                    .as_mut()
                    .expect("intercepted checked above");
                match hook(query) {
                    InterceptDecision::ContinueWithAuth {
                        credentials: Some((username, password)),
                    } => {
                        // M68: Digest first, Basic second (§3.2
                        // selection rule — the engine picks the
                        // scheme from the challenge, never the
                        // driver). The first USABLE Digest
                        // challenge wins (challenges arrive most
                        // preferred first, RFC 7616 §3.7); an
                        // unanswerable Digest (unknown algorithm,
                        // auth-int-only, userhash, bad charset)
                        // falls through to Basic, and a
                        // Digest-less / Basic-less challenge set
                        // resumes with the 401.
                        let uri = request_target(&url);
                        let digest = resp
                            .headers
                            .iter()
                            .filter(|(name, _)| {
                                name.eq_ignore_ascii_case("www-authenticate")
                            })
                            .flat_map(|(_, value)| parse_digest_challenges(value))
                            .collect::<Vec<_>>();
                        let mut used_nonce: Option<String> = None;
                        let mut auth: Option<String> = None;
                        for ch in &digest {
                            if let Some(h) = digest_auth_header(
                                ch,
                                &username,
                                &password,
                                method,
                                &uri,
                                &new_cnonce(),
                            ) {
                                used_nonce = Some(ch.nonce.clone());
                                auth = Some(h);
                                break;
                            }
                        }
                        if auth.is_none()
                            && challenges.iter().any(|(scheme, _)| {
                                scheme.eq_ignore_ascii_case("Basic")
                            })
                        {
                            auth = Some(basic_auth_header(&username, &password));
                        }
                        if let Some(auth) = auth {
                            // The retry re-issues the SAME
                            // request — the navigation's real
                            // method + body (M68 fixes the §2.3
                            // GET-only bug for Basic too) — under
                            // the SAME loader id; the retried
                            // response replaces `resp` wholesale.
                            let mut retried = self.retry_navigation_with_auth(
                                &display,
                                method,
                                body,
                                content_type,
                                cache_disabled,
                                auth,
                                initiator.clone(),
                            );
                            // M68 §3.4: bounded `stale=true`
                            // re-retry, Digest only,
                            // engine-internal (no second driver
                            // consult — Puppeteer answered once
                            // per request). Only when the retried
                            // 401 carries a Digest challenge with
                            // `stale=true` AND a nonce different
                            // from the one just used: one fresh
                            // Digest header against the NEW nonce,
                            // one more fetch. A second `stale=true`
                            // (or any other 401) loads as a normal
                            // document; a second 401 offering Basic
                            // instead never downgrades.
                            let stale_header = match (&retried, &used_nonce) {
                                (Ok(r), Some(used)) if r.status == 401 => r
                                    .headers
                                    .iter()
                                    .filter(|(name, _)| {
                                        name.eq_ignore_ascii_case("www-authenticate")
                                    })
                                    .flat_map(|(_, value)| {
                                        parse_digest_challenges(value)
                                    })
                                    .find(|ch| ch.stale && ch.nonce != *used)
                                    .and_then(|ch| {
                                        digest_auth_header(
                                            &ch,
                                            &username,
                                            &password,
                                            method,
                                            &uri,
                                            &new_cnonce(),
                                        )
                                    }),
                                _ => None,
                            };
                            if let Some(header) = stale_header {
                                retried = self.retry_navigation_with_auth(
                                    &display,
                                    method,
                                    body,
                                    content_type,
                                    cache_disabled,
                                    header,
                                    initiator.clone(),
                                );
                            }
                            match retried {
                                Ok(r) => resp = r,
                                Err(e) => {
                                    // The retry itself failed at
                                    // transport: fail the navigation
                                    // honestly, like the original
                                    // fetch failing.
                                    if live {
                                        self.tab_js().network_log.record_document_failed_rest(
                                            &display, &e, &loader_id, method, body,
                                        );
                                        let events =
                                            self.tab_js().network_log.take_pending_events();
                                        self.fire_milestone(
                                            NavigationMilestone::DocumentNetwork { events },
                                        );
                                    } else {
                                        self.tab_js().network_log.record_document_failed(
                                            &display, &e, &loader_id, &display, method, body,
                                        );
                                    }
                                    return Err(match e {
                                        NetError::HttpStatus(status) => {
                                            NavigationError::HttpStatus(status)
                                        }
                                        other => {
                                            NavigationError::Network(other.to_string())
                                        }
                                    });
                                }
                            }
                        }
                        // No usable Digest and no Basic: resume
                        // with the 401 as received.
                    }
                    // `default` / `cancel` (None) or a plain
                    // `Continue` (the closed-channel fail-open):
                    // resume with the 401 as received.
                    InterceptDecision::ContinueWithAuth { .. }
                    | InterceptDecision::Continue { .. } => {}
                    InterceptDecision::ContinueResponse { .. }
                    | InterceptDecision::Fulfill { .. }
                    | InterceptDecision::Fail { .. } => {
                        // Programming error — the dispatch layer
                        // rejects these at the auth phase before
                        // they ever become decisions.
                        return Err(NavigationError::Network(
                            "only continueWithAuth is valid at the auth phase".to_string(),
                        ));
                    }
                }
            }
        }
        self.last_http_status = Some(resp.status);
        // Content-type gate: HTML (or XHTML) always loads; a missing
        // content-type loads only for HTML-looking paths; anything
        // else is refused honestly instead of parsed as HTML.
        let media_type = resp.content_type().unwrap_or_default();
        let is_html = media_type == "text/html"
            || media_type == "application/xhtml+xml"
            || (media_type.is_empty() && is_html_path(&url));
        // M245: download diversion — an attachment (or a
        // non-HTML response) under an explicitly set
        // download behavior becomes a download instead of a
        // document load / MIME refusal. Without a behavior
        // entry the old refusal stands (no silent change).
        let disposition = resp
            .header("content-disposition")
            .unwrap_or_default()
            .to_ascii_lowercase();
        let is_attachment = disposition.starts_with("attachment");
        if is_attachment || !is_html {
            if let Some(behavior) = self.download_behavior_for(&self.active_context_id()) {
                let filename = download_filename(&resp);
                let loader_id = self.current_loader_id().to_string();
                if intercepted && live {
                    self.tab_js()
                        .network_log
                        .record_document_response(&resp, &loader_id, &display, method, body);
                    let events = self.tab_js().network_log.take_pending_events();
                    self.fire_milestone(NavigationMilestone::DocumentNetwork { events });
                } else {
                    self.tab_js()
                        .network_log
                        .record_document_ok(&resp, &loader_id, &display, method, body);
                }
                self.fire_milestone(NavigationMilestone::DownloadWillBegin {
                    url: resp.final_url.clone(),
                    filename: filename.clone(),
                });
                let (filepath, complete) = if behavior.behavior == "denied" {
                    (None, false)
                } else {
                    let folder = behavior
                        .destination_folder
                        .clone()
                        .unwrap_or_else(|| {
                            let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
                            format!("{home}/Downloads")
                        });
                    match write_download(&folder, &filename, &resp.body) {
                        Ok(path) => (Some(path), true),
                        Err(_) => (None, false),
                    }
                };
                self.fire_milestone(NavigationMilestone::DownloadEnd {
                    url: resp.final_url.clone(),
                    filename,
                    filepath,
                    complete,
                });
                return Ok(self.browser.active_tab().title.clone());
            }
        }
        if !is_html {
            // The fetch DID happen — record it (the events
            // describe the fetch, not the parse) before refusing
            // the load.
            let loader_id = self.current_loader_id().to_string();
            if intercepted && live {
                self.tab_js()
                    .network_log
                    .record_document_response(&resp, &loader_id, &display, method, body);
                let events = self.tab_js().network_log.take_pending_events();
                self.fire_milestone(NavigationMilestone::DocumentNetwork { events });
            } else {
                self.tab_js()
                    .network_log
                    .record_document_ok(&resp, &loader_id, &display, method, body);
            }
            return Err(NavigationError::UnsupportedContentType(
                resp.header("content-type").unwrap_or("(none)").to_string(),
            ));
        }
        // M147: decode the document per the charset rules
        // (BOM > header charset > <meta charset> > UTF-8,
        // else windows-1252) — not lossy UTF-8.
        let html = resp.text_decoded();
        let final_url = resp.final_url.clone();
        // M100: `final_url` is minted fragment-free (`to_display()`
        // in the client), so the requested fragment is re-attached
        // here — the document URL is the href form. A `final_url`
        // that already carries a fragment (impossible today, but
        // the check keeps this honest if that ever changes) wins
        // over the request fragment.
        let document_url = if final_url.contains('#') {
            final_url
        } else {
            match requested_fragment.as_deref() {
                Some(fragment) => format!("{final_url}#{fragment}"),
                None => final_url,
            }
        };
        // M44: with a navigation hook installed, fire the
        // document triplet LIVE, before `load_html` — the
        // driver's commit (early `frameNavigated`, at DCL)
        // must come AFTER the document's `requestWillBeSent`
        // (see the `DocumentNetwork` milestone docs). The
        // triplet is drained from the log when fired, and the
        // body record is re-stored after `load_html` (which
        // clears the log) — the events are NOT re-emitted, so
        // the post-call drain never re-broadcasts them.
        // M50: when interception is armed the willBeSent already
        // went live before the hook — fire only the REST here.
        // Without a hook the behaviour is exactly as before:
        // recorded after `load_html`, prepended ahead of the
        // subresource events.
        let live_document = self.navigation_hook.is_some();
        if live_document {
            let loader_id = self.current_loader_id().to_string();
            if intercepted {
                self.tab_js()
                    .network_log
                    .record_document_response(&resp, &loader_id, &display, method, body);
            } else {
                self.tab_js()
                    .network_log
                    .record_document_ok(&resp, &loader_id, &display, method, body);
            }
            let events = self.tab_js().network_log.take_pending_events();
            self.fire_milestone(NavigationMilestone::DocumentNetwork { events });
        }
        self.pending_document_policy =
            Some(veyra_core::DocumentPolicy::from_headers(&resp.headers));
        // M202: document.referrer = the Referer sent for
        // this navigation (policy-applied), "" when none.
        self.pending_document_referrer = Some(
            initiator
                .as_deref()
                .and_then(|init| {
                    veyra_core::referer_for(
                        nav_referrer_policy.as_deref(),
                        init,
                        &display,
                    )
                })
                .unwrap_or_default(),
        );
        self.load_html_impl(&document_url, &html, push);
        let loader_id = self.current_loader_id().to_string();
        if live_document {
            self.tab_js()
                .network_log
                .record_document_body(&resp, &loader_id, method, body);
        } else {
            // Document triplet, prepended ahead of the subresource
            // events recorded during the load. (Intercepted too:
            // without a live hook nothing was recorded before
            // `load_html` — this call emits the exact chain,
            // started first.)
            self.tab_js()
                .network_log
                .record_document_ok(&resp, &loader_id, &display, method, body);
        }
        let title = self.browser.active_tab().title.clone();
        // M72: publish the phase timings for this navigation.
        self.nav_timing_finish(nav_t0.elapsed());
        Ok(title)
    }

    /// No HTTP stack without the `network` feature.
    #[cfg(not(feature = "network"))]
    pub fn navigate_network(&mut self, input: &str) -> Result<String, NavigationError> {
        self.begin_navigation(input);
        let url = veyra_core::resolve_input(input, &self.browser.config)?;
        Err(NavigationError::NetworkNotImplemented(url.raw.clone()))
    }

    /// No HTTP stack without the `network` feature: the
    /// no-push twin of `navigate_network` (M52 refetch path).
    #[cfg(not(feature = "network"))]
    fn navigate_network_no_push(&mut self, input: &str) -> Result<String, NavigationError> {
        self.navigate_network(input)
    }

    /// Read-only navigation history for one tab (M52: the CDP
    /// `Page.getNavigationHistory` surface). `None` for an
    /// unknown tab; otherwise `(current_index, entries)` with
    /// `id` = the history index.
    pub fn navigation_history(&self, tab_id: u64) -> Option<(usize, Vec<HistoryEntryView>)> {
        let tab = self.browser.tabs().iter().find(|t| t.id == tab_id)?;
        let history = &tab.history;
        Some((
            history.current_index().unwrap_or(0),
            history
                .entries()
                .iter()
                .enumerate()
                .map(|(i, e)| HistoryEntryView {
                    id: i as u64,
                    url: e.url.clone(),
                    title: e.title.clone(),
                })
                .collect(),
        ))
    }

    /// Traverse to history entry `entry_id` on `tab_id` (M52:
    /// CDP `Page.navigateToHistoryEntry`, the Playwright
    /// `page.goBack()` / `page.goForward()` path). Returns the
    /// entry's title. Unknown tab / unknown entry id → `Err`
    /// (the CDP arm maps the unknown id to -32602).
    ///
    /// The load is the FULL path — parse → fresh `TabJs` →
    /// DCL → subresources → scripts — WITHOUT pushing, so the
    /// forward stack and the history length survive.
    ///
    /// Index-move-on-error choice (recorded): for a stored
    /// source the index moves before the load (the load cannot
    /// fail — parsing is infallible, scripts never fail a
    /// load). For a STRIPPED entry the index moves BEFORE the
    /// refetch — so the fetched HTML lands on the target entry
    /// via `replace_current` — and rolls BACK to the original
    /// index when the fetch fails; the document, title, url
    /// and JS runtime are untouched on that path, only the
    /// network log was cleared by `begin_navigation` (the same
    /// as any failed navigation).
    pub fn navigate_to_history_entry(
        &mut self,
        tab_id: u64,
        entry_id: u64,
    ) -> Result<String, String> {
        self.navigate_to_history_entry_with_loader(tab_id, entry_id, None)
    }

    /// Same, with an actor-minted loader id (M52: the CDP arm
    /// mints it before the load so the reply carries it — the
    /// `Page.navigate` / `Page.reload` shape).
    pub fn navigate_to_history_entry_with_loader(
        &mut self,
        tab_id: u64,
        entry_id: u64,
        loader_id: Option<String>,
    ) -> Result<String, String> {
        if !self.browser.switch_to_tab(tab_id) {
            return Err(format!("no such target: {tab_id}"));
        }
        let index = entry_id as usize;
        let entry = {
            let Some(tab) = self.browser.tabs().iter().find(|t| t.id == tab_id) else {
                return Err(format!("no such target: {tab_id}"));
            };
            let Some(entry) = tab.history.entries().get(index) else {
                return Err(format!("unknown navigation entry: {entry_id}"));
            };
            entry.clone()
        };
        let current_index = self
            .browser
            .active_tab()
            .history
            .current_index()
            .unwrap_or(0);
        // M102: capture the pre-traversal entry URL — the
        // traversal landing site compares it with the target
        // entry to decide whether a `hashchange` fires.
        let old_url = self
            .browser
            .active_tab()
            .history
            .current()
            .map(|e| e.url.clone());
        // M181: bfcache restore — a parked page for the target
        // entry comes back live (no re-parse, no script
        // re-run). The outgoing document parks under its own
        // index first. Same-index traversal is a reload in
        // disguise: never restore, drop the parked copy.
        let restore_title = if index != current_index
            && entry.html.is_some()
            && self.has_parked(tab_id, index)
        {
            self.park_current_document(tab_id, current_index, false);
            if let Some(loader) = loader_id.clone() {
                self.pending_loader_id = Some(loader);
            }
            self.begin_navigation(&entry.url);
            self.browser.active_tab_mut().history.go_to(index);
            let title = self.restore_parked(tab_id, index);
            if title.is_some() {
                // pageshow follows popstate in the tail below.
                self.pending_pageshow = Some(true);
            }
            title
        } else {
            None
        };
        let result = match restore_title {
            Some(title) => Ok(title),
            None => {
                // M181: park the outgoing document before the
                // traversal load replaces it (stored/local
                // loads cannot fail; the refetch arm rolls the
                // park back on error below).
                if index != current_index {
                    self.park_current_document(tab_id, current_index, false);
                } else {
                    self.next_load_kind = Some(bfcache::LoadKind::Reload);
                }
                match entry.html {
            Some(html) => Ok(self.traverse_to_stored(index, &entry.url, &html, loader_id)),
            None => {
                // Stripped entry (beyond the 20-entry HTML cap,
                // M47 Phase 3): re-derive local schemes without
                // the network; `http(s)` is re-fetched.
                let local_html: Option<String> = match entry.url.as_str() {
                    "about:blank" => Some(String::new()),
                    "veyra:home" => Some(veyra_core::home_page_html()),
                    _ => entry
                        .url
                        .strip_prefix("data:")
                        .and_then(decode_stripped_data_url),
                };
                match local_html {
                    Some(html) => {
                        Ok(self.traverse_to_stored(index, &entry.url, &html, loader_id))
                    }
                    None => {
                        if let Some(loader) = loader_id {
                            self.pending_loader_id = Some(loader);
                        }
                        self.browser.active_tab_mut().history.go_to(index);
                        // M181: outgoing already parked above;
                        // the refetch load must not pagehide
                        // again or drop parked entries.
                        self.next_load_kind = Some(bfcache::LoadKind::Traversal);
                        match self.navigate_network_no_push(&entry.url) {
                            Ok(title) => Ok(title),
                            Err(e) => {
                                self.next_load_kind = None;
                                self.browser.active_tab_mut().history.go_to(current_index);
                                // M181: roll the park back — the
                                // document never actually left.
                                if self.has_parked(tab_id, current_index) {
                                    self.restore_parked(tab_id, current_index);
                                }
                                Err(e.to_string())
                            }
                        }
                    }
                }
            }
                }
            }
        };
        // M57: popstate fires for EVERY traversal — JS
        // `history.back()` / `go()`, CDP
        // `navigateToHistoryEntry` / `goBack` / `goForward`,
        // BiDi `traverseHistory` alike. The trigger mechanism
        // is irrelevant; Chrome fires it whenever the active
        // entry changes (the M57 JS drain used to dispatch it
        // itself, so CDP/BiDi traversals silently skipped it —
        // Gate 1 step 11 caught that: its CDP `goBack` landing
        // logged no popstate). Only when the load landed on the
        // requested entry: if the new document's own scripts
        // traversed again mid-load, the inner traversal already
        // dispatched its own popstate and the index has moved
        // on. Reloads never come through here, so no popstate
        // on reload — correct.
        if result.is_ok() {
            let landed = self
                .browser
                .active_tab()
                .history
                .current_index()
                .unwrap_or(usize::MAX);
            if landed == index {
                let target_state = self
                    .history_states
                    .get(&tab_id)
                    .and_then(|v| v.get(index))
                    .cloned()
                    .flatten();
                if let Some(tab) = self.js_runtimes.get_mut(&tab_id) {
                    if let Some(mut runtime) = tab.runtime_mut() {
                        runtime.dispatch_popstate(target_state.as_ref());
                        // M102: `hashchange` fires only when
                        // the traversal was fragment-only (same
                        // display form, different fragment) —
                        // a traversal to a different document
                        // loads fresh and fires no `hashchange`.
                        // `popstate` above keeps firing for
                        // every traversal, unchanged.
                        let fragment_changed = match &old_url {
                            Some(old) => match (
                                veyra_core::parse_url(old),
                                veyra_core::parse_url(&entry.url),
                            ) {
                                (Ok(old_u), Ok(new_u)) => {
                                    old_u.to_display() == new_u.to_display()
                                        && old_u.fragment != new_u.fragment
                                }
                                _ => false,
                            },
                            None => false,
                        };
                        if fragment_changed {
                            runtime.dispatch_hashchange(
                                old_url.as_deref().unwrap_or(""),
                                &entry.url,
                            );
                        }
                    }
                }
                // M181: bfcache restore pageshow, after
                // popstate/hashchange (spec order).
                if let Some(persisted) = self.pending_pageshow.take() {
                    self.dispatch_pageshow(tab_id, persisted);
                }
            }
        }
        result
    }

    /// Reload the active tab's current document WITHOUT
    /// pushing (M52: the CDP `Page.reload` path re-navigated
    /// with push since M21, so a reload after a back silently
    /// truncated the forward stack — Gate 1 step 8 proved it:
    /// reload on B left `history.length` 5 by coincidence (the
    /// pushed duplicate B replaced the truncated D) while
    /// `goForward()` went `null`). `http(s)` is RE-FETCHED
    /// (interception still applies; a changed server body
    /// still shows up — reload keeps its Chrome meaning) and
    /// REPLACED via the no-push network path; local schemes
    /// re-run the current entry's stored HTML, the same source
    /// core `Tab::reload` re-parses. The caller-minted loader
    /// id flows through `pending_loader_id`, exactly as in
    /// `navigate_with_loader`.
    pub fn reload_with_loader(&mut self, loader_id: String) -> Result<String, String> {
        self.pending_loader_id = Some(loader_id);
        // M181: reload is always fresh — pagehide
        // persisted=false, parked copy of this index dropped.
        self.next_load_kind = Some(bfcache::LoadKind::Reload);
        let url = self.browser.active_tab().url.clone();
        if let Ok(parsed) = veyra_core::resolve_input(&url, &self.browser.config) {
            if matches!(parsed.scheme.as_str(), "http" | "https") {
                let result = self
                    .navigate_network_no_push(&url)
                    .map_err(|e| e.to_string());
                if result.is_err() {
                    // The load never ran; do not let the kind
                    // leak into the next load.
                    self.next_load_kind = None;
                }
                return result;
            }
        }
        let html = {
            let tab = self.browser.active_tab();
            let current = tab.history.current_index().unwrap_or(0);
            tab.history
                .entries()
                .get(current)
                .and_then(|e| e.html.clone())
                .unwrap_or_default()
        };
        self.begin_navigation(&url);
        self.load_html_no_push(&url, &html);
        Ok(self.browser.active_tab().title.clone())
    }

    /// Replace the active tab's document with `html`, keeping
    /// the current URL and history (M161 — the engine side of
    /// CDP `Page.setDocumentContent`). Mirrors
    /// `reload_with_loader` exactly: the caller mints a loader
    /// id first (via `pending_loader_id`), `begin_navigation`
    /// stamps it as the current loader, and
    /// `load_html_no_push` re-parses without pushing a history
    /// entry. The rewritten document's scripts run (the load
    /// tail calls `run_scripts()`), exactly like a
    /// `document.write` rewrite. Returns the new title.
    pub fn set_document_content_with_loader(
        &mut self,
        html: &str,
        loader_id: String,
    ) -> Result<String, String> {
        self.pending_loader_id = Some(loader_id);
        let url = self.browser.active_tab().url.clone();
        self.begin_navigation(&url);
        // M181: setDocumentContent replaces the document in
        // place — no park, no pagehide/pageshow (deviation
        // recorded in the M181 eval §6).
        self.next_load_kind = Some(bfcache::LoadKind::Rewrite);
        self.load_html_no_push(&url, html);
        Ok(self.browser.active_tab().title.clone())
    }

    /// Shared stored-source traversal: begin the navigation
    /// (fires `Started`, clears the log), move the index, run
    /// the full no-push load. Returns the new title.
    ///
    /// M52: an `http(s)` entry served from the store also
    /// records the memory-served document triplet (see
    /// `record_document_from_memory`): with a live hook it is
    /// fired BEFORE `load_html_no_push` — the driver's commit
    /// (early `frameNavigated`, at DCL) must come AFTER the
    /// document's `requestWillBeSent`, exactly as in the
    /// `navigate_network_impl` live path — and the body is
    /// re-stored after the load; without a hook it is recorded
    /// after the load, prepended ahead of the subresource
    /// events. Local schemes get no triplet.
    fn traverse_to_stored(
        &mut self,
        index: usize,
        url: &str,
        html: &str,
        loader_id: Option<String>,
    ) -> String {
        if let Some(loader) = loader_id {
            self.pending_loader_id = Some(loader);
        }
        // M181: the outgoing document was parked by the
        // traversal caller (the index moves below, so parking
        // here would key it to the target entry).
        self.next_load_kind = Some(bfcache::LoadKind::Traversal);
        self.begin_navigation(url);
        // M202: restore the entry's stored header policy.
        self.pending_document_policy = self
            .browser
            .active_tab()
            .history
            .entries()
            .get(index)
            .and_then(|e| e.policy.clone());
        self.browser.active_tab_mut().history.go_to(index);
        let is_http = url.starts_with("http://") || url.starts_with("https://");
        let live_document = self.navigation_hook.is_some();
        if is_http && live_document {
            let loader_id = self.current_loader_id().to_string();
            self.tab_js()
                .network_log
                .record_document_from_memory(url, html, &loader_id);
            let events = self.tab_js().network_log.take_pending_events();
            self.fire_milestone(NavigationMilestone::DocumentNetwork { events });
        }
        self.load_html_no_push(url, html);
        if is_http {
            let loader_id = self.current_loader_id().to_string();
            if live_document {
                self.tab_js()
                    .network_log
                    .record_document_body_from_memory(url, html, &loader_id);
            } else {
                self.tab_js()
                    .network_log
                    .record_document_from_memory(url, html, &loader_id);
            }
        }
        self.browser.active_tab().title.clone()
    }

    /// Load HTML source into the active tab under `url`. Loads the
    /// document's subresources (M8: external stylesheets, then
    /// Start the preload (M46): scan the RAW HTML for subresource
    /// URLs and fetch them on a forked HTTP client on a dedicated
    /// thread, while the engine parses. The handle is stored in
    /// `self.preload`; `load_subresources` joins it AFTER
    /// `computed_styles`, before batch 2 (join-late — joining at
    /// the start of `load_subresources` regressed Wikipedia goto,
    /// see the comment there). Batch 1 runs without waiting, so a
    /// sheet/script the preload has not finished yet IS fetched a
    /// second time by batch 1 (bounded, cheap); batch 2 always
    /// reads the warmed cache. The thread fetches ONLY what the
    /// scanner found (http(s), `javascript:` never, capped at 64)
    /// and records NOTHING — the loader's `fetch_many_logged`
    /// records every result (cache hits included) after parse,
    /// exactly as in M44. If the scan finds nothing, or the fork
    /// fails (a client that cannot fork, e.g. `NullClient`), no
    /// thread is spawned and the load proceeds exactly as in M44.
    ///
    /// The fork shares the engine client's cookie jars + HTTP
    /// caches (`Arc<ClientState>`, shape (a2)) — the fork has its
    /// own tokio runtime + connection pool, so it fetches while
    /// the engine's runtime is busy parsing. Cookies/cache are
    /// behind `Mutex`es never held across an `.await` (M44).
    #[cfg(feature = "resources")]
    fn start_preload(&mut self, url: &str, html: &str) {
        // M50: when interception is armed, do NOT preload — a
        // preloaded cache entry would let the loader skip the
        // pause for that URL (the request must reach the hook).
        // The navigation pays the M44 (un-preloaded) cost instead.
        if self.interception_hook.is_some() {
            return;
        }
        // M62: when the active tab's cache is disabled, do NOT
        // preload either — the preload thread fetches with
        // `use_cache: true`, so on a cold cache it would fetch
        // every subresource once AND the bypassing main fetch
        // would fetch it again (a double fetch per URL, and a
        // cache warm the bypass never reads — a bypass fetch
        // neither reads nor writes the cache). Same shape as
        // the M50 interception early-return above.
        if self.active_tab_cache_disabled() {
            return;
        }
        // M271: when a service worker controls this URL, do
        // NOT preload — preload fetches bypass the SW fetch
        // handler (the subresource must reach it first).
        {
            let ctx = self
                .sw_store
                .borrow()
                .effective_context(&self.active_context_id());
            if self.sw_store.borrow().controlling(&ctx, url).is_some() {
                return;
            }
        }
        use veyra_net::{FetchRequest, RequestContext, RequestKind};
        // Any previous handle is dropped first — its `Drop` joins
        // the thread, so a stale preload can never overlap a new
        // one (in practice `load_subresources` always joined it,
        // but the join is the safety net, not an assumption).
        drop(self.preload.take());
        let context_id = self.active_context_id();
        let reqs = scan_resources(html, url, &context_id);
        // M201 H3: preload must not fetch CSP-blocked URLs.
        // M202: meta CSP counts too — scan the raw HTML for
        // <meta http-equiv="content-security-policy"> before
        // parse (the preload runs pre-parse by design).
        let mut preload_policy = self
            .pending_document_policy
            .clone()
            .unwrap_or_default();
        for meta_csp in scan_meta_csp(html) {
            preload_policy.merge_meta_csp(&meta_csp);
        }
        let reqs: Vec<ResourceRequest> = reqs
            .into_iter()
            .filter_map(|mut r| {
                let directive = match r.kind {
                    ResourceKind::Stylesheet => "style-src",
                    ResourceKind::Script => "script-src",
                    ResourceKind::Image => "img-src",
                };
                // M202: UIR rewrites the preload URL too (the
                // cache then holds the upgraded response);
                // BAMC drops mixed preloads.
                if preload_policy.upgrade_insecure_requests() {
                    if let Some(up) = veyra_core::upgraded_url(&r.url) {
                        r.url = up;
                    }
                } else if preload_policy.block_all_mixed_content()
                    && url.starts_with("https://")
                    && r.url.starts_with("http://")
                {
                    return None;
                }
                preload_policy
                    .allows_url(directive, url, &r.url)
                    .then_some(r)
            })
            .collect();
        if reqs.is_empty() {
            return;
        }
        let forked = match self.http_client.borrow().fork() {
            Ok(f) => f,
            Err(_) => return, // Client cannot fork: M44 behaviour.
        };
        let fetch_reqs: Vec<FetchRequest> = reqs
            .into_iter()
            .map(|r| {
                let mut fr = FetchRequest::new(r.context_id, r.url);
                fr.req_ctx = RequestContext::new(
                    Some(r.referrer.clone()),
                    RequestKind::Subresource,
                )
                .with_top_level(Some(r.referrer));
                fr.req_ctx.referrer_policy = preload_policy.referrer_policy.clone();
                fr
            })
            .collect();
        let handle = std::thread::Builder::new()
            .name("veyra-preload".to_string())
            .spawn(move || {
                let mut client = forked;
                // Results are dropped: the shared HTTP cache holds
                // the bodies, and the loader re-reads them from
                // cache. A failure is simply absent from the
                // cache — `load_subresources` retries it normally.
                let _res = client.fetch_many(&fetch_reqs);
            });
        if let Ok(handle) = handle {
            self.preload = Some(PreloadHandle { handle: Some(handle) });
        }
    }

    /// No-op without the `resources` feature: there is no loader
    /// to warm and no client to fork.
    #[cfg(not(feature = "resources"))]
    fn start_preload(&mut self, _url: &str, _html: &str) {}

    /// script sources, then images), creates the per-document JS
    /// runtime and runs the document's scripts automatically (when
    /// enabled and the `js` feature is on); script errors never
    /// fail the load — see `script_errors()`.
    pub fn load_html(&mut self, url: &str, html: &str) {
        self.load_html_impl(url, html, true);
    }

    /// Load HTML source into the active tab under `url`,
    /// REPLACING the current history entry instead of pushing
    /// (M52: history traversal — the full load path: parse →
    /// fresh `TabJs` → DCL → subresources → scripts — with
    /// `replace_current` instead of `push`, so the forward
    /// stack and the history length are untouched).
    pub fn load_html_no_push(&mut self, url: &str, html: &str) {
        self.load_html_impl(url, html, false);
    }

    fn load_html_impl(&mut self, url: &str, html: &str, push: bool) {
        // M181: bfcache park / pagehide, by load kind. Push
        // parks the outgoing document under its history index
        // (forward parked entries drop with the truncated
        // stack); replace/reload discard it (pagehide
        // persisted=false, parked copy of the index dropped);
        // rewrite/traversal already handled their outgoing
        // document (or have none to park).
        let load_kind = self.next_load_kind.take().unwrap_or(if push {
            bfcache::LoadKind::Push
        } else {
            bfcache::LoadKind::Replace
        });
        {
            let tab_id = self.browser.active_tab().id;
            let current_index = self.browser.active_tab().history.current_index();
            match load_kind {
                bfcache::LoadKind::Push => {
                    if let Some(index) = current_index {
                        self.park_current_document(tab_id, index, true);
                    }
                }
                bfcache::LoadKind::Replace | bfcache::LoadKind::Reload => {
                    if self.browser.active_tab().document.is_some() {
                        self.dispatch_pagehide(tab_id, false);
                    }
                    if let Some(index) = current_index {
                        self.drop_parked_at(tab_id, index);
                    }
                }
                bfcache::LoadKind::Rewrite | bfcache::LoadKind::Traversal => {}
            }
        }
        // M98: the commit — the document response was received
        // (HTTP path) or the stored / direct document is being
        // loaded (traversal / `load_html`); the loader id is
        // known, the url is final, and parsing has not begun.
        // Failed navigations never reach here (fetch error /
        // MIME refusal return first), so no Committed fires
        // for them — only Started.
        self.fire_navigation_committed(url);
        // M39: a directly loaded document is a new document —
        // empty the network log (new body store, no stale
        // records). The document triplet itself is recorded by
        // `navigate_network` after this returns. No entry is
        // created here — `setup_js_for` below builds it (and
        // preserves the emptied log).
        if let Some(tab) = self.js_runtimes.get_mut(&self.browser.active_tab().id) {
            tab.network_log.clear();
        }
        // M46: scan + fork + spawn BEFORE parse — the fetch
        // thread runs while the engine parses below.
        self.start_preload(url, html);
        // M72: parse phase (`load_html_in_active` parses the
        // document; the global-history row is inside it).
        let parse_t0 = Instant::now();
        if push {
            self.browser.load_html_in_active(url, html);
        } else {
            self.browser.load_html_in_active_replace(url, html);
        }
        self.nav_timing_record(NavPhase::Parse, parse_t0.elapsed());
        self.mark_style_dirty();
        // M72: JS-runtime setup phase (new `BoaRuntime` +
        // old-runtime release + `force_collect`).
        let setup_t0 = Instant::now();
        self.setup_js_for(self.browser.active_tab().id);
        self.nav_timing_record(NavPhase::SetupJs, setup_t0.elapsed());
        // M44: DOMContentLoaded fires HERE — after the document
        // is parsed and the JS runtime is set up, BEFORE
        // `load_subresources`. Early DCL is the point of this
        // milestone: a slow stylesheet must not delay it (the
        // Gate 2 fixture sleeps 3 s on its sheet), and neither
        // must `computed_styles` (~11 s debug on Wikipedia).
        // Chrome-faithfulness (sheets block DCL) is secondary:
        // Veyra already runs scripts after all subresources,
        // so its DCL is earlier than Chrome's relative to
        // script execution regardless.
        self.fire_dom_content_loaded();
        self.load_subresources();
        // M72: JS phase.
        let js_t0 = Instant::now();
        let _outcome = self.run_scripts();
        self.nav_timing_record(NavPhase::Js, js_t0.elapsed());
        // M110: deferred JS `DOMContentLoaded` — AFTER
        // `run_scripts()` (see `navigate`); the Interactive
        // `readystatechange` notification is deferred here
        // too, ahead of DCL. Then the Complete flip (fires
        // `readystatechange`) and the JS `load` dispatch.
        self.dispatch_js_readystatechange();
        self.dispatch_js_dom_content_loaded();
        // M80: parse + DCL + subresources + scripts are all
        // done — the load finished, so the document is
        // `"complete"`. This is the single choke point for
        // network navigation, `load_html`, and history
        // traversal (all three go through here).
        self.set_ready_state_for_active_tab(ReadyState::Complete);
        self.dispatch_js_load();
        // M181: `pageshow` persisted=false after `load` on
        // every fresh document load (initial load included).
        // A write rewrite / setDocumentContent is not a
        // navigation and fires neither pagehide nor pageshow.
        if load_kind == bfcache::LoadKind::Traversal {
            // Defer to the traversal tail: popstate first.
            self.pending_pageshow = Some(false);
        } else if load_kind != bfcache::LoadKind::Rewrite {
            let tab_id = self.browser.active_tab().id;
            self.dispatch_pageshow(tab_id, false);
        }
    }

    /// Batch fetch + record for subresources (M44): one
    /// `loader.fetch_many` call, each result recorded in the
    /// network log in INPUT order (document order — the M39
    /// contract). The per-result `net_error` (not the shared
    /// `last_net_error`) feeds `loadingFailed.errorText` — the
    /// loader's single `last_net_error` cannot hold one error
    /// per concurrent result (and a data: failure after a
    /// transport failure used to read the STALE error).
    /// (The old single-fetch `fetch_resource_logged` is gone:
    /// every subresource call site goes through this batch now,
    /// including a one-element batch.)
    /// M202: best-effort CSP violation reports
    /// (`report-uri` -> application/csp-report,
    /// `report-to` -> application/reports+json). Failures
    /// are ignored by design; the report POST itself is not
    /// CSP-checked (no recursion). Synchronous like the
    /// rest of the engine's network path.
    fn send_csp_reports(
        &mut self,
        policy: &veyra_core::DocumentPolicy,
        document_url: &str,
        violations: &[(String, String)],
    ) {
        let endpoints = policy.report_endpoints();
        if endpoints.is_empty() || violations.is_empty() {
            return;
        }
        let ctx = self.active_context_id();
        for (endpoint, is_report_to) in endpoints {
            let resolved = parse_url(document_url)
                .ok()
                .and_then(|b| b.resolve(&endpoint).ok())
                .map(|u| u.to_display())
                .unwrap_or_else(|| endpoint.clone());
            if !resolved.starts_with("http://")
                && !resolved.starts_with("https://")
            {
                continue;
            }
            for (directive, blocked) in violations {
                let (content_type, body) = if is_report_to {
                    (
                        "application/reports+json",
                        serde_json::json!([{
                            "type": "csp-violation",
                            "url": document_url,
                            "body": {
                                "documentURL": document_url,
                                "effectiveDirective": directive,
                                "blockedURL": blocked,
                                "disposition": "enforce",
                            }
                        }])
                        .to_string(),
                    )
                } else {
                    (
                        "application/csp-report",
                        serde_json::json!({
                            "csp-report": {
                                "document-uri": document_url,
                                "violated-directive": directive,
                                "effective-directive": directive,
                                "blocked-uri": blocked,
                                "disposition": "enforce",
                            }
                        })
                        .to_string(),
                    )
                };
                let mut fr = FetchRequest::new(ctx.clone(), resolved.clone());
                fr.method = "POST".to_string();
                fr.headers =
                    vec![("content-type".to_string(), content_type.to_string())];
                fr.body = Some(body.into_bytes());
                fr.use_cache = false;
                fr.req_ctx = RequestContext::new(
                    Some(document_url.to_string()),
                    RequestKind::Fetch,
                )
                .with_top_level(Some(document_url.to_string()));
                let _ = self.http_client.borrow_mut().fetch_request(&fr);
            }
        }
    }

    #[cfg(feature = "resources")]
    fn fetch_many_logged(
        &mut self,
        reqs: &[ResourceRequest],
    ) -> Vec<Result<LoadedResource, ResourceError>> {
        // M201 H3: CSP per-kind gate + referrer policy stamp.
        // Blocked requests return a recorded error without
        // touching the network (or the preload-warmed cache).
        let policy = self.tab_js().policy.clone();
        let mut owned_reqs: Vec<ResourceRequest> = reqs.to_vec();
        let extra = self.extra_headers_for(
            Some(self.browser.active_tab().id),
            &self.active_context_id(),
        );
        let emu = self.emulation.borrow().headers(
            Some(self.browser.active_tab().id),
            &self.active_context_id(),
        );
        for r in owned_reqs.iter_mut() {
            if r.referrer_policy.is_none() {
                r.referrer_policy = policy.referrer_policy.clone();
            }
            r.headers = merge_extra_headers(&merge_extra_headers(&r.headers, &emu), &extra);
        }
        let reqs_owned = owned_reqs;
        let reqs: &[ResourceRequest] = &reqs_owned;
        let loader_id = self.current_loader_id().to_string();
        let document_url = self
            .browser
            .active_tab()
            .document
            .as_ref()
            .and_then(|d| d.url.clone())
            .unwrap_or_else(|| "about:blank".to_string());
        // M50: when interception is armed, mint one Network
        // requestId per request and record (+ fire, when a
        // navigation hook is installed) its `requestWillBeSent`
        // BEFORE the loader consults the hook — the driver pairs
        // each pause with the willBeSent that already arrived.
        // The ids travel on cloned requests: the loader attaches
        // them to the outcomes, so the record calls below reuse
        // them and never emit a second willBeSent. `data:` URLs
        // get an id but no started event (they are never fetched
        // and never paused — and the record calls skip them too).
        // Without a hook this whole block is skipped and the call
        // is exactly `fetch_many` + record, as before.
        let cache_disabled = self.active_tab_cache_disabled();
        let intercepted = self.interception_hook.is_some();
        let mut owned: Vec<ResourceRequest>;
        let reqs: &[ResourceRequest] = if intercepted {
            owned = reqs.to_vec();
            for r in owned.iter_mut() {
                r.request_id = Some(next_request_id());
            }
            for r in owned.iter() {
                if r.url.starts_with("data:") {
                    continue;
                }
                let kind = match r.kind {
                    ResourceKind::Stylesheet => NetworkKind::Stylesheet,
                    ResourceKind::Script => NetworkKind::Script,
                    ResourceKind::Image => NetworkKind::Image,
                };
                self.tab_js().network_log.record_request_started(
                    r.request_id.as_deref().unwrap(),
                    &loader_id,
                    &document_url,
                    kind,
                    &r.url,
                    // M65: subresources are always GETs with no
                    // body.
                    "GET",
                    0,
                );
            }
            if self.navigation_hook.is_some() {
                let events = self.tab_js().network_log.take_pending_events();
                self.fire_milestone(NavigationMilestone::NetworkEvents { events });
            }
            &owned
        } else {
            reqs
        };
        // M201 H3: partition CSP-blocked requests out.
        // M202: upgrade-insecure-requests rewrites the fetch
        // URL (the request identity stays the original URL
        // for source/sheet joins); block-all-mixed-content
        // blocks https-doc -> http incl. loopback; SRI
        // `integrity` on script/link is verified below.
        let csp_directive = |kind: ResourceKind| match kind {
            ResourceKind::Stylesheet => "style-src",
            ResourceKind::Script => "script-src",
            ResourceKind::Image => "img-src",
        };
        let effective_url = |r: &ResourceRequest| -> String {
            if policy.upgrade_insecure_requests() {
                veyra_core::upgraded_url(&r.url).unwrap_or_else(|| r.url.clone())
            } else {
                r.url.clone()
            }
        };
        let blocked = |r: &ResourceRequest| -> bool {
            if r.url.starts_with("data:") {
                return false;
            }
            let eff = effective_url(r);
            if policy.block_all_mixed_content()
                && document_url.starts_with("https://")
                && eff.starts_with("http://")
            {
                return true;
            }
            !self
                .bypass_csp_tabs
                .contains(&self.browser.active_tab().id)
                && !policy.allows_url(csp_directive(r.kind), &document_url, &eff)
        };
        // SRI integrity metadata by resolved URL (first wins,
        // matching collect_resources dedup).
        let integrity_map: HashMap<String, String> = {
            let mut map = HashMap::new();
            if let Some(doc) = self.browser.active_tab().document.as_ref() {
                let base = parse_url(&document_url).ok();
                for node in descendants_inclusive(&doc.root) {
                    let borrowed = node.borrow();
                    let tag = borrowed.tag_name().unwrap_or("");
                    if tag != "script" && tag != "link" {
                        continue;
                    }
                    let Some(integrity) = borrowed.get_attribute("integrity")
                    else {
                        continue;
                    };
                    let raw = if tag == "script" {
                        borrowed.get_attribute("src")
                    } else {
                        borrowed.get_attribute("href")
                    };
                    if let Some(raw) = raw {
                        let resolved = base
                            .as_ref()
                            .and_then(|b| b.resolve(raw).ok())
                            .map(|u| u.to_display())
                            .unwrap_or_else(|| raw.to_string());
                        map.entry(resolved)
                            .or_insert_with(|| integrity.to_string());
                    }
                }
            }
            map
        };
        let allowed: Vec<ResourceRequest> = reqs
            .iter()
            .filter(|r| !blocked(r))
            .map(|r| {
                let mut r = r.clone();
                r.url = effective_url(&r);
                r
            })
            .collect();
        // M271: SW subresource interception. Each allowed
        // non-data GET first goes to a controlling service
        // worker (destination image/script/style); only
        // requests the SW does not respondWith reach the
        // loader. Automation interception armed = SW skipped
        // (same rule as document navigation, M270).
        let sw_ctx = self
            .sw_store
            .borrow()
            .effective_context(&self.active_context_id());
        let mut sw_results: Vec<Option<Result<LoadedResource, ResourceError>>> =
            Vec::with_capacity(allowed.len());
        let mut net_allowed: Vec<ResourceRequest> = Vec::new();
        for r in allowed.iter() {
            let dest = match r.kind {
                ResourceKind::Image => "image",
                ResourceKind::Script => "script",
                ResourceKind::Stylesheet => "style",
            };
            let hit = if intercepted || r.url.starts_with("data:") {
                None
            } else {
                veyra_js::sw_intercept_subresource(
                    &self.sw_store, &sw_ctx, &r.url, dest, &r.headers,
                )
            };
            match hit {
                Some(Ok(fr)) => {
                    let mut content_type = fr
                        .headers
                        .iter()
                        .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
                        .map(|(_, v)| {
                            v.split(';').next().unwrap_or("").trim().to_ascii_lowercase()
                        })
                        .unwrap_or_default();
                    // SW-synthesized responses may carry no
                    // content-type; sniff image magic so the
                    // decoder still gets a real format.
                    if content_type.is_empty() && r.kind == ResourceKind::Image {
                        content_type = if fr.body.starts_with(b"\x89PNG") {
                            "image/png".into()
                        } else if fr.body.starts_with(b"\xff\xd8") {
                            "image/jpeg".into()
                        } else if fr.body.starts_with(b"GIF8") {
                            "image/gif".into()
                        } else if fr.body.len() > 12
                            && &fr.body[..4] == b"RIFF"
                            && &fr.body[8..12] == b"WEBP"
                        {
                            "image/webp".into()
                        } else {
                            String::new()
                        };
                    }
                    sw_results.push(Some(Ok(LoadedResource {
                        url: r.url.clone(),
                        kind: r.kind,
                        bytes: fr.body.len(),
                        status: fr.status,
                        from_cache: false,
                        body: fr.body,
                        content_type,
                        headers: fr.headers,
                        redirects: Vec::new(),
                        version: String::new(),
                        final_url: fr.final_url.clone(),
                        request_id: r.request_id.clone(),
                    })));
                }
                Some(Err(e)) => {
                    sw_results.push(Some(Err(ResourceError::new(
                        &r.url,
                        r.kind,
                        format!("ServiceWorker: {e}"),
                    ))));
                }
                None => {
                    sw_results.push(None);
                    net_allowed.push(r.clone());
                }
            }
        }
        let net_results = {
            let loader_rc = self.active_loader();
            let mut loader = loader_rc.borrow_mut();
            if intercepted {
                loader.fetch_many_with_hook(
                    &net_allowed,
                    self.interception_hook.as_mut(),
                    cache_disabled,
                )
            } else {
                // M62: the plain `fetch_many` hardcodes
                // cache_disabled=false (loader.rs:494-498), so
                // the per-tab flag was silently ignored for
                // subresources whenever interception was NOT
                // armed — `Network.setCacheDisabled` (M50) and
                // BiDi `setCacheBehavior` were no-ops for
                // subresources, and only the document path
                // honoured the flag. Route through the hook-less
                // `fetch_many_with_hook` with the flag instead:
                // with the flag clear it is literally the same
                // call `fetch_many` makes, so default behaviour
                // is unchanged.
                loader.fetch_many_with_hook(&net_allowed, None, cache_disabled)
            }
        };
        let mut net_iter = net_results.into_iter();
        let allowed_results: Vec<Result<LoadedResource, ResourceError>> = sw_results
            .into_iter()
            .map(|r| match r {
                Some(r) => r,
                None => net_iter
                    .next()
                    .expect("net results align with non-SW requests"),
            })
            .collect();
        let mut allowed_iter = allowed_results.into_iter();
        let mut csp_reports: Vec<(String, String)> = Vec::new();
        let results: Vec<Result<LoadedResource, ResourceError>> = reqs
            .iter()
            .map(|r| {
                if blocked(r) {
                    csp_reports.push((
                        csp_directive(r.kind).to_string(),
                        r.url.clone(),
                    ));
                    Err(ResourceError::new(
                        &r.url,
                        r.kind,
                        "BlockedByCsp".to_string(),
                    ))
                } else {
                    let result = allowed_iter
                        .next()
                        .expect("allowed results align with allowed requests");
                    // M202 SRI: a hash mismatch refuses the
                    // resource (script never runs, sheet never
                    // applies) exactly like a fetch failure.
                    match result {
                        Ok(loaded) => {
                            let integrity = integrity_map.get(&r.url);
                            if let Some(metadata) = integrity {
                                if !veyra_resource::verify_integrity(
                                    metadata,
                                    &loaded.body,
                                ) {
                                    return Err(ResourceError::new(
                                        &r.url,
                                        r.kind,
                                        "IntegrityMismatch".to_string(),
                                    ));
                                }
                            }
                            Ok(loaded)
                        }
                        err => err,
                    }
                }
            })
            .collect();
        if !csp_reports.is_empty() {
            self.send_csp_reports(&policy, &document_url, &csp_reports);
        }
        for (req, result) in reqs.iter().zip(results.iter()) {
            let kind = match req.kind {
                ResourceKind::Stylesheet => NetworkKind::Stylesheet,
                ResourceKind::Script => NetworkKind::Script,
                ResourceKind::Image => NetworkKind::Image,
            };
            match result {
                Ok(loaded) => {
                    self.tab_js().network_log.record_loaded(
                        loaded,
                        kind,
                        &loader_id,
                        &document_url,
                    );
                }
                Err(err) => {
                    let net_err = err.net_error.clone();
                    self.tab_js().network_log.record_failed_resource(
                        &req.url,
                        kind,
                        err,
                        net_err.as_ref(),
                        &loader_id,
                        &document_url,
                    );
                }
            }
        }
        results
    }

    /// M211: scan the active document for img/script/link
    /// elements not yet attempted (created or re-pointed by JS
    /// after the initial load) and queue them FIFO. The first
    /// scan after `load_subresources` only SEEDS (static
    /// elements already loaded/ran there); seeding happens in
    /// `load_subresources` itself, so anything a page script
    /// creates during the initial run is already dynamic.
    #[cfg(feature = "resources")]
    fn scan_dynamic_loads(&mut self, seed_only: bool) {
        let Some(doc) = self.browser.active_tab().document.as_ref() else {
            return;
        };
        let doc_url = doc
            .url
            .clone()
            .unwrap_or_else(|| "about:blank".to_string());
        // M213: dynamic loads resolve against <base href> too.
        let base = parse_url(&document_base_url(doc, &doc_url)).ok();
        let viewport_w = self.layout_engine.viewport.width;
        let mut found: Vec<DynLoad> = Vec::new();
        for node in descendants_inclusive(&doc.root) {
            let (kind, raw, inline, module) = {
                let b = node.borrow();
                if !b.is_element() {
                    continue;
                }
                let Some(tag) = b.tag_name().map(|t| t.to_ascii_lowercase()) else {
                    continue;
                };
                match tag.as_str() {
                    "img" => match {
                        let vp = veyra_css::Viewport::new(viewport_w, self.layout_engine.viewport.height);
                        img_element_source_url(&node, viewport_w, self.device_pixel_ratio(), &|m| veyra_css::media_query_applies(m, &vp))
                    } {
                        Some(src) => (0u8, src, None, false),
                        None => continue,
                    },
                    "input"
                        if b.get_attribute("type")
                            .is_some_and(|t| t.eq_ignore_ascii_case("image")) =>
                    {
                        match b.get_attribute("src") {
                            Some(src) if !src.trim().is_empty() => {
                                (0u8, src.to_string(), None, false)
                            }
                            _ => continue,
                        }
                    }
                    "link" => {
                        let rel = b.get_attribute("rel").unwrap_or("");
                        if !rel
                            .split_ascii_whitespace()
                            .any(|r| r.eq_ignore_ascii_case("stylesheet"))
                        {
                            continue;
                        }
                        match b.get_attribute("href") {
                            Some(href) if !href.trim().is_empty() => {
                                (2u8, href.to_string(), None, false)
                            }
                            _ => continue,
                        }
                    }
                    "script" => {
                        let ty = b.get_attribute("type").unwrap_or("");
                        let module = ty.eq_ignore_ascii_case("module");
                        let classic = ty.is_empty()
                            || [
                                "text/javascript",
                                "application/javascript",
                                "text/ecmascript",
                                "application/ecmascript",
                            ]
                            .iter()
                            .any(|t| t.eq_ignore_ascii_case(ty));
                        if !module && !classic {
                            continue;
                        }
                        match b.get_attribute("src") {
                            Some(src) if !src.trim().is_empty() => {
                                (1u8, src.to_string(), None, module)
                            }
                            _ => {
                                let text = veyra_dom::text_content(&node);
                                if text.trim().is_empty() {
                                    continue;
                                }
                                (3u8, String::new(), Some(text), module)
                            }
                        }
                    }
                    _ => continue,
                }
            };
            let url = if kind == 3 {
                // Inline identity = its text (a text change on
                // the same node re-runs, like a fresh element).
                inline.clone().unwrap_or_default()
            } else if raw.starts_with("blob:") || raw.starts_with("data:") {
                raw.clone()
            } else {
                match base.as_ref().and_then(|b| b.resolve(&raw).ok()) {
                    Some(u) => u.to_display(),
                    None => continue,
                }
            };
            if url.starts_with("javascript:") {
                continue;
            }
            found.push(DynLoad {
                node,
                kind,
                url,
                inline,
                module,
            });
        }
        let tab = self.tab_js();
        for item in found {
            if tab.dyn_seen.len() >= 4096 {
                break;
            }
            let key = (
                Rc::as_ptr(&item.node) as *const () as usize,
                item.kind,
                item.url.clone(),
            );
            if tab.dyn_seen.insert(key) {
                tab.dyn_nodes.push(item.node.clone());
                if !seed_only && tab.dyn_queue.len() < 256 {
                    tab.dyn_queue.push(item);
                }
            }
        }
        if seed_only {
            self.tab_js().dyn_seeded = true;
        }
    }

    /// M211: process the dynamic-load queue FIFO on tick —
    /// fetch (or blob/data resolve), apply (image cache +
    /// state / stylesheet + style dirty / script execute),
    /// then dispatch `load`/`error` at the element (no
    /// bubble, capture-visible — the HTML shape). Sequential
    /// processing preserves script insertion order. A slow
    /// fetch blocks this tick, not the creating script (the
    /// queue is only drained here, never in `after_js`).
    #[cfg(feature = "resources")]
    fn process_dynamic_loads(&mut self) {
        if !self.tab_js().dyn_seeded {
            return;
        }
        self.scan_dynamic_loads(false);
        loop {
            let queue = std::mem::take(&mut self.tab_js().dyn_queue);
            if queue.is_empty() {
                break;
            }
            for item in queue {
                self.run_dynamic_load(item);
            }
            // Loads may have created more elements (a dynamic
            // script appending another) — rescan and continue.
            self.scan_dynamic_loads(false);
            if self.tab_js().dyn_queue.is_empty() {
                break;
            }
        }
    }

    #[cfg(feature = "resources")]
    fn run_dynamic_load(&mut self, item: DynLoad) {
        let doc_url = self
            .browser
            .active_tab()
            .document
            .as_ref()
            .and_then(|d| d.url.clone())
            .unwrap_or_else(|| "about:blank".to_string());
        let ctx = self.active_context_id();
        // Resolve bytes: inline text, blob registry, data:
        // (image only via loader), else the logged loader
        // fetch (CSP/SRI/interception/network log included).
        let fetched: Result<LoadedResource, ()> = if item.kind == 3 {
            Ok(LoadedResource {
                url: doc_url.clone(),
                kind: ResourceKind::Script,
                bytes: item.inline.as_ref().map_or(0, |t| t.len()),
                status: 200,
                from_cache: false,
                body: item.inline.clone().unwrap_or_default().into_bytes(),
                content_type: "text/javascript".to_string(),
                headers: Vec::new(),
                redirects: Vec::new(),
                version: String::new(),
                final_url: doc_url.clone(),
                request_id: None,
            })
        } else if item.url.starts_with("blob:") {
            // CSP still gates blob: (script-src blob: etc.).
            let policy = self.tab_js().policy.clone();
            let directive = match item.kind {
                0 => "img-src",
                1 => "script-src",
                _ => "style-src",
            };
            if !policy.allows_url(directive, &doc_url, &item.url) {
                Err(())
            } else {
                match self
                    .tab_js()
                    .runtime_ref()
                    .and_then(|rt| rt.lookup_blob(&item.url))
                {
                    Some((body, mime)) => Ok(LoadedResource {
                        url: item.url.clone(),
                        kind: match item.kind {
                            0 => ResourceKind::Image,
                            1 => ResourceKind::Script,
                            _ => ResourceKind::Stylesheet,
                        },
                        bytes: body.len(),
                        status: 200,
                        from_cache: false,
                        body,
                        content_type: mime,
                        headers: Vec::new(),
                        redirects: Vec::new(),
                        version: String::new(),
                        final_url: item.url.clone(),
                        request_id: None,
                    }),
                    None => Err(()),
                }
            }
        } else {
            let req = ResourceRequest {
                url: item.url.clone(),
                kind: match item.kind {
                    0 => ResourceKind::Image,
                    1 => ResourceKind::Script,
                    _ => ResourceKind::Stylesheet,
                },
                referrer: doc_url.clone(),
                context_id: ctx.clone(),
                request_id: None,
                method: "GET".to_string(),
                body: None,
                module_credentials: if item.module {
                    Some(CredentialsMode::SameOrigin)
                } else {
                    None
                },
                referrer_policy: None,
                top_level: None,
                headers: Vec::new(),
            };
            match self.fetch_many_logged(&[req]).into_iter().next() {
                Some(Ok(loaded)) => Ok(loaded),
                _ => Err(()),
            }
        };
        let ok = match fetched {
            Ok(loaded) => match item.kind {
                0 => {
                    let content_type = loaded.content_type.clone();
                    let states = self.tab_js().image_states.clone();
                    let cached = {
                        let mut cache = self.image_cache.borrow_mut();
                        cache_loaded_image(&mut cache, &ctx, &loaded, &content_type)
                    };
                    match cached {
                        Ok(()) => {
                            let size = self
                                .image_cache
                                .borrow()
                                .intrinsic_size(&ctx, &loaded.url)
                                .unwrap_or((0, 0));
                            states.borrow_mut().insert(
                                item.url.clone(),
                                ImageState::Loaded(size.0, size.1),
                            );
                            self.loaded_resources.push(loaded);
                            self.apply_image_sizes();
                            self.mark_style_dirty();
                            true
                        }
                        Err(_) => {
                            states
                                .borrow_mut()
                                .insert(item.url.clone(), ImageState::Failed);
                            false
                        }
                    }
                }
                2 => {
                    let css = loaded.decoded_text(false);
                    let css_len = css.len();
                    let sheet = self.expand_css_imports(
                        Stylesheet::parse(&css),
                        &loaded.final_url,
                        &ctx,
                    );
                    self.fetched_sheets
                        .entry(ctx.clone())
                        .or_insert_with(|| {
                            CappedMap::new(
                                MAX_CACHED_ENTRIES_PER_CONTEXT,
                                MAX_CACHED_BYTES_PER_CONTEXT,
                            )
                        })
                        .insert(item.url.clone(), sheet, css_len);
                    // M239: live CSSOM state on the owner node.
                    self.populate_link_sheet_state(
                        &item.node,
                        &css,
                        &loaded.final_url,
                        &loaded.headers,
                        &doc_url,
                    );
                    self.loaded_resources.push(loaded);
                    self.mark_style_dirty();
                    true
                }
                _ => {
                    // Script (external or inline): CSP inline
                    // gate for inline, execute, load fires
                    // even when the script throws (HTML).
                    if item.kind == 3 {
                        let policy = self.tab_js().policy.clone();
                        let nonce = item
                            .node
                            .borrow()
                            .get_attribute("nonce")
                            .map(|n| n.to_string());
                        if !policy.allows_inline_script(nonce.as_deref()) {
                            false
                        } else {
                            self.execute_dynamic_script(&item, &loaded, &doc_url);
                            true
                        }
                    } else {
                        self.execute_dynamic_script(&item, &loaded, &doc_url);
                        true
                    }
                }
            },
            Err(()) => {
                if item.kind == 0 {
                    let states = self.tab_js().image_states.clone();
                    states
                        .borrow_mut()
                        .insert(item.url.clone(), ImageState::Failed);
                }
                false
            }
        };
        // load/error at the element, no bubble.
        if let Some(mut runtime) = self.tab_js().runtime_mut() {
            runtime.dispatch_event(&item.node, if ok { "load" } else { "error" }, false, false);
        }
        self.after_js();
    }

    #[cfg(feature = "resources")]
    fn execute_dynamic_script(
        &mut self,
        item: &DynLoad,
        loaded: &LoadedResource,
        doc_url: &str,
    ) {
        if !self.scripting_enabled_for_tab(self.browser.active_tab().id) {
            return;
        }
        let entry = ScriptEntry {
            source: loaded.decoded_text(false),
            kind: if item.module {
                ScriptKind::Module
            } else {
                ScriptKind::Classic
            },
            defer: false,
            async_: false,
            order: 0,
            invoke_if_callable: false,
            url: Some(if item.kind == 3 {
                doc_url.to_string()
            } else {
                item.url.clone()
            }),
            credentials_mode: if item.module {
                Some(CredentialsMode::SameOrigin)
            } else {
                None
            },
            inline: item.kind == 3,
            nonce: None,
            element: Some(item.node.clone()),
        };
        if let Some(mut runtime) = self.tab_js().runtime_mut() {
            let _ = veyra_js::run_scripts(&mut *runtime, &[entry], false);
        }
    }


    /// M239: populate a `<link>` node's live CSSOM sheet
    /// state from a fetched sheet (original, unexpanded
    /// rules — `cssRules` shows the author's sheet, the
    /// cascade memo keeps the @import-expanded form).
    /// Origin-clean iff same-origin with the document or the
    /// response carries a CORS grant for the document origin
    /// (ED: a CORS-enabled fetch is origin-clean). A state
    /// the author already mutated via CSSOM is kept.
    #[cfg(feature = "resources")]
    fn populate_link_sheet_state(
        &self,
        node: &NodeRef,
        css: &str,
        final_url: &str,
        headers: &[(String, String)],
        doc_url: &str,
    ) {
        // M239: populate IN PLACE when a state already exists
        // (JS may hold its wrapper from before the fetch —
        // identity must survive), unless the author mutated
        // it via CSSOM.
        let existing = veyra_style::sheet_state_of(node);
        if let Some(existing) = &existing {
            if existing.borrow().cssom_mutated {
                return;
            }
        }
        let origin_clean = match (parse_url(final_url), parse_url(doc_url)) {
            (Ok(sheet_url), Ok(doc)) => {
                let same = sheet_url.scheme.eq_ignore_ascii_case(&doc.scheme)
                    && sheet_url.host.eq_ignore_ascii_case(&doc.host)
                    && sheet_url.effective_port() == doc.effective_port();
                if same {
                    true
                } else {
                    let doc_origin = match doc.port {
                        Some(port) => {
                            format!("{}://{}:{}", doc.scheme, doc.host, port)
                        }
                        None => format!("{}://{}", doc.scheme, doc.host),
                    };
                    headers.iter().any(|(name, value)| {
                        name.eq_ignore_ascii_case("access-control-allow-origin")
                            && (value.trim() == "*"
                                || value.trim().eq_ignore_ascii_case(&doc_origin))
                    })
                }
            }
            _ => false,
        };
        let parsed = Stylesheet::parse(css);
        let state = match existing {
            Some(state) => {
                veyra_css::cssom::SheetState::replace_with_stylesheet(
                    &state, &parsed, false,
                );
                // Population is not an author mutation.
                state.borrow_mut().cssom_mutated = false;
                state
            }
            None => {
                let state =
                    veyra_css::cssom::SheetState::from_stylesheet(&parsed);
                veyra_style::attach_sheet_state(node, &state);
                state
            }
        };
        {
            let mut s = state.borrow_mut();
            s.href = Some(final_url.to_string());
            s.origin_clean = origin_clean;
            s.owner_node = Rc::as_ptr(node) as usize;
        }
        veyra_style::sync_owner_attrs(node, &state);
        // M239: CSSImportRule.styleSheet — child state from
        // the @import-expanded cascade memo when the import
        // was fetched (null otherwise, spec-allowed).
        let ctx = self.active_context_id();
        let imports: Vec<(veyra_css::cssom::RuleRef, String)> = state
            .borrow()
            .rules
            .iter()
            .filter_map(|rule| match &rule.borrow().kind {
                veyra_css::cssom::RuleKind::Import { url, .. } => {
                    Some((rule.clone(), url.clone()))
                }
                _ => None,
            })
            .collect();
        for (rule, url) in imports {
            let Some(resolved) = parse_url(final_url)
                .ok()
                .and_then(|b| b.resolve(&url).ok())
                .map(|u| u.to_display())
            else {
                continue;
            };
            let Some(child_sheet) = self
                .fetched_sheets
                .get(&ctx)
                .and_then(|m| m.get(&resolved))
                .cloned()
            else {
                continue;
            };
            let child = veyra_css::cssom::SheetState::from_stylesheet(
                &child_sheet,
            );
            {
                let mut c = child.borrow_mut();
                c.href = Some(resolved);
                c.origin_clean = origin_clean;
                c.parent_rule = Some(Rc::downgrade(&rule));
            }
            if let veyra_css::cssom::RuleKind::Import { sheet, .. } =
                &mut rule.borrow_mut().kind
            {
                *sheet = Some(child);
            }
        }
    }

    /// M239: after a batch-1 stylesheet fetch, attach the
    /// live state to every `<link>` in the active document
    /// whose resolved href is the fetched URL.
    #[cfg(feature = "resources")]
    fn populate_link_states_for_url(
        &self,
        req_url: &str,
        css: &str,
        final_url: &str,
        headers: &[(String, String)],
        doc_url: &str,
    ) {
        let Some(doc) = self.browser.active_tab().document.as_ref() else {
            return;
        };
        let base = document_base_url(doc, doc_url);
        for node in descendants_inclusive(&doc.root) {
            let href = {
                let b = node.borrow();
                if b.tag_name_lower().as_deref() != Some("link") {
                    continue;
                }
                match b.get_attribute("href") {
                    Some(h) if !h.trim().is_empty() => h.to_string(),
                    _ => continue,
                }
            };
            let resolved = parse_url(&base)
                .ok()
                .and_then(|b| b.resolve(&href).ok())
                .map(|u| u.to_display());
            if resolved.as_deref() == Some(req_url) {
                self.populate_link_sheet_state(
                    &node, css, final_url, headers, doc_url,
                );
            }
        }
    }

    /// M213: expand leading `@import` rules of a stylesheet:
    /// fetch each imported sheet (through the logged loader —
    /// CSP style-src, interception, network log all apply),
    /// recurse, and splice its rules BEFORE the importing
    /// sheet's own rules (cascade order). Caps: depth 8, 32
    /// imports per top sheet, cycle URLs skipped (ANTRE-2
    /// resource-cap class). A failed import is recorded by
    /// the loader and simply contributes no rules. Non-leading
    /// @imports are dropped (CSS spec: invalid there).
    #[cfg(feature = "resources")]
    fn expand_css_imports(
        &mut self,
        sheet: Stylesheet,
        sheet_url: &str,
        ctx: &str,
    ) -> Stylesheet {
        let mut budget = 32usize;
        let mut visited: HashSet<String> = HashSet::new();
        visited.insert(sheet_url.to_string());
        self.expand_css_imports_inner(sheet, sheet_url, ctx, 0, &mut budget, &mut visited)
    }

    #[cfg(feature = "resources")]
    fn expand_css_imports_inner(
        &mut self,
        sheet: Stylesheet,
        sheet_url: &str,
        ctx: &str,
        depth: usize,
        budget: &mut usize,
        visited: &mut HashSet<String>,
    ) -> Stylesheet {
        let mut imports: Vec<(
            String,
            String,
            Option<String>,
            Option<Option<String>>,
        )> = Vec::new();
        let mut rest: Vec<CssRule> = Vec::new();
        // M219: `@layer a, b;` statements may precede
        // @imports and register layer order first.
        let mut leading_statements: Vec<CssRule> = Vec::new();
        let mut leading = true;
        for rule in sheet.rules {
            match rule {
                CssRule::Import {
                    url,
                    media,
                    supports,
                    layer,
                } if leading => imports.push((url, media, supports, layer)),
                CssRule::Import { .. } => {} // non-leading: invalid, dropped
                stmt @ CssRule::LayerStatement { .. } if leading => {
                    leading_statements.push(stmt)
                }
                other => {
                    leading = false;
                    rest.push(other);
                }
            }
        }
        if imports.is_empty() || depth >= 8 {
            let mut rules = leading_statements;
            rules.extend(rest);
            return Stylesheet { rules, errors: sheet.errors };
        }
        let mut rules: Vec<CssRule> = leading_statements;
        for (raw_url, media, supports, layer) in imports {
            if *budget == 0 {
                break;
            }
            // M219: a false supports() condition means the
            // import does not apply — do not even fetch it.
            // A bare declaration (`supports(display: grid)`)
            // is wrapped leniently; the spec form carries
            // its own parens.
            if let Some(cond) = &supports {
                let cond = cond.trim();
                let wrapped;
                let cond = if cond.starts_with('(')
                    || cond.to_ascii_lowercase().starts_with("selector(")
                    || cond.to_ascii_lowercase().starts_with("not ")
                {
                    cond
                } else {
                    wrapped = format!("({cond})");
                    &wrapped
                };
                if !supports_condition(cond) {
                    continue;
                }
            }
            let Some(url) = parse_url(sheet_url)
                .ok()
                .and_then(|b| b.resolve(&raw_url).ok())
                .map(|u| u.to_display())
            else {
                continue;
            };
            if !visited.insert(url.clone()) {
                continue; // cycle
            }
            *budget -= 1;
            let req = ResourceRequest {
                url: url.clone(),
                kind: ResourceKind::Stylesheet,
                referrer: sheet_url.to_string(),
                context_id: ctx.to_string(),
                request_id: None,
                method: "GET".to_string(),
                body: None,
                module_credentials: None,
                referrer_policy: None,
                top_level: None,
                headers: Vec::new(),
            };
            let Some(Ok(loaded)) = self.fetch_many_logged(&[req]).into_iter().next() else {
                continue;
            };
            let imported = self.expand_css_imports_inner(
                Stylesheet::parse(&loaded.decoded_text(false)),
                &loaded.final_url,
                ctx,
                depth + 1,
                budget,
                visited,
            );
            // M239: memoize the expanded child sheet so
            // CSSImportRule.styleSheet can expose it.
            let imported_bytes = imported.to_css().len();
            self.fetched_sheets
                .entry(ctx.to_string())
                .or_insert_with(|| {
                    CappedMap::new(
                        MAX_CACHED_ENTRIES_PER_CONTEXT,
                        MAX_CACHED_BYTES_PER_CONTEXT,
                    )
                })
                .insert(url.clone(), imported.clone(), imported_bytes);
            // M219: wrap in the import's layer (if any),
            // then the media condition — layer order is
            // registered where the wrapped rule lands in
            // the flattened sheet, i.e. at the @import.
            let imported_rules = match layer {
                Some(name) => vec![CssRule::Layer {
                    name,
                    rules: imported.rules,
                }],
                None => imported.rules,
            };
            if media.trim().is_empty() {
                rules.extend(imported_rules);
            } else {
                rules.push(CssRule::Media {
                    condition: media,
                    rules: imported_rules,
                });
            }
        }
        rules.extend(rest);
        Stylesheet { rules, errors: sheet.errors }
    }

    /// M219: re-expand inline @imports when a dynamic
    /// `<style>` insertion/update changed the import-bearing
    /// inline sheets since the last expansion.
    #[cfg(feature = "resources")]
    fn refresh_dynamic_style_imports(&mut self) {
        let Some(doc) = self.browser.active_tab().document.as_ref() else {
            return;
        };
        let mut changed = false;
        let mut present: HashSet<usize> = HashSet::new();
        for sheet in collect_author_stylesheets_ordered(doc) {
            if let AuthorSheet::Inline { sheet, node, .. } = sheet {
                if !sheet.rules.iter().any(|r| matches!(r, CssRule::Import { .. })) {
                    continue;
                }
                present.insert(node);
                match self.inline_expanded_sheets.get(&node) {
                    Some((fp, _)) if *fp == sheet_fingerprint(&sheet) => {}
                    _ => changed = true,
                }
            }
        }
        if self
            .inline_expanded_sheets
            .keys()
            .any(|node| !present.contains(node))
        {
            changed = true;
        }
        if !changed {
            return;
        }
        let doc_url = self.browser.active_tab().url.clone();
        let ctx = self.active_context_id();
        self.expand_inline_style_imports(&doc_url, &ctx);
        self.mark_style_dirty();
    }

    /// M239: re-expand @imports of external sheets mutated
    /// through CSSOM since the last entry point, updating the
    /// cascade memo under the resolved-href key computed
    /// styles look up.
    #[cfg(feature = "resources")]
    fn refresh_mutated_external_sheets(&mut self) {
        let pending: Vec<(String, String, Stylesheet, veyra_css::cssom::SheetRef)> = {
            let Some(doc) = self.browser.active_tab().document.as_ref() else {
                return;
            };
            let doc_url = self.browser.active_tab().url.clone();
            let base = document_base_url(doc, &doc_url);
            let mut pending = Vec::new();
            for node in descendants_inclusive(&doc.root) {
                let href = {
                    let b = node.borrow();
                    if b.tag_name_lower().as_deref() != Some("link") {
                        continue;
                    }
                    match b.get_attribute("href") {
                        Some(h) if !h.trim().is_empty() => h.to_string(),
                        _ => continue,
                    }
                };
                let Some(state) = veyra_style::sheet_state_of(&node) else {
                    continue;
                };
                let (mutated, sheet_href) = {
                    let s = state.borrow();
                    (s.cssom_mutated, s.href.clone())
                };
                if !mutated {
                    continue;
                }
                let Some(resolved) = parse_url(&base)
                    .ok()
                    .and_then(|b| b.resolve(&href).ok())
                    .map(|u| u.to_display())
                else {
                    continue;
                };
                let materialized =
                    veyra_css::cssom::SheetState::materialize(&state);
                pending.push((
                    resolved,
                    sheet_href.unwrap_or_else(|| base.clone()),
                    materialized,
                    state,
                ));
            }
            pending
        };
        if pending.is_empty() {
            return;
        }
        let ctx = self.active_context_id();
        for (resolved, base, sheet, state) in pending {
            let expanded = self.expand_css_imports(sheet, &base, &ctx);
            let bytes = expanded.to_css().len();
            self.fetched_sheets
                .entry(ctx.clone())
                .or_insert_with(|| {
                    CappedMap::new(
                        MAX_CACHED_ENTRIES_PER_CONTEXT,
                        MAX_CACHED_BYTES_PER_CONTEXT,
                    )
                })
                .insert(resolved, expanded, bytes);
            state.borrow_mut().cssom_mutated = false;
        }
        self.mark_style_dirty();
    }

    /// M213: fetch+expand @imports of inline `<style>` sheets
    /// (the Google-Fonts pattern) into `inline_expanded_sheets`.
    /// Runs in load_subresources before the first style pass.
    #[cfg(feature = "resources")]
    fn expand_inline_style_imports(&mut self, doc_url: &str, ctx: &str) {
        self.inline_expanded_sheets.clear();
        let Some(doc) = self.browser.active_tab().document.as_ref() else {
            return;
        };
        let base = document_base_url(doc, doc_url);
        let mut pending: Vec<(usize, Stylesheet)> = Vec::new();
        for sheet in collect_author_stylesheets_ordered(doc) {
            if let AuthorSheet::Inline { sheet, nonce, node } = sheet {
                let has_import = sheet
                    .rules
                    .iter()
                    .any(|r| matches!(r, CssRule::Import { .. }));
                if !has_import {
                    continue;
                }
                let policy = self.tab_js().policy.clone();
                if !policy.allows_inline_style_elem(nonce.as_deref()) {
                    continue;
                }
                pending.push((node, sheet));
            }
        }
        for (node, sheet) in pending {
            let fp = sheet_fingerprint(&sheet);
            let expanded = self.expand_css_imports(sheet, &base, ctx);
            self.inline_expanded_sheets.insert(node, (fp, expanded));
        }
    }

    /// Load the active document's subresources (M8), synchronously:
    /// batch 1 — external stylesheets + script sources CONCURRENTLY
    /// (M44; applied in document order afterwards) — then the first
    /// style pass, then batch 2 — images (after the first style
    /// pass, so `background-image` URLs are known). A failed
    /// resource is recorded in `resource_errors()` and never stops
    /// the page. With the `resources` feature off this is a no-op
    /// and the page loads exactly as in M7 (inline content only).
    #[cfg(feature = "resources")]
    fn load_subresources(&mut self) {
        // M46: take the preload handle FIRST — its `Drop` joins,
        // so an early return below still waits for the thread —
        // but JOIN it only after `computed_styles` (below), NOT
        // here. Joining here regressed Wikipedia goto by ~1.4 s
        // (goto) / ~2.4 s (CLI): the preload's fork has a COLD
        // connection pool, so its fetch of the same 50 URLs takes
        // ~2.6 s vs ~0.4 s for the loader's warm-pool batch fetch,
        // and the join serialized all of it before batch 1 — while
        // the overlap it bought was only the ~0.07 s parse. The
        // preload is best-effort warming: batch 1 runs without
        // waiting, and by the time `computed_styles` (~2 s) has
        // run the preload is nearly done, so the late join waits
        // only for its tail and batch 2 reads a warm cache. See
        // PRELOAD_EVALUATION.md §9. DCL already fired before this
        // call, so the join cannot delay it either way.
        let mut preload = self.preload.take();
        // Reset per-document state first (no document borrow held).
        self.active_loader().borrow_mut().reset();
        // M42: clear only the ACTIVE context's memos — another
        // context's stylesheets/scripts must survive this tab's
        // navigation (they were fetched under that context's
        // cookies). This is a behaviour change vs the pre-M42
        // clear-all: navigating tab A no longer wipes tab B's
        // external sheets. (M47 Phase 3: the per-context maps
        // are nested now, so dropping the whole map is the same
        // retain — it also drops the map's byte accounting.)
        //
        // M94 (b): the whole-map remove is gone — the memos are
        // keyed by CONTEXT, with no tab dimension, so removing
        // the active context's map also wiped the OTHER live
        // tabs' sheets in the same context (tab A lost its
        // sheets on tab B's navigation; switching back to A
        // recomputed styles with the sheets missing). The
        // selective retain below runs after the new document's
        // requests are collected, and drops only entries no live
        // tab in this context still references.
        let active_ctx = self.active_context_id();
        self.loaded_resources.clear();
        self.module_resources.borrow_mut().clear();
        // M41: the network sink lives in the active tab's
        // `TabJs` — clear it when the tab exists; a tab with no
        // entry has no sink to clear.
        if let Some(tab) = self.js_runtimes.get_mut(&self.browser.active_tab().id) {
            tab.network_sink.borrow_mut().clear();
        }
        self.resource_errors.clear();
        self.resource_errors_synced = 0;

        let Some((doc_url, requests, collect_errors)) =
            self.browser.active_tab().document.as_ref().map(|doc| {
                let url = doc
                    .url
                    .clone()
                    .unwrap_or_else(|| "about:blank".to_string());
                let (requests, errors) = collect_resources(doc, &url, &active_ctx, self.layout_engine.viewport.width, self.layout_engine.viewport.height, self.device_pixel_ratio());
                (url, requests, errors)
            })
        else {
            return;
        };

        // M94 (b): selective retain of the per-context memos.
        // Keep an entry when its URL is referenced by another
        // live tab's document in this context, or by the
        // navigating tab's new document. Batch 1 re-fetches the
        // new document's sheets/scripts right below and
        // overwrites their entries on success, so keeping them
        // cannot serve a stale sheet — but a FAILED re-fetch
        // (e.g. a hook turning the sheet into a 404) must
        // evict the old entry instead: pre-M94 the whole-map
        // remove wiped it, so the 404 un-applied the sheet.
        // The eviction below is skipped when another live tab
        // still references the URL (its sheet/script must
        // survive this tab's failed fetch). The navigating
        // tab's OLD sheets (not in the new document, not
        // referenced elsewhere) are dropped exactly as the old
        // whole-map remove did. Two tabs showing the same sheet
        // URL share one entry (retained for the other tab —
        // correct). A closed tab's sheets can linger until the
        // next navigation in this context or cap eviction
        // (bounded by the 64-entry / 32 MiB caps).
        // `dispose_browser_context` still removes the whole
        // context map.
        let active_tab_id = self.browser.active_tab().id;
        let mut other_keep: HashSet<String> = HashSet::new();
        for tab in self.browser.tabs() {
            if tab.id == active_tab_id
                || tab.browser_context_id != active_ctx
                || tab.document.is_none()
            {
                continue;
            }
            let doc = tab.document.as_ref().unwrap();
            let base = doc
                .url
                .clone()
                .unwrap_or_else(|| "about:blank".to_string());
            let (reqs, _) = collect_resources(doc, &base, &active_ctx, self.layout_engine.viewport.width, self.layout_engine.viewport.height, self.device_pixel_ratio());
            other_keep.extend(reqs.into_iter().filter(|r| {
                r.kind == ResourceKind::Stylesheet || r.kind == ResourceKind::Script
            }).map(|r| r.url));
        }
        let mut keep = other_keep.clone();
        keep.extend(requests.iter().filter(|r| {
            r.kind == ResourceKind::Stylesheet || r.kind == ResourceKind::Script
        }).map(|r| r.url.clone()));
        if let Some(map) = self.fetched_sheets.get_mut(&active_ctx) {
            map.retain(|url| keep.contains(url));
        }
        if let Some(map) = self.script_sources.get_mut(&active_ctx) {
            map.retain(|url| keep.contains(url));
        }

        // Batch 1 (M44): stylesheets + scripts CONCURRENTLY.
        // M46: batch 1 does NOT wait for the preload — a sheet
        // the preload already finished is a cache hit; one still
        // in flight is fetched here instead (a duplicate fetch of
        // at most the sheets — cheap — the preload's copy lands in
        // the cache and is simply unused). Applied in document
        // order afterwards — the batch preserves input order, so
        // `fetched_sheets` / `script_sources` fill exactly as the
        // old sequential loops did, and the NetworkLog stays in
        // document order.
        let batch1: Vec<ResourceRequest> = requests
            .iter()
            .filter(|r| {
                r.kind == ResourceKind::Stylesheet || r.kind == ResourceKind::Script
            })
            .cloned()
            .collect();
        // M72: batch 1 fetch phase (stylesheets + scripts).
        let batch1_t0 = Instant::now();
        let batch1_results = self.fetch_many_logged(&batch1);
        self.nav_timing_record(NavPhase::SubresourceBatch1, batch1_t0.elapsed());
        for (req, result) in batch1.iter().zip(batch1_results) {
            // M142: the entry path's ONE CORS check site — a
            // module entry whose response fails the §4.10 check
            // (per-hop, sticky taint) never reaches
            // `script_sources`: the refusal is recorded as a
            // resource error (with the refused response
            // attached) and the stale entry is evicted exactly
            // as the `Err` arm below does. Classic scripts
            // (`module_credentials: None`) are never checked.
            // A loader error keeps its original record — the
            // entry was already refused, so there is nothing to
            // re-check on the entry surface (§3.4). Js-only:
            // without the `js` feature modules never evaluate,
            // so there is nothing to refuse.
            #[cfg(feature = "js")]
            if let (Some(mode), Ok(loaded)) = (req.module_credentials, &result) {
                if let Err(cors_msg) = veyra_js::cors_check_module_fetch(
                    &req.referrer,
                    mode,
                    &loaded.redirects,
                    &loaded.final_url,
                    &loaded.headers,
                ) {
                    self.active_loader().borrow_mut().record_cors_failure(
                        &req.url,
                        HttpResponse {
                            status: loaded.status,
                            headers: loaded.headers.clone(),
                            body: loaded.body.clone(),
                            final_url: loaded.final_url.clone(),
                            from_cache: loaded.from_cache,
                            version: loaded.version.clone(),
                            redirects: loaded.redirects.clone(),
                        },
                        cors_msg,
                    );
                    if !other_keep.contains(&req.url) {
                        if let Some(map) = self.script_sources.get_mut(&active_ctx) {
                            map.remove(&req.url);
                        }
                    }
                    continue;
                }
            }
            match result {
                Ok(loaded) => match req.kind {
                    ResourceKind::Stylesheet => {
                        let css = loaded.decoded_text(false);
                        // M47 Phase 3: byte size is the source
                        // CSS length (a lower bound on the parsed
                        // sheet's real size).
                        let css_len = css.len();
                        // M213: expand leading @imports
                        // (recursive, capped) before the sheet
                        // enters the cascade memo.
                        let sheet = self.expand_css_imports(
                            Stylesheet::parse(&css),
                            &loaded.final_url,
                            &active_ctx,
                        );
                        self.fetched_sheets
                            .entry(active_ctx.clone())
                            .or_insert_with(|| {
                                CappedMap::new(
                                    MAX_CACHED_ENTRIES_PER_CONTEXT,
                                    MAX_CACHED_BYTES_PER_CONTEXT,
                                )
                            })
                            .insert(req.url.clone(), sheet, css_len);
                        // M239: live CSSOM state on the owner
                        // <link> node(s).
                        self.populate_link_states_for_url(
                            &req.url,
                            &css,
                            &loaded.final_url,
                            &loaded.headers,
                            &doc_url,
                        );
                        self.loaded_resources.push(loaded);
                    }
                    ResourceKind::Script => {
                        let src = loaded.decoded_text(false);
                        // M47 Phase 3: byte size is the source
                        // JS length.
                        let src_len = src.len();
                        self.script_sources
                            .entry(active_ctx.clone())
                            .or_insert_with(|| {
                                CappedMap::new(
                                    MAX_CACHED_ENTRIES_PER_CONTEXT,
                                    MAX_CACHED_BYTES_PER_CONTEXT,
                                )
                            })
                            .insert(req.url.clone(), src, src_len);
                        self.loaded_resources.push(loaded);
                    }
                    ResourceKind::Image => unreachable!("batch 1 has no images"),
                },
                Err(err) => {
                    // M144 item 1: CORS-before-MIME (§2.7) on the
                    // entry path — mirror the import path's Err arm:
                    // a loader error that carries its response (404 /
                    // `BadContentType` / `TooLarge`) is CORS-checked
                    // on that response; a CORS failure replaces the
                    // loader log's reason for this URL with the CORS
                    // message (ONE entry, response kept — the entry's
                    // surface IS the loader's error list, there is no
                    // JS surface to replace). On CORS pass the
                    // original error stands. Classic scripts
                    // (`module_credentials: None`) are never checked,
                    // and a response-less failure (no `http_response`)
                    // cannot be CORS-checked. Js-only, as above.
                    #[cfg(feature = "js")]
                    if let (Some(mode), Some(resp)) =
                        (req.module_credentials, &err.http_response)
                    {
                        if let Err(cors_msg) = veyra_js::cors_check_module_fetch(
                            &req.referrer,
                            mode,
                            &resp.redirects,
                            &resp.final_url,
                            &resp.headers,
                        ) {
                            self.active_loader()
                                .borrow_mut()
                                .replace_error_reason(&req.url, cors_msg);
                        }
                    }
                    // M94: a failed re-fetch must not leave the
                    // previous entry behind — pre-M94 the
                    // whole-map remove wiped it, so a 404 (e.g.
                    // a hook override) un-applied the sheet and
                    // a failed script did not run stale. Evict
                    // unless another live tab in this context
                    // still references the URL.
                    if !other_keep.contains(&req.url) {
                        match req.kind {
                            ResourceKind::Stylesheet => {
                                if let Some(map) =
                                    self.fetched_sheets.get_mut(&active_ctx)
                                {
                                    map.remove(&req.url);
                                }
                            }
                            ResourceKind::Script => {
                                if let Some(map) =
                                    self.script_sources.get_mut(&active_ctx)
                                {
                                    map.remove(&req.url);
                                }
                            }
                            ResourceKind::Image => {
                                unreachable!("batch 1 has no images")
                            }
                        }
                    }
                } // recorded in the loader's errors
            }
        }
        // M213: inline <style> @imports fetched before the
        // first style pass so they cascade in position.
        self.expand_inline_style_imports(&doc_url, &active_ctx);
        // Images need the first style pass (background-image URLs
        // live in computed styles).
        // M72: style phase (first `computed_styles` pass).
        let style_t0 = Instant::now();
        let styles = self.computed_styles().clone();
        self.nav_timing_record(NavPhase::Style, style_t0.elapsed());
        // M46: join the preload thread HERE — after
        // `computed_styles`, before batch 2 reads the cache. The
        // preload has had (parse + batch 1 + style, ~2.2 s) to
        // finish its ~2.6 s batch, so the join waits only for its
        // tail; batch 2 (`load_images`) then reads warm cache
        // entries instead of re-fetching. (On an early return
        // above, the taken handle's `Drop` already joined.)
        // M72: preload-join phase (wait for the forked thread's tail).
        let join_t0 = Instant::now();
        if let Some(handle) = preload.as_mut() {
            handle.join();
        }
        self.nav_timing_record(NavPhase::PreloadJoin, join_t0.elapsed());
        // M72: batch 2 phase (whole `load_images` call).
        let images_t0 = Instant::now();
        let bg_errors = self.load_images(&styles, &doc_url, &requests);
        self.nav_timing_record(NavPhase::ImagesTotal, images_t0.elapsed());
        // Errors: collect errors first (document order), then the
        // loader's errors, then background-image collect errors.
        self.resource_errors.extend(collect_errors);
        self.resource_errors
            .extend(self.active_loader().borrow().errors().iter().cloned());
        self.resource_errors.extend(bg_errors);
        // Watermark for run_scripts: module imports may add loader
        // errors later, and only those are synced then.
        self.resource_errors_synced = self.active_loader().borrow().errors().len();
        // Decoded sizes into layout, decoded pixels into paint.
        self.apply_image_sizes();
        // M211: seed dynamic-load bookkeeping with the static
        // elements just loaded/queued to run — anything JS
        // creates or re-points from here on is dynamic.
        self.scan_dynamic_loads(true);
    }

    /// No subresource loading without the `resources` feature.
    /// (Drop any preload handle — none can exist with the feature
    /// off, but the handle's `Drop` joins its thread, so this is
    /// the safety net if that ever changes.)
    #[cfg(not(feature = "resources"))]
    fn load_subresources(&mut self) {
        drop(self.preload.take());
    }

    /// Fetch + decode the document's images: `<img src>` requests
    /// (already collected) plus `background-image` requests from
    /// the first style pass. A fetched image that fails to decode
    /// is recorded as a failure (it does not join
    /// `loaded_resources`). Returns background-image collect
    /// errors (unresolvable URLs).
    #[cfg(feature = "resources")]
    fn load_images(
        &mut self,
        styles: &StyleMap,
        doc_url: &str,
        requests: &[ResourceRequest],
    ) -> Vec<ResourceError> {
        // M42: background images are fetched in the ACTIVE
        // tab's context (the requests already carry it, but the
        // collector needs it too).
        // M213: background-image URLs resolve against the
        // document base URL as well.
        let bg_base = self
            .browser
            .active_tab()
            .document
            .as_ref()
            .map(|doc| document_base_url(doc, doc_url))
            .unwrap_or_else(|| doc_url.to_string());
        let (mut bg_requests, bg_errors) =
            collect_background_images(styles, &bg_base, &self.active_context_id());
        // A URL already loaded as an <img> is not fetched again as
        // a background image (the decoded pixels are shared).
        let loaded_urls: std::collections::HashSet<String> = self
            .loaded_resources
            .iter()
            .filter(|r| r.kind == ResourceKind::Image)
            .map(|r| r.url.clone())
            .collect();
        bg_requests.retain(|r| !loaded_urls.contains(&r.url));
        // Batch 2 (M44): <img> + background images CONCURRENTLY,
        // applied in the old chain order (images in document
        // order first, then background images).
        let batch2: Vec<ResourceRequest> = requests
            .iter()
            .filter(|r| r.kind == ResourceKind::Image)
            .cloned()
            .chain(bg_requests)
            .collect();
        // M47 Phase 3: evict decoded images the current document
        // does not need, oldest-first, down to the byte cap —
        // BEFORE batch 2 fetches, so the new images land in a
        // cache with room. The current document's own images
        // (batch 2 URLs) are protected: evicting them would blank
        // images on the page being loaded. Images the current
        // page alone pushes over the cap stay until the next
        // navigation (display correctness wins over the cap).
        let protected: std::collections::HashSet<(String, String)> = batch2
            .iter()
            .map(|r| (r.context_id.clone(), r.url.clone()))
            .collect();
        self.image_cache
            .borrow_mut()
            .evict_except(&protected, IMAGE_CACHE_MAX_BYTES);
        // M72: batch 2 wire-fetch phase (inside `load_images`).
        let batch2_t0 = Instant::now();
        let batch2_results = self.fetch_many_logged(&batch2);
        self.nav_timing_record(NavPhase::SubresourceBatch2, batch2_t0.elapsed());
        // M54: record every batch-2 image outcome in the tab's
        // image-state map (keyed by the request URL — the same
        // absolute URL the JS `src` getter resolves to), so
        // `complete` / `naturalWidth` / `naturalHeight` read
        // real load state. BOTH outcomes are recorded: a decode
        // success is `Loaded` (with the intrinsic size from the
        // image cache), a fetch failure OR a decode failure is
        // `Failed` (`complete` is still `true`, natural size 0).
        // A URL that never appears here (no `<img>` carried it,
        // or the `src` was set after load) stays absent — and
        // `complete` reads `false` for it. Cache hits still flow
        // through the `Ok` arm (`fetch_many` serves them), so a
        // re-navigation records `Loaded` again.
        let image_states = self.tab_js().image_states.clone();
        for (req, result) in batch2.iter().zip(batch2_results) {
            match result {
                Ok(loaded) => {
                    let content_type = loaded.content_type.clone();
                    // M42: the decoded image is cached under the
                    // request's context (its cookies may have
                    // changed the bytes).
                    // Bind the result first: a `borrow_mut()`
                    // temporary in the match scrutinee would
                    // live across the arms, and the Ok arm
                    // borrows the cache again for the size.
                    let cached = {
                        let mut cache = self.image_cache.borrow_mut();
                        cache_loaded_image(&mut cache, &req.context_id, &loaded, &content_type)
                    };
                    match cached {
                        Ok(()) => {
                            self.loaded_resources.push(loaded);
                            let size = self
                                .image_cache
                                .borrow()
                                .intrinsic_size(&req.context_id, &req.url)
                                .unwrap_or((0, 0));
                            image_states
                                .borrow_mut()
                                .insert(req.url.clone(), ImageState::Loaded(size.0, size.1));
                        }
                        Err(err) => {
                            self.active_loader().borrow_mut().record_error(err);
                            image_states
                                .borrow_mut()
                                .insert(req.url.clone(), ImageState::Failed);
                        }
                    }
                }
                Err(_) => {
                    // recorded in the loader's errors
                    image_states
                        .borrow_mut()
                        .insert(req.url.clone(), ImageState::Failed);
                }
            }
        }
        bg_errors
    }

    /// Feed decoded image sizes into layout (intrinsic sizes,
    /// keyed by DOM-node pointer) and decoded pixels into paint
    /// (absolute URL → image, resolved against the document URL).
    /// Images already in the cache from an earlier navigation are
    /// reused without fetching again.
    #[cfg(feature = "resources")]
    fn apply_image_sizes(&mut self) {
        let Some(doc) = self.browser.active_tab().document.as_ref() else {
            return;
        };
        let doc_url = doc
            .url
            .clone()
            .unwrap_or_else(|| "about:blank".to_string());
        // M42: intrinsic sizes and pixels come from the ACTIVE
        // tab's context only.
        let ctx = self.active_context_id();
        let mut sizes: HashMap<usize, (u32, u32)> = HashMap::new();
        for node in descendants_inclusive(&doc.root) {
            // M56: an <input type=image> feeds its decoded size
            // into the same map as an <img> (one shared
            // `is_image_element` predicate — see veyra-dom).
            if !node.borrow().is_image_element() {
                continue;
            }
            // M213: intrinsic size keys on the chosen srcset
            // candidate resolved against <base href>.
            let vp = veyra_css::Viewport::new(self.layout_engine.viewport.width, self.layout_engine.viewport.height);
            let Some(src) = img_element_source_url(&node, self.layout_engine.viewport.width, self.device_pixel_ratio(), &|m| veyra_css::media_query_applies(m, &vp)) else {
                continue;
            };
            let resolved = parse_url(&document_base_url(doc, &doc_url))
                .ok()
                .and_then(|b| b.resolve(&src).ok())
                .map(|u| u.to_display())
                .or_else(|| parse_url(&src).ok().map(|u| u.to_display()));
            if let Some(url) = resolved {
                if let Some(size) = self.image_cache.borrow().intrinsic_size(&ctx, &url) {
                    sizes.insert(Rc::as_ptr(&node) as *const () as usize, size);
                }
            }
        }
        self.layout_engine.set_intrinsic_sizes(sizes);
        self.paint_engine.set_images(self.image_cache.borrow().entries_for(&ctx));
        // M213: paint resolves image URLs against the
        // document base URL, not the raw document URL.
        self.paint_engine
            .set_base_url(Some(document_base_url(doc, &doc_url)));
        self.paint_engine.set_device_pixel_ratio(self.device_pixel_ratio());
    }

    /// Resources loaded for the current document (successes only).
    pub fn loaded_resources(&self) -> &[LoadedResource] {
        &self.loaded_resources
    }

    /// Resources that failed or were skipped for the current
    /// document (collect errors first, then loader errors).
    pub fn resource_errors(&self) -> &[ResourceError] {
        &self.resource_errors
    }

    /// Loader statistics for the current document load
    /// (requested / loaded / failed / from-cache / bytes).
    pub fn resource_stats(&self) -> ResourceStats {
        self.active_loader().borrow().stats().clone()
    }

    /// Per-document resource count cap (default 64). Further
    /// resources are skipped with reason `TooManyResources`.
    pub fn set_max_resources(&mut self, n: usize) {
        self.loader_max_resources = n;
        for loader in self.resource_loaders.borrow().values() {
            loader.borrow_mut().set_max_resources(n);
        }
    }

    /// Per-resource byte cap (default 5 MiB). A larger resource is
    /// refused with reason `TooLarge`.
    pub fn set_max_resource_bytes(&mut self, n: usize) {
        self.loader_max_bytes_per_resource = n;
        for loader in self.resource_loaders.borrow().values() {
            loader.borrow_mut().set_max_bytes_per_resource(n);
        }
    }

    /// Clear browsing data: HTTP cache + cookies, the image cache,
    /// and the current document's resource records. The page
    /// re-renders without images (placeholders) until the next
    /// load. Per-document loader stats are reset too.
    pub fn clear_data(&mut self) {
        self.http_client.borrow_mut().clear_data();
        self.image_cache.borrow_mut().clear();
        for loader in self.resource_loaders.borrow().values() {
            loader.borrow_mut().reset();
        }
        self.fetched_sheets.clear();
        self.script_sources.clear();
        // M49: all Web Storage areas.
        self.storage_maps.borrow_mut().clear();
        // M51: all IndexedDB databases.
        self.idb_maps.borrow_mut().clear();
        // M203 A200-M4: clipboard text + writer attribution
        // in every context (grants are automation config and
        // survive; `reset_permissions` clears those). The
        // store contents are cleared in place because live
        // runtimes hold the same `Rc`.
        for store in self.clipboard_stores.values() {
            store.borrow_mut().clear();
        }
        self.loaded_resources.clear();
        self.resource_errors.clear();
        self.layout_engine
            .set_intrinsic_sizes(HashMap::new());
        self.paint_engine.set_images(HashMap::new());
        self.paint_engine.set_base_url(None);
        // M85: canvases re-render blank until the page draws
        // again (same "re-renders without" rule as images).
        self.canvas_tab = None;
        self.paint_engine.set_canvas_bitmaps(HashMap::new());
        self.mark_style_dirty();
    }

    /// Number of cached external stylesheets across all
    /// browser contexts (M47 Phase 3: diagnostic for the
    /// per-context caps).
    pub fn cached_sheet_count(&self) -> usize {
        self.fetched_sheets.values().map(|m| m.len()).sum()
    }

    /// Number of cached external scripts across all browser
    /// contexts (M47 Phase 3: diagnostic for the per-context
    /// caps).
    pub fn cached_script_count(&self) -> usize {
        self.script_sources.values().map(|m| m.len()).sum()
    }

    /// Caller-measured source bytes of cached external
    /// stylesheets across all browser contexts (M47 Phase 3:
    /// diagnostic for the per-context byte caps).
    pub fn cached_sheet_bytes(&self) -> usize {
        self.fetched_sheets.values().map(|m| m.bytes()).sum()
    }

    /// Caller-measured source bytes of cached external scripts
    /// across all browser contexts (M47 Phase 3: diagnostic
    /// for the per-context byte caps).
    pub fn cached_script_bytes(&self) -> usize {
        self.script_sources.values().map(|m| m.bytes()).sum()
    }

    pub fn document_title(&self) -> String {
        self.browser.active_tab().title.clone()
    }

    pub fn outer_html(&self) -> Option<String> {
        self.browser
            .active_tab()
            .document
            .as_ref()
            .map(|doc| doc.outer_html())
    }

    pub fn text_content(&self) -> Option<String> {
        self.browser
            .active_tab()
            .document
            .as_ref()
            .map(|doc| doc.text_content())
    }

    pub fn browser(&self) -> &CoreBrowser {
        &self.browser
    }

    pub fn browser_mut(&mut self) -> &mut CoreBrowser {
        &mut self.browser
    }

    /// Recompute styles after direct DOM mutation (see
    /// `mark_styles_dirty`); returns the fresh style map.
    pub fn recompute_styles(&mut self) -> &StyleMap {
        self.mark_style_dirty();
        self.computed_styles()
    }

    /// Style version: bumped by `StyleEngine::compute` on every
    /// real recompute (M12 Fase B — tests use it to prove a
    /// media-free resize does NOT recompute styles).
    pub fn style_version(&self) -> u64 {
        self.style_engine.version
    }

    /// Resize the viewport (M12 Fase B). A no-op when the size
    /// is unchanged (no dirty flag, no style recompute, no JS
    /// update). Otherwise layout is always dirtied; styles are
    /// dirtied ONLY when the document has media-dependent rules
    /// (`StyleEngine::set_viewport` decides, via the probe in
    /// `sheets_are_media_dependent`); paint/compositor follow
    /// the existing dirty chain. `window.innerWidth` /
    /// `innerHeight` are updated so the next script sees the
    /// new size. No `resize`/`orientationchange` events are
    /// fired — that event system does not exist yet.
    pub fn resize(&mut self, width: f32, height: f32) {
        if self.layout_engine.viewport.width == width
            && self.layout_engine.viewport.height == height
        {
            return;
        }
        self.apply_viewport(width, height);
        if self.style_engine.is_dirty() {
            self.mark_style_dirty();
        } else {
            self.mark_layout_dirty();
        }
    }

    /// Set the emulated color scheme for `prefers-color-scheme`
    /// (CDP `Emulation.setEmulatedMedia`, M21). A change marks
    /// styles dirty unconditionally — a media rule may flip — so
    /// the next `layout()` recomputes them (a no-op when the
    /// scheme is unchanged, and harmless with no document
    /// loaded). The layout viewport size is untouched.
    pub fn set_color_scheme(&mut self, scheme: ColorScheme) {
        self.media_base_scheme = scheme;
        self.sync_active_media();
        if self.color_scheme == scheme {
            let vp = self.viewport();
            self.apply_viewport(vp.width, vp.height);
            return;
        }
        self.color_scheme = scheme;
        let vp = self.viewport();
        self.apply_viewport(vp.width, vp.height);
        self.mark_style_dirty();
    }

    /// Set the emulated reduced-motion preference for
    /// `prefers-reduced-motion` (CDP `Emulation.setEmulatedMedia`,
    /// M21). Same dirtying contract as `set_color_scheme`.
    pub fn set_reduced_motion(&mut self, preference: ReducedMotion) {
        self.media_base_motion = preference;
        self.sync_active_media();
        if self.reduced_motion == preference {
            let vp = self.viewport();
            self.apply_viewport(vp.width, vp.height);
            return;
        }
        self.reduced_motion = preference;
        let vp = self.viewport();
        self.apply_viewport(vp.width, vp.height);
        self.mark_style_dirty();
    }

    /// Current viewport in CSS px — the size `layout()` uses when
    /// called without an explicit size. Added in M21 for the
    /// DevTools server, whose screenshots capture the current
    /// viewport (no `Emulation.setDeviceMetricsOverride` in M21).
    pub fn viewport(&self) -> LayoutSize {
        self.layout_engine.viewport
    }

    /// Layout metrics (M25): viewport + scrollable content size,
    /// both in CSS px. Like `paint()`, this lays out first when
    /// dirty — never a stale tree. Read-only against the
    /// document: no viewport change, no navigation, no JS.
    pub fn layout_metrics(&mut self) -> LayoutMetrics {
        let (w, h) = (
            self.layout_engine.viewport.width,
            self.layout_engine.viewport.height,
        );
        let _ = self.layout(w, h);
        let viewport = self.viewport();
        let content_size = self
            .layout_tree()
            .and_then(|tree| tree.root.as_ref())
            .map(|root| root.overflow_size)
            .unwrap_or(viewport);
        // M88: the document scroll offset, from the active
        // tab's scroll maps (populated by `layout()` just
        // above). No runtime → no scrolls exist → (0, 0).
        let scroll = self
            .tab_js_ref(self.browser.active_tab().id)
            .and_then(|tab| tab.runtime_ref())
            .map(|rt| {
                let (x, y) = rt.scroll_maps().doc_offset.get();
                LayoutPoint::new(x, y)
            })
            .unwrap_or(LayoutPoint::new(0.0, 0.0));
        LayoutMetrics {
            viewport,
            content_size,
            scroll,
        }
    }

    /// Set the viewport everywhere it lives — layout engine,
    /// style engine, JS runtime — without touching any dirty
    /// flag. `layout()` calls this before `computed_styles()`
    /// so a direct `layout(w, h)` with a new size behaves
    /// identically to `resize(w, h)` followed by `layout()`.
    ///
    /// M41: the viewport is a GLOBAL setting, so it is pushed
    /// to EVERY live runtime (a background tab's `window.innerWidth`
    /// must track a resize too — the M38 `set_max_script_bytes`
    /// class of latent bug).
    fn apply_viewport(&mut self, width: f32, height: f32) {
        self.layout_engine.viewport = LayoutSize::new(width, height);
        let _ = self.style_engine.set_viewport(
            Viewport::new(width, height)
                .with_color_scheme(self.color_scheme)
                .with_reduced_motion(self.reduced_motion),
        );
        let tab_media: Vec<(u64, ColorScheme, ReducedMotion)> = self
            .browser
            .tabs()
            .iter()
            .map(|t| {
                let resolved = self
                    .emulation
                    .borrow()
                    .resolve(Some(t.id), &t.browser_context_id);
                let (scheme, motion) = self.effective_media(&resolved);
                (t.id, scheme, motion)
            })
            .collect();
        for (tab_id, tab) in self.js_runtimes.iter_mut() {
            if tab.style_live.viewport.get() != (width, height) {
                tab.style_live.viewport.set((width, height));
                tab.style_live.layout_pending.set(true);
            }
            if let Some(mut rt) = tab.runtime_mut() {
                rt.set_viewport(width, height);
                // M232/M250: matchMedia preferences, per tab
                // (BiDi override over the CDP base).
                let (scheme, motion) = tab_media
                    .iter()
                    .find(|(id, _, _)| id == tab_id)
                    .map(|(_, s, m)| (*s, *m))
                    .unwrap_or((self.color_scheme, self.reduced_motion));
                rt.set_media_preferences(scheme, motion);
            }
        }
    }

    /// Lay out the active document at `viewport_width` ×
    /// `viewport_height` (CSS px) with the fallback text measurer.
    /// Recomputes styles first if they are dirty (at most once per
    /// call); the layout tree is cached and rebuilt only when the
    /// document, the style version, the viewport, or the dirty flag
    /// changed.
    pub fn layout(&mut self, viewport_width: f32, viewport_height: f32) -> &LayoutTree {
        self.layout_with_measurer(viewport_width, viewport_height, &FallbackMeasurer)
    }

    /// Like `layout()`, with an explicit text measurer.
    pub fn layout_with_measurer(
        &mut self,
        viewport_width: f32,
        viewport_height: f32,
        measurer: &dyn TextMeasurer,
    ) -> &LayoutTree {
        // Set the viewport BEFORE styles: a media-dependent
        // document must be compiled against the new size, and a
        // media-free one must keep its cached styles.
        self.apply_viewport(viewport_width, viewport_height);
        // Refresh styles first; the borrow ends at the statement.
        let _ = self.computed_styles();
        // M35: the geometry map (for `getBoundingClientRect`) is
        // refreshed only when the tree was actually rebuilt —
        // a cached layout leaves the map alone. The map lives in
        // the ACTIVE tab's `TabJs` (M41) — clone its Rc first.
        // M88: the same trigger refreshes the scroll info
        // (offsets preserved across rebuilds, clamped to the
        // new maxima) and recomputes the `adjust` map from the
        // tree. Read-only lookup (`tab_js_ref`) — no runtime
        // is minted here; a tab with no runtime has no maps.
        let geometry_map = self.tab_js().geometry_map.clone();
        let style_live = self.tab_js().style_live.clone();
        let scroll_maps = self
            .tab_js_ref(self.browser.active_tab().id)
            .and_then(|tab| tab.runtime_ref())
            .map(|rt| rt.scroll_maps());
        let layout_count_before = self.layout_engine.layout_count;
        let layout_shared = self.rendering_shared.get(&self.active_context_id()).cloned();
        if self.browser.active_tab().document.is_none() || self.style_map.is_none() {
            return &self.fallback_tree;
        }
        // Disjoint field borrows: the style map and the layout engine
        // are separate fields, so no StyleMap clone is needed.
        let Engine { browser, style_engine, style_map, layout_engine, fallback_tree, .. } = self;
        let doc = browser.active_tab().document.as_ref().unwrap();
        let styles = style_map.as_ref().unwrap();
        let version = style_engine.version;
        // The `layout()` return value is dropped at the end of
        // this statement (ending its mutable reborrow), so the
        // count can be read right after; the tree is re-borrowed
        // via `tree()` below. Returning the `layout()` value
        // directly would keep `layout_engine` borrowed and make
        // the count unreadable (E0503).
        let layout_t0 = Instant::now();
        let _ = layout_engine.layout(doc, styles, version, measurer);
        let layout_elapsed = layout_t0.elapsed();
        let tree = layout_engine.tree().unwrap_or(fallback_tree);
        if layout_engine.layout_count != layout_count_before {
            if let Some(shared) = &layout_shared { shared.add_cpu(layout_elapsed); }
            style_live.layout_pending.set(false);
            crate::dom::refresh_geometry_map(&geometry_map, tree);
            if let Some(maps) = &scroll_maps {
                let viewport = (
                    layout_engine.viewport.width,
                    layout_engine.viewport.height,
                );
                crate::dom::refresh_scroll_info(maps, tree, &doc.root, viewport);
            }
        }
        // M184: child frame geometry (frame-local rects merged
        // into the same map). Runs on every layout() while
        // frames exist — child loads/mutations do not dirty the
        // top tree, so gating on the top rebuild would leave
        // stale/absent child rects.
        self.layout_frames(measurer);
        // M223: @container size feedback. Container queries
        // are evaluated during style computation, but container
        // sizes are layout output — so after a layout pass,
        // feed the laid-out content-box sizes of container
        // elements back into the style engine; when they moved,
        // recompute styles and relayout exactly once (guarded,
        // no oscillation loop). The definite-px fallback covers
        // the pre-layout pass for explicitly sized containers.
        if !self.container_feedback && self.style_engine.has_container_rules() {
            let mut sizes: HashMap<usize, (f32, f32)> = HashMap::new();
            if let Some(root) = self.layout_engine.tree().and_then(|t| t.root.as_ref()) {
                fn collect(
                    node: &veyra_layout::LayoutNode,
                    out: &mut HashMap<usize, (f32, f32)>,
                ) {
                    if let Some(dom) = &node.node {
                        let ctype = node
                            .style
                            .get(PropertyId::ContainerType)
                            .map(|v| v.to_css())
                            .unwrap_or_default();
                        if ctype == "inline-size" || ctype == "size" {
                            out.insert(
                                Rc::as_ptr(dom) as usize,
                                (node.box_model.content.width, node.box_model.content.height),
                            );
                        }
                    }
                    for child in &node.children {
                        collect(child, out);
                    }
                }
                collect(root, &mut sizes);
            }
            if self.style_engine.set_container_sizes(sizes) {
                self.container_feedback = true;
                self.mark_style_dirty();
                let _ = self.layout_with_measurer(viewport_width, viewport_height, measurer);
                self.container_feedback = false;
            }
        }
        self.layout_engine.tree().unwrap_or(&self.fallback_tree)
    }

    /// The last layout tree, if `layout()` has run at least once.
    pub fn layout_tree(&self) -> Option<&LayoutTree> {
        self.layout_engine.tree()
    }

    /// Paint the active document at the engine's current viewport:
    /// lays out first if dirty, then builds (or reuses the cached)
    /// display list. Never re-runs style or layout when clean.
    pub fn paint(&mut self) -> &DisplayList {
        let (w, h) = (
            self.layout_engine.viewport.width,
            self.layout_engine.viewport.height,
        );
        let _ = self.layout(w, h);
        // M85: re-sync the canvas-bitmap map when the active
        // tab changed since the last paint (bare tab switches
        // go through no engine hook). The snapshot is
        // whole-map: the newly-active tab's bitmaps replace the
        // old tab's, so no stale entry can paint onto a
        // same-address node after a tab closes.
        #[cfg(feature = "js")]
        {
            let active = self.browser.active_tab().id;
            if self.canvas_tab != Some(active) {
                let bitmaps = match self.js_runtimes.get_mut(&active) {
                    Some(tab) => tab
                        .runtime_mut()
                        .map(|mut runtime| runtime.canvas_bitmaps_snapshot())
                        .unwrap_or_default(),
                    None => HashMap::new(),
                };
                self.canvas_tab = Some(active);
                self.paint_engine.set_canvas_bitmaps(bitmaps);
                // Same compositor invalidation as the
                // `after_js_for` install site: a tab switch that
                // brings in bitmaps must rebuild the layers, not
                // just the display list.
                self.mark_paint_dirty();
            }
        }
        let paint_rebuild = self.layout_engine.tree()
            .map(|t| self.paint_engine.will_rebuild(t))
            .unwrap_or(true);
        let shared = self.active_rendering_shared();
        let t0 = Instant::now();
        let Engine {
            layout_engine,
            paint_engine,
            fallback_tree,
            ..
        } = self;
        let tree = layout_engine.tree().unwrap_or(fallback_tree);
        let list = paint_engine.paint(tree, &FallbackMeasurer);
        if paint_rebuild {
            rendering::RenderingShared::bump(&shared.paint_exec);
            shared.add_cpu(t0.elapsed());
        }
        list
    }

    /// Rasterize the active document at `width` × `height` and
    /// return PNG bytes. Returns `None` when the `skia` feature is
    /// off (no rasterizer — never a fake file).
    #[cfg(feature = "skia")]
    pub fn paint_png(&mut self, width: f32, height: f32) -> Option<Vec<u8>> {
        let _ = self.layout(width, height);
        let list = self.paint().clone();
        let mut rasterizer = TinySkiaRasterizer::new();
        let pixmap = rasterizer.rasterize(&list);
        let png = encode_png(&pixmap);
        self.release_lite_visual();
        Some(png)
    }

    /// No rasterizer without the `skia` feature: always `None`.
    #[cfg(not(feature = "skia"))]
    pub fn paint_png(&mut self, _width: f32, _height: f32) -> Option<Vec<u8>> {
        None
    }

    /// The cached display list, if `paint()` has run at least once.
    pub fn display_list(&self) -> Option<&DisplayList> {
        self.paint_engine.display_list()
    }

    // -----------------------------------------------------------------
    // Compositor (Milestone 5)
    // -----------------------------------------------------------------

    /// Make sure a compositor exists with layers built from the
    /// current display list + layout tree. Creates it lazily
    /// (software backend when the `skia` feature is on, null
    /// backend otherwise) and rebuilds the layers when dirty or
    /// when the viewport changed. With no document loaded the
    /// compositor is built over an empty list/tree at the engine
    /// viewport, so compositing still yields a blank frame.
    fn ensure_compositor(&mut self) {
        let _ = self.paint();
        let viewport = LayoutSize::new(
            self.layout_engine.viewport.width,
            self.layout_engine.viewport.height,
        );
        // M88: clone the active tab's scroll maps BEFORE the
        // field destructure below (a `set_content` layer rebuild
        // resets every `ScrollState` to 0 — the offsets must be
        // re-applied right after, from the maps, which survive
        // rebuilds). Read-only lookup — no runtime is minted.
        let scroll_maps = self
            .tab_js_ref(self.browser.active_tab().id)
            .and_then(|tab| tab.runtime_ref())
            .map(|rt| rt.scroll_maps());
        let Engine {
            layout_engine,
            paint_engine,
            compositor,
            compositor_dirty,
            ..
        } = self;
        let empty_tree = LayoutTree { root: None, viewport };
        let tree = layout_engine.tree().unwrap_or(&empty_tree);
        let empty_list = DisplayList::new(viewport);
        let list = match paint_engine.display_list() {
            Some(l) if l.size.width > 0.0 && l.size.height > 0.0 => l,
            _ => &empty_list,
        };
        let needs_rebuild = *compositor_dirty
            || compositor.is_none()
            || compositor
                .as_ref()
                .is_some_and(|c| c.viewport != list.size);
        if !needs_rebuild {
            return;
        }
        if compositor.is_none() {
            #[cfg(feature = "skia")]
            let backend: Box<dyn CompositorBackend> = Box::new(SoftwareBackend);
            #[cfg(not(feature = "skia"))]
            let backend: Box<dyn CompositorBackend> = Box::new(NullBackend::default());
            *compositor = Some(Compositor::new(list.size, backend));
        }
        compositor.as_mut().unwrap().set_content(list, tree);
        // M88: a layer rebuild resets every `ScrollState` to 0
        // (fresh layers). Re-apply the active tab's preserved
        // scroll offsets (the maps survive rebuilds — see
        // `refresh_scroll_info`) so a scroll survives a layout
        // rebuild, a tab switch, and a first composite after a
        // JS scroll with no compositor yet. Unchanged offsets
        // are no-ops (`set_scroll` / `set_document_scroll`
        // skip damage + frame requests when nothing moved).
        // NO separate `paint()` tab-change sync is needed: a
        // tab switch always rebuilds the layers (the display
        // list changes), so this re-apply is the one mechanism.
        if let Some(maps) = &scroll_maps {
            let compositor = compositor.as_mut().unwrap();
            for (ptr, entry) in maps.info.borrow().iter() {
                if entry.offset_x != 0.0 || entry.offset_y != 0.0 {
                    compositor.set_scroll_by_ptr(*ptr, entry.offset_x, entry.offset_y);
                }
            }
            let (dx, dy) = maps.doc_offset.get();
            if dx != 0.0 || dy != 0.0 {
                compositor.set_document_scroll(dx, dy);
            }
        }
        *compositor_dirty = false;
    }

    /// Composite one frame if the scheduler says one is due; `None`
    /// otherwise (no frame requested, or the budget has not elapsed
    /// since the last presentation). Lays out/paints first when
    /// dirty. Never re-rasterizes layers whose content did not
    /// change.
    pub fn composite(&mut self) -> Option<FrameOutput> {
        if self.active_rendering_mode().is_lite() {
            let shared = self.active_rendering_shared();
            rendering::RenderingShared::bump(&shared.paint_skipped);
            rendering::RenderingShared::bump(&shared.composite_skipped);
            return None;
        }
        self.ensure_compositor();
        let now = Instant::now();
        self.compositor.as_mut()?.composite(now)
    }

    /// Composite immediately, ignoring the scheduler.
    pub fn composite_now(&mut self) -> FrameOutput {
        let shared = self.active_rendering_shared();
        if self.active_rendering_mode().is_lite() {
            rendering::RenderingShared::bump(&shared.forced_output);
        }
        let t0 = Instant::now();
        self.ensure_compositor();
        let out = match self.compositor.as_mut() {
            Some(c) => c.composite_now(),
            None => FrameOutput {
                pixmap: Pixmap::new(1, 1),
                rasterized_layers: 0,
                rasterized_pixels: 0,
                damage: Vec::new(),
                frame_index: 0,
            },
        };
        rendering::RenderingShared::bump(&shared.composite_exec);
        shared.add_cpu(t0.elapsed());
        // Fase 3: no retained visual state in lite between outputs.
        self.release_lite_visual();
        out
    }

    /// Composite a frame at `width` × `height` and return PNG bytes.
    /// Returns `None` when the `skia` feature is off (no rasterizer
    /// — never a fake file).
    #[cfg(feature = "skia")]
    pub fn composite_png(&mut self, width: f32, height: f32) -> Option<Vec<u8>> {
        let _ = self.layout(width, height);
        let out = self.composite_now();
        Some(encode_png(&out.pixmap))
    }

    /// No rasterizer without the `skia` feature: always `None`.
    #[cfg(not(feature = "skia"))]
    pub fn composite_png(&mut self, _width: f32, _height: f32) -> Option<Vec<u8>> {
        None
    }

    /// M271: BiDi browsingContext.print — one-page PDF
    /// embedding the composited viewport raster as an RGB
    /// image XObject (stored-deflate zlib, hand-rolled, no
    /// new dependency). Page size/margins in cm (BiDi
    /// units); the raster fits inside the margins.
    /// `None` without the `skia` feature (never a fake PDF).
    #[cfg(feature = "skia")]
    pub fn print_pdf(
        &mut self,
        page_w_cm: f64,
        page_h_cm: f64,
        margin_cm: f64,
        scale: f64,
    ) -> Option<Vec<u8>> {
        let vp = self.viewport();
        let _ = self.layout(vp.width, vp.height);
        let out = self.composite_now();
        let pix = &out.pixmap;
        if pix.width == 0 || pix.height == 0 {
            return None;
        }
        // RGB rows, alpha composited over white.
        let mut rgb = Vec::with_capacity((pix.width * pix.height * 3) as usize);
        for px in pix.rgba.chunks_exact(4) {
            let a = px[3] as u32;
            for c in &px[..3] {
                rgb.push(((*c as u32 * a + 255 * (255 - a)) / 255) as u8);
            }
        }
        let stream = zlib_stored(&rgb);
        let cm_pt = 72.0 / 2.54;
        let page_w = page_w_cm * cm_pt;
        let page_h = page_h_cm * cm_pt;
        let margin = margin_cm * cm_pt;
        let avail_w = (page_w - 2.0 * margin).max(1.0);
        let avail_h = (page_h - 2.0 * margin).max(1.0);
        let fit = (avail_w / pix.width as f64)
            .min(avail_h / pix.height as f64)
            * scale;
        let img_w = pix.width as f64 * fit;
        let img_h = pix.height as f64 * fit;
        let x = margin + (avail_w - img_w) / 2.0;
        let y = page_h - margin - img_h;
        let content = format!(
            "q {img_w:.2} 0 0 {img_h:.2} {x:.2} {y:.2} cm /Im0 Do Q\n"
        );
        let mut pdf: Vec<u8> = Vec::new();
        let mut offsets: Vec<usize> = Vec::new();
        pdf.extend_from_slice(b"%PDF-1.4\n");
        let mut obj = |pdf: &mut Vec<u8>, body: &[u8]| {
            offsets.push(pdf.len());
            pdf.extend_from_slice(format!("{} 0 obj\n", offsets.len()).as_bytes());
            pdf.extend_from_slice(body);
            pdf.extend_from_slice(b"\nendobj\n");
        };
        obj(&mut pdf, b"<< /Type /Catalog /Pages 2 0 R >>");
        obj(&mut pdf, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
        obj(
            &mut pdf,
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {page_w:.2} {page_h:.2}]                  /Resources << /XObject << /Im0 5 0 R >> >> /Contents 4 0 R >>"
            )
            .as_bytes(),
        );
        let mut c = format!("<< /Length {} >>\nstream\n", content.len()).into_bytes();
        c.extend_from_slice(content.as_bytes());
        c.extend_from_slice(b"endstream");
        obj(&mut pdf, &c);
        let mut im = format!(
            "<< /Type /XObject /Subtype /Image /Width {} /Height {}              /ColorSpace /DeviceRGB /BitsPerComponent 8              /Filter /FlateDecode /Length {} >>\nstream\n",
            pix.width,
            pix.height,
            stream.len()
        )
        .into_bytes();
        im.extend_from_slice(&stream);
        im.extend_from_slice(b"\nendstream");
        obj(&mut pdf, &im);
        let xref = pdf.len();
        pdf.extend_from_slice(
            format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1).as_bytes(),
        );
        for off in &offsets {
            pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
        }
        pdf.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                offsets.len() + 1
            )
            .as_bytes(),
        );
        Some(pdf)
    }

    #[cfg(not(feature = "skia"))]
    pub fn print_pdf(
        &mut self,
        _page_w_cm: f64,
        _page_h_cm: f64,
        _margin_cm: f64,
        _scale: f64,
    ) -> Option<Vec<u8>> {
        None
    }

    /// Composite a frame and return PNG bytes of the `clip` region
    /// only (M26). The clip is intersected with the viewport
    /// BEFORE rasterizing: a clip entirely outside the viewport
    /// errors without wasting a frame. The crop itself is a real
    /// row-copy out of the composited pixmap — not a
    /// decode/re-encode of the PNG, and never "ignore the clip".
    /// `Err` = clip outside the viewport. Returns `None` when the
    /// `skia` feature is off (the clip is still validated first).
    #[cfg(feature = "skia")]
    pub fn composite_png_clipped(
        &mut self,
        width: f32,
        height: f32,
        clip: ClipRect,
    ) -> Result<Option<Vec<u8>>, String> {
        let vp_w = width.max(0.0) as u32;
        let vp_h = height.max(0.0) as u32;
        let region = clip
            .intersect_viewport(vp_w, vp_h)
            .ok_or_else(|| "clip is outside the viewport".to_string())?;
        let _ = self.layout(width, height);
        let out = self.composite_now();
        // The pixmap is viewport-sized (dsf is always 1); clamp
        // defensively against its real bounds — a 1x1 fallback
        // pixmap (no compositor) can only shrink the region,
        // never grow it.
        let region = region
            .intersect_viewport(out.pixmap.width, out.pixmap.height)
            .ok_or_else(|| "clip is outside the viewport".to_string())?;
        let mut cropped = Pixmap::new(region.width, region.height);
        let dst_stride = (region.width as usize) * 4;
        for row in 0..region.height as usize {
            let src_start = ((region.y as usize + row) * out.pixmap.width as usize
                + region.x as usize)
                * 4;
            let dst_start = row * dst_stride;
            cropped.rgba[dst_start..dst_start + dst_stride]
                .copy_from_slice(&out.pixmap.rgba[src_start..src_start + dst_stride]);
        }
        Ok(Some(encode_png(&cropped)))
    }

    /// No rasterizer without the `skia` feature: always `Ok(None)`
    /// — but the clip is still validated against the viewport
    /// first, so an outside clip errors identically in both
    /// builds instead of silently succeeding.
    #[cfg(not(feature = "skia"))]
    pub fn composite_png_clipped(
        &mut self,
        width: f32,
        height: f32,
        clip: ClipRect,
    ) -> Result<Option<Vec<u8>>, String> {
        let vp_w = width.max(0.0) as u32;
        let vp_h = height.max(0.0) as u32;
        clip.intersect_viewport(vp_w, vp_h)
            .ok_or_else(|| "clip is outside the viewport".to_string())?;
        Ok(None)
    }

    /// M224 screencast frame: composite the viewport, downscale
    /// (nearest-neighbour, aspect preserved) to fit `max_width` x
    /// `max_height` when either is set, encode PNG. Returns
    /// (png, frame_width, frame_height). `None` when `skia` off.
    #[cfg(feature = "skia")]
    pub fn screencast_png(
        &mut self,
        max_width: Option<u32>,
        max_height: Option<u32>,
    ) -> Option<(Vec<u8>, u32, u32)> {
        let vp = self.viewport();
        let _ = self.layout(vp.width, vp.height);
        let out = self.composite_now();
        let src = &out.pixmap;
        let mut scale = 1.0f64;
        if let Some(mw) = max_width.filter(|&w| w > 0) {
            scale = scale.min(mw as f64 / src.width.max(1) as f64);
        }
        if let Some(mh) = max_height.filter(|&h| h > 0) {
            scale = scale.min(mh as f64 / src.height.max(1) as f64);
        }
        if scale >= 1.0 {
            return Some((encode_png(src), src.width, src.height));
        }
        let dw = ((src.width as f64 * scale).floor() as u32).max(1);
        let dh = ((src.height as f64 * scale).floor() as u32).max(1);
        let mut dst = Pixmap::new(dw, dh);
        for y in 0..dh {
            let sy = (y as u64 * src.height as u64 / dh as u64) as usize;
            for x in 0..dw {
                let sx = (x as u64 * src.width as u64 / dw as u64) as usize;
                let si = (sy * src.width as usize + sx) * 4;
                let di = (y as usize * dw as usize + x as usize) * 4;
                dst.rgba[di..di + 4].copy_from_slice(&src.rgba[si..si + 4]);
            }
        }
        Some((encode_png(&dst), dw, dh))
    }

    #[cfg(not(feature = "skia"))]
    pub fn screencast_png(
        &mut self,
        _max_width: Option<u32>,
        _max_height: Option<u32>,
    ) -> Option<(Vec<u8>, u32, u32)> {
        None
    }

    /// Scroll a scrollable container by DOM node (M88: now
    /// the shared funnel for the CLI `scroll` command, CDP
    /// `DOM.scrollIntoViewIfNeeded`, and CDP/BiDi wheel —
    /// see `apply_scroll`). Returns true when the scroll
    /// request is in effect (clamped): the maps' answer when
    /// a runtime exists (the node is scrollable, or is the
    /// document element), else the compositor's. Never
    /// re-rasterizes a container scroll; a document scroll
    /// re-renders the root layer windowed (M88 design).
    pub fn scroll_node(&mut self, node: &NodeRef, x: f32, y: f32) -> bool {
        self.apply_scroll(node, x, y)
    }

    /// Scroll one node to `(x, y)` (M88): update the tab's
    /// shared scroll maps (so JS reads agree) AND the
    /// compositor, in one call. The document element routes
    /// to the document scroll; anything else to its scroll
    /// layer. With a runtime the maps clamp and the
    /// compositor applies the CLAMPED values; without one
    /// (no JS ever ran — the CLI path) the compositor clamps
    /// against the layer's `ScrollState` / `doc_max`. The
    /// maps' answer wins when a runtime exists; the
    /// compositor's otherwise. The JS `ScrollHook` does NOT
    /// call this — it writes the maps directly and the
    /// compositor sync is the `after_js_for` drain (one
    /// `ensure_compositor` per script, not per scroll call).
    pub fn apply_scroll(&mut self, node: &NodeRef, x: f32, y: f32) -> bool {
        let active = self.browser.active_tab().id;
        let doc_root = self
            .browser
            .active_tab()
            .document
            .as_ref()
            .map(|doc| doc.root.clone());
        let is_doc_el = doc_root
            .as_ref()
            .map(|root| veyra_js::is_document_element(node, root))
            .unwrap_or(false);
        // Shared maps first (the JS-visible truth), when a
        // runtime exists. The maps clamp; the compositor below
        // applies the clamped values.
        let mut maps_answer: Option<bool> = None;
        let mut clamped = (x, y);
        if let Some(root) = &doc_root {
            if let Some(maps) = self
                .js_runtimes
                .get(&active)
                .and_then(|tab| tab.runtime_ref())
                .map(|rt| rt.scroll_maps())
            {
                maps_answer = Some(veyra_js::apply_scroll(&maps, root, node, x, y));
                clamped = if is_doc_el {
                    maps.doc_offset.get()
                } else {
                    maps.info
                        .borrow()
                        .get(&(Rc::as_ptr(node) as usize))
                        .map(|entry| (entry.offset_x, entry.offset_y))
                        .unwrap_or((x, y))
                };
            }
        }
        // M273 Fase 3: lite + scroll maps = maps are truth;
        // compositor sync deferred to next visual output
        // (ensure_compositor re-applies offsets). No alloc.
        if self.active_rendering_mode().is_lite() && maps_answer.is_some() {
            let shared = self.active_rendering_shared();
            rendering::RenderingShared::bump(&shared.paint_skipped);
            rendering::RenderingShared::bump(&shared.composite_skipped);
            self.compositor_dirty = true;
            return maps_answer.unwrap();
        }
        self.ensure_compositor();
        if is_doc_el {
            if let Some(compositor) = self.compositor.as_mut() {
                // A moved offset moves the layer clamp window:
                // mark the layers for rebuild (see the drain).
                if compositor.set_document_scroll(clamped.0, clamped.1) {
                    self.compositor_dirty = true;
                }
            }
            // No runtime: the document offset is where it was
            // asked to be, clamped — report success.
            return maps_answer.unwrap_or(true);
        }
        let compositor_answer = self
            .compositor
            .as_mut()
            .is_some_and(|c| c.set_scroll_by_node(node, clamped.0, clamped.1));
        maps_answer.unwrap_or(compositor_answer)
    }

    /// Scroll the document to `(x, y)` (M88): the wheel
    /// fallback and the `window.scrollTo` engine path. The
    /// maps clamp when a runtime exists, else the
    /// compositor's `doc_max`.
    pub fn apply_document_scroll(&mut self, x: f32, y: f32) -> bool {
        let active = self.browser.active_tab().id;
        if let Some(maps) = self
            .js_runtimes
            .get(&active)
            .and_then(|tab| tab.runtime_ref())
            .map(|rt| rt.scroll_maps())
        {
            veyra_js::apply_document_scroll(&maps, x, y);
            let (cx, cy) = maps.doc_offset.get();
            if self.active_rendering_mode().is_lite() {
                let shared = self.active_rendering_shared();
                rendering::RenderingShared::bump(&shared.paint_skipped);
                rendering::RenderingShared::bump(&shared.composite_skipped);
                self.compositor_dirty = true;
                return true;
            }
            self.ensure_compositor();
            if let Some(compositor) = self.compositor.as_mut() {
                if compositor.set_document_scroll(cx, cy) {
                    self.compositor_dirty = true;
                }
            }
            true
        } else {
            self.ensure_compositor();
            if let Some(compositor) = self.compositor.as_mut() {
                if compositor.set_document_scroll(x, y) {
                    self.compositor_dirty = true;
                }
            }
            true
        }
    }

    /// Wheel-scroll the innermost scrollable ancestor under
    /// the viewport point `(x, y)` by `(delta_x, delta_y)`
    /// (M88 — the CDP `mouseWheel` + BiDi wheel path).
    /// Positive `delta_y` scrolls DOWN (content moves up).
    /// Hit-tests the point, walks up to the first scrollable
    /// ancestor (a container, else the document), and scrolls
    /// it by the deltas. A point over no element scrolls the
    /// document. Always succeeds (Chrome does not error when
    /// nothing scrolls); returns true when an offset actually
    /// moved.
    pub fn wheel_scroll(&mut self, x: f32, y: f32, delta_x: f32, delta_y: f32) -> bool {
        let hits = self.elements_from_point(x as f64, y as f64);
        let active = self.browser.active_tab().id;
        let doc_root = self
            .browser
            .active_tab()
            .document
            .as_ref()
            .map(|doc| doc.root.clone());
        let maps = self
            .js_runtimes
            .get(&active)
            .and_then(|tab| tab.runtime_ref())
            .map(|rt| rt.scroll_maps());
        // For each hit (deepest first), walk UP via parent
        // pointers to the first scrollable ancestor — the hit
        // list alone is not enough, because a child can
        // overflow its scroll container's border box. The
        // document element in the chain means the document.
        for hit in hits {
            let mut current = Some(hit);
            while let Some(node) = current {
                let is_doc_el = doc_root
                    .as_ref()
                    .map(|root| veyra_js::is_document_element(&node, root))
                    .unwrap_or(false);
                if is_doc_el {
                    let (bx, by) = maps
                        .as_ref()
                        .map(|m| m.doc_offset.get())
                        .unwrap_or((0.0, 0.0));
                    self.apply_document_scroll(bx + delta_x, by + delta_y);
                    let (ax, ay) = maps
                        .as_ref()
                        .map(|m| m.doc_offset.get())
                        .unwrap_or((0.0, 0.0));
                    return (ax, ay) != (bx, by);
                }
                if let Some(maps) = &maps {
                    let ptr = Rc::as_ptr(&node) as usize;
                    // Copy the offset out and DROP the borrow
                    // before scrolling: `apply_scroll` takes
                    // `maps.info` mutably, so holding `entry`
                    // across the call panics ("RefCell already
                    // borrowed" — found by Gate 1 group 6).
                    let current = maps
                        .info
                        .borrow()
                        .get(&ptr)
                        .filter(|e| e.scrollable())
                        .map(|e| (e.offset_x, e.offset_y));
                    if let Some((bx, by)) = current {
                        self.apply_scroll(&node, bx + delta_x, by + delta_y);
                        let (ax, ay) = maps
                            .info
                            .borrow()
                            .get(&ptr)
                            .map(|e| (e.offset_x, e.offset_y))
                            .unwrap_or((bx, by));
                        return (ax, ay) != (bx, by);
                    }
                }
                current = veyra_dom::parent_node(&node);
            }
        }
        // No hit, or no scrollable ancestor in any chain:
        // the document scrolls.
        let (bx, by) = maps
            .as_ref()
            .map(|m| m.doc_offset.get())
            .unwrap_or((0.0, 0.0));
        self.apply_document_scroll(bx + delta_x, by + delta_y);
        let (ax, ay) = maps
            .as_ref()
            .map(|m| m.doc_offset.get())
            .unwrap_or((0.0, 0.0));
        (ax, ay) != (bx, by)
    }

    /// Request a frame (scheduler-driven compositing).
    pub fn request_frame(&mut self) {
        if self.active_rendering_mode().is_lite() {
            let shared = self.active_rendering_shared();
            rendering::RenderingShared::bump(&shared.paint_skipped);
            rendering::RenderingShared::bump(&shared.composite_skipped);
            return;
        }
        self.ensure_compositor();
        if let Some(c) = self.compositor.as_mut() {
            c.request_frame();
        }
    }

    /// (rasterized_total, presented_total, layers). (0, 0, 0) when
    /// no compositor exists yet.
    pub fn compositor_stats(&self) -> (u64, u64, u64) {
        self.compositor.as_ref().map(|c| c.stats()).unwrap_or((0, 0, 0))
    }

    /// Name of the presentation backend ("software (tiny-skia)" or
    /// "null"; "none" before the first composite).
    pub fn compositor_backend_name(&self) -> &'static str {
        self.compositor
            .as_ref()
            .map(|c| c.backend_name())
            .unwrap_or("none")
    }

    /// The compositor's current layers (top level; children are
    /// nested). Ensures the compositor exists first.
    pub fn compositor_layers(&mut self) -> &[Layer] {
        self.ensure_compositor();
        self.compositor
            .as_ref()
            .map(|c| c.layers.as_slice())
            .unwrap_or(&[])
    }
}

impl Default for Engine {
    fn default() -> Self {
        Engine::new(Config::default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_loads_html_and_reports_branding() {
        let info = Engine::info();
        assert_eq!(info.browser_name, "Veyra");
        assert_eq!(info.engine_name, "Veyra Core");
        assert_eq!(info.branding, "Veyra by 0xFND Labs");
        assert_eq!(info.tagline, "A lighter way to explore the web.");

        let mut engine = Engine::default();
        engine.load_html(
            "data:text/html,<title>Test</title><p>Hello</p>",
            "<title>Test</title><p>Hello</p>",
        );
        assert_eq!(engine.document_title(), "Test");
        assert_eq!(engine.text_content().unwrap(), "TestHello");
        assert!(engine.outer_html().unwrap().contains("<p>Hello</p>"));
    }

    /// M50 Gate 0: `Network.setCacheDisabled` is a real per-tab
    /// flag — it round-trips, and it dies with the tab.
    #[test]
    fn cache_disabled_flag_round_trips_and_dies_with_tab() {
        let mut engine = Engine::default();
        let tab = engine.browser().active_tab().id;
        assert!(!engine.cache_disabled_tabs.contains(&tab));
        engine.set_cache_disabled_for_tab(tab, true);
        assert!(engine.cache_disabled_tabs.contains(&tab));
        engine.set_cache_disabled_for_tab(tab, false);
        assert!(!engine.cache_disabled_tabs.contains(&tab));

        let tab2 = engine.browser_mut().new_tab();
        engine.set_cache_disabled_for_tab(tab2, true);
        assert!(engine.cache_disabled_tabs.contains(&tab2));
        assert!(engine.close_tab(tab2));
        assert!(!engine.cache_disabled_tabs.contains(&tab2));
    }

    /// M50 Gate 0: when interception is armed, `start_preload`
    /// returns early — a preloaded cache entry would let the
    /// loader skip the pause. Without a hook the preload runs.
    #[cfg(feature = "resources")]
    #[test]
    fn start_preload_returns_early_when_interception_armed() {
        let mut engine = Engine::default();
        let html =
            "<html><head><link rel=\"stylesheet\" href=\"/a.css\"></head><body></body></html>";
        engine.set_interception_hook(Some(Box::new(|_| InterceptDecision::cont())));
        engine.start_preload("http://example.com/", html);
        assert!(engine.preload.is_none(), "preloaded with a hook armed");
        engine.set_interception_hook(None);
        engine.start_preload("http://example.com/", html);
        assert!(
            engine.preload.is_some(),
            "no preload without a hook — fork refused?"
        );
    }
}

/// Percent-decode a URL fragment for `:target` id comparison
/// (invalid sequences stay literal).
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && (bytes[i + 1] as char).is_ascii_hexdigit()
            && (bytes[i + 2] as char).is_ascii_hexdigit()
        {
            let hi = (bytes[i + 1] as char).to_digit(16).unwrap_or(0) as u8;
            let lo = (bytes[i + 2] as char).to_digit(16).unwrap_or(0) as u8;
            out.push(hi * 16 + lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}


/// M264: sync the Document node's fragment (for `:target`)
/// from `url`; returns true when it changed.
fn sync_document_fragment(root: &NodeRef, url: &str) -> bool {
    let fragment = veyra_core::parse_url(url)
        .ok()
        .and_then(|u| u.fragment)
        .map(|f| percent_decode(&f));
    if root.borrow().document_fragment != fragment {
        root.borrow_mut().document_fragment = fragment;
        true
    } else {
        false
    }
}


/// M271: zlib stream of stored (uncompressed) deflate
/// blocks + Adler-32 — enough for a valid FlateDecode PDF
/// image stream without a compression dependency.
fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    let mut chunks = data.chunks(65535).peekable();
    if data.is_empty() {
        out.extend_from_slice(&[1, 0, 0, 0xff, 0xff]);
    }
    while let Some(chunk) = chunks.next() {
        let last = chunks.peek().is_none();
        out.push(if last { 1 } else { 0 });
        let len = chunk.len() as u16;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.extend_from_slice(chunk);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for byte in data {
        a = (a + *byte as u32) % 65521;
        b = (b + a) % 65521;
    }
    out.extend_from_slice(&((b << 16) | a).to_be_bytes());
    out
}
