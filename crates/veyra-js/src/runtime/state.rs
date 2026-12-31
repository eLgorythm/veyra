use super::*;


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
pub(crate) fn remote_value_json(value: &BoaValue, ctx: &mut Context, depth: usize) -> serde_json::Value {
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
    /// M270: service-worker store + this realm's context /
    /// client identity / SW scope (empty scope = page realm).
    pub(crate) sw_store: Option<Rc<RefCell<crate::sw_store::SwStore>>>,
    pub(crate) sw_context: String,
    pub(crate) sw_client_id: String,
    pub(crate) sw_scope: String,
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
            sw_store: None,
            sw_context: String::new(),
            sw_client_id: String::new(),
            sw_scope: String::new(),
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
