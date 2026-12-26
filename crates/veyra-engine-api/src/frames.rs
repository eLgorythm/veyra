//! Iframe Tier 1 (M179, chain item 23a): nested browsing
//! contexts for same-origin `src`, `srcdoc`, and `about:blank`
//! iframes. Each child frame is its own `BoaRuntime` + own
//! `Document` (never the parent's `SharedDocState`), registered
//! in the tab's `FrameRegistry` (veyra-js) so bindings in any
//! realm resolve `contentWindow` / `contentDocument` by frame
//! id. Cross-origin children load and run scripts; the parent
//! gets the minimal WindowProxy and `contentDocument === null`
//! (`postMessage` since M191, 23c). Painting the child into
//! the iframe box is out of scope: layout keeps the
//! replaced-inline box.
//!
//! Frame ids live in a partitioned space (`FRAME_ID_BASE`,
//! 2 << 40; worker CDP targets are 1 << 40, tab ids are small)
//! and are monotonic per engine, never reused — a destroyed
//! frame's id must never collide with a new one. The BiDi
//! browsing-context id and the CDP frameId of a child frame are
//! both the frame id's decimal string.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use veyra_dom::{descendants_inclusive, NodeRef};
use veyra_js::{BoaRuntime, FrameEntry, FrameRegistry, JsError, JsValue, ReadyState};
use veyra_net::{FetchRequest, RequestContext, RequestKind};

use crate::{Engine, SharedRuntime, TabJs, MAX_FRAMES_PER_TAB, MAX_FRAME_DEPTH};

/// Base of the frame-id space (M179). Worker CDP target ids
/// start at `1 << 40`; frames at `2 << 40`, so the three id
/// spaces (tabs, worker targets, frames) never collide in the
/// servers' raw-u64 keying.
pub const FRAME_ID_BASE: u64 = 2 << 40;

/// One live child frame, as the actor/servers see it (M179).
#[derive(Debug, Clone)]
pub struct FrameInfo {
    pub frame_id: u64,
    pub tab_id: u64,
    /// Parent frame id; 0 = the top-level window.
    pub parent_frame_id: u64,
    pub url: String,
    pub name: String,
    /// M204 A200-M18: document generation (0 = first
    /// document, +1 per frame navigation) — the BiDi realm
    /// id rotates with it.
    pub generation: u64,
}

/// A frame lifecycle event for the actor (M179), mirroring
/// `WorkerEvent`: the engine records these, the actor drains
/// them after every command (and every idle tick) and turns
/// them into `TargetEvent`s. `Created` is followed immediately
/// by `Navigated` for the initial load (CDP wants
/// `frameAttached` then `frameNavigated`; BiDi wants one
/// `contextCreated` with the final URL).
#[derive(Debug, Clone)]
pub enum FrameEvent {
    Created(FrameInfo),
    /// `initial` = the load that created the frame (right
    /// after `Created`); BiDi skips it (contextCreated carried
    /// the URL), CDP renders frameNavigated for both.
    Navigated { info: FrameInfo, initial: bool },
    Destroyed { frame_id: u64, tab_id: u64 },
}

/// Per-tab frame state (M179), held in `TabJs`: the shared
/// registry plus the last-seen attribute key per frame (the
/// reload detector — a `src`/`srcdoc` attribute change reloads
/// the SAME frame id; a `location.href` navigation does not
/// touch the key, so the sync never reloads it back).
pub(crate) struct FrameState {
    pub registry: Rc<RefCell<FrameRegistry>>,
    pub attr_keys: HashMap<u64, String>,
}

impl FrameState {
    pub(crate) fn new() -> Self {
        FrameState {
            registry: Rc::new(RefCell::new(FrameRegistry::default())),
            attr_keys: HashMap::new(),
        }
    }
}

/// What one iframe element wants loaded right now.
struct DesiredFrame {
    node: NodeRef,
    parent_frame_id: u64,
    parent_url: String,
    /// `srcdoc:<html>` / `src:<attr>` / `blank` + sandbox attr.
    key: String,
    name: String,
    /// M201 H2: effective sandbox flags.
    sandbox: Option<veyra_core::SandboxFlags>,
    /// M201 H3: parent document policy (frame-src/referrer).
    parent_policy: veyra_core::DocumentPolicy,
    /// Ancestor URLs nearest-first (XFO/frame-ancestors).
    ancestors: Vec<String>,
    /// M202: iframe `allow` attribute (+ allowfullscreen
    /// folded in) for Permissions-Policy delegation.
    allow_attr: Option<String>,
    /// M202: iframe `referrerpolicy` attribute.
    referrer_policy_attr: Option<String>,
}

fn iframe_key(
    node: &NodeRef,
) -> (
    String,
    String,
    Option<veyra_core::SandboxFlags>,
    Option<String>,
    Option<String>,
) {
    let borrowed = node.borrow();
    let name = borrowed
        .get_attribute("name")
        .map(|s| s.to_string())
        .unwrap_or_default();
    let sandbox_attr = borrowed.get_attribute("sandbox").map(|s| s.to_string());
    let sandbox = sandbox_attr
        .as_deref()
        .map(veyra_core::SandboxFlags::parse);
    let base = if let Some(srcdoc) = borrowed.get_attribute("srcdoc") {
        format!("srcdoc:{srcdoc}")
    } else if let Some(src) = borrowed.get_attribute("src") {
        if src.trim().is_empty() {
            "blank".to_string()
        } else {
            format!("src:{src}")
        }
    } else {
        "blank".to_string()
    };
    let key = match &sandbox_attr {
        Some(attr) => format!("{base}\u{1}sandbox:{attr}"),
        None => base,
    };
    // M202: allow (+ allowfullscreen) / referrerpolicy.
    let mut allow_attr = borrowed.get_attribute("allow").map(|s| s.to_string());
    if borrowed.get_attribute("allowfullscreen").is_some() {
        allow_attr = Some(match allow_attr {
            Some(a) => format!("{a}; fullscreen"),
            None => "fullscreen".to_string(),
        });
    }
    let referrer_policy_attr = borrowed
        .get_attribute("referrerpolicy")
        .map(|v| v.trim().to_ascii_lowercase())
        .filter(|v| veyra_core::policy::is_referrer_policy(v));
    (key, name, sandbox, allow_attr, referrer_policy_attr)
}

fn resolve_against(base: &str, reference: &str) -> Option<String> {
    let base_url = veyra_core::parse_url(base).ok()?;
    base_url.resolve(reference).ok().map(|u| u.to_display())
}

impl Engine {
    /// Drain pending frame lifecycle events (M179).
    pub fn take_frame_events(&mut self) -> Vec<FrameEvent> {
        std::mem::take(&mut self.frame_events)
    }

    /// The tab owning a frame id, if it is live (M179).
    pub fn frame_tab(&self, frame_id: u64) -> Option<u64> {
        self.frame_hosts.get(&frame_id).copied()
    }

    /// All live child frames of a tab, in creation order
    /// (M179) — the getTree / getFrameTree / attach-replay
    /// source.
    pub fn list_frames(&self, tab_id: u64) -> Vec<FrameInfo> {
        let Some(tab) = self.js_runtimes.get(&tab_id) else {
            return Vec::new();
        };
        let registry = tab.frames.registry.borrow();
        let mut infos: Vec<FrameInfo> = registry
            .frames
            .iter()
            .map(|(id, entry)| FrameInfo {
                frame_id: *id,
                tab_id,
                parent_frame_id: entry.parent.unwrap_or(0),
                url: entry.url.clone(),
                name: entry.name.clone(),
                generation: entry.generation,
            })
            .collect();
        infos.sort_by_key(|info| info.frame_id);
        infos
    }

    /// One frame's runtime handle + document root (M179).
    pub(crate) fn frame_runtime(&self, frame_id: u64) -> Option<(u64, SharedRuntime, NodeRef)> {
        let tab_id = self.frame_tab(frame_id)?;
        let tab = self.js_runtimes.get(&tab_id)?;
        let registry = tab.frames.registry.borrow();
        registry
            .frames
            .get(&frame_id)
            .map(|entry| (tab_id, entry.runtime.clone(), entry.doc_root.clone()))
    }

    /// M204 H13: the sandbox-map key of one isolated world of
    /// a child frame. Frame worlds live in the tab's
    /// `sandbox_runtimes` (like main-document sandboxes) so
    /// tick / drain / release / CSP-report iteration covers
    /// them with no extra sites; the `\u{1}frame:` prefix can
    /// never collide with a BiDi sandbox name or a CDP main
    /// world key (`cdp-world:...`).
    pub fn frame_world_key(frame_id: u64, name: &str) -> String {
        format!("\u{1}frame:{frame_id}:{name}")
    }

    /// M204 H13: drop every isolated world of one frame
    /// (frame navigated / destroyed — the worlds share the
    /// dead document). Release discipline matches the frame
    /// realm's own `release_document`.
    pub(crate) fn drop_frame_worlds(&mut self, tab_id: u64, frame_id: u64) {
        let prefix = format!("\u{1}frame:{frame_id}:");
        if let Some(tab) = self.js_runtimes.get_mut(&tab_id) {
            let keys: Vec<String> = tab
                .sandbox_runtimes
                .keys()
                .filter(|k| k.starts_with(&prefix))
                .cloned()
                .collect();
            for key in keys {
                if let Some(rt) = tab.sandbox_runtimes.remove(&key) {
                    rt.borrow_mut().release_document();
                }
            }
        }
    }

    /// M204 H13: get-or-create one isolated world of a child
    /// frame (`Page.createIsolatedWorld` on a child frame): a
    /// fresh Boa global over the frame document's shared
    /// state, same hooks/policy/referrer as the frame realm,
    /// merged peer = the frame runtime (its listeners run in
    /// the world's event walk, the M121 shape). Returns the
    /// sandbox-map key the caller passes back as `world`.
    pub fn ensure_frame_world(
        &mut self,
        frame_id: u64,
        name: &str,
    ) -> Result<String, JsError> {
        let key = Self::frame_world_key(frame_id, name);
        let tab_id = self
            .frame_tab(frame_id)
            .ok_or_else(|| JsError::new(format!("no such frame: {frame_id}")))?;
        if let Some(tab) = self.js_runtimes.get(&tab_id) {
            if tab.sandbox_runtimes.contains_key(&key) {
                return Ok(key);
            }
        }
        // Frame-side inputs, cloned before `self` is borrowed
        // mutably for the hook install.
        let (frame_runtime, doc_root, url, policy, sandbox, referrer, top_level) = {
            let tab = self
                .js_runtimes
                .get(&tab_id)
                .ok_or_else(|| JsError::new(format!("no such frame: {frame_id}")))?;
            let registry = tab.frames.registry.borrow();
            let entry = registry
                .frames
                .get(&frame_id)
                .ok_or_else(|| JsError::new(format!("no such frame: {frame_id}")))?;
            (
                entry.runtime.clone(),
                entry.doc_root.clone(),
                entry.url.clone(),
                entry.policy.clone(),
                entry.sandbox,
                entry.document_referrer.clone(),
                entry.top_level_url.clone(),
            )
        };
        let (ctx_id, network_sink, image_states, style_snapshot, style_live, geometry_map, mtp, tz, registry) =
            match self.js_runtimes.get(&tab_id) {
                Some(tab) => (
                    self.browser
                        .tabs()
                        .iter()
                        .find(|t| t.id == tab_id)
                        .map(|t| t.browser_context_id.clone())
                        .unwrap_or_else(|| "default".to_string()),
                    tab.network_sink.clone(),
                    tab.image_states.clone(),
                    tab.style_snapshot.clone(),
                    tab.style_live.clone(),
                    tab.geometry_map.clone(),
                    tab.max_touch_points,
                    tab.timezone_override.clone(),
                    tab.frames.registry.clone(),
                ),
                None => return Err(JsError::new(format!("no such frame: {frame_id}"))),
            };
        let shared = frame_runtime.borrow().shared_doc();
        let mut world = BoaRuntime::new_sandbox(&shared)?;
        #[cfg(feature = "js")]
        world.set_merged_peer(frame_runtime.clone());
        self.install_runtime_hooks(
            tab_id,
            &mut world,
            url.clone(),
            &doc_root,
            ctx_id,
            1,
            0,
            mtp,
            tz,
            &network_sink,
            &image_states,
            &style_snapshot,
            &style_live,
            &geometry_map,
            policy.clone(),
            top_level,
        );
        world.set_document_policy(policy, sandbox);
        world.set_document_referrer(referrer);
        world.set_frame_registry(registry, Some(frame_id));
        self.js_runtimes
            .get_mut(&tab_id)
            .ok_or_else(|| JsError::new(format!("no such frame: {frame_id}")))?
            .sandbox_runtimes
            .insert(key.clone(), Rc::new(RefCell::new(world)));
        Ok(key)
    }

    /// M204 H13: lazy-ensure the world a key names (the
    /// frame analogue of `evaluate_js_in_realm`'s sandbox
    /// ensure): after a frame navigation the world runtime
    /// is gone, and the next evaluate in that world must
    /// recreate it over the new document — the client holds
    /// the same context id across the navigation.
    pub(crate) fn ensure_frame_world_key(
        &mut self,
        frame_id: u64,
        world: Option<&str>,
    ) -> Result<(), JsError> {
        let Some(key) = world else { return Ok(()) };
        let prefix = format!("\u{1}frame:{frame_id}:");
        let Some(name) = key.strip_prefix(&prefix) else {
            return Err(JsError::new("no such execution context"));
        };
        self.ensure_frame_world(frame_id, name)?;
        Ok(())
    }

    /// M204 H13: resolve a frame entry point's runtime — the
    /// frame realm itself (`world: None`) or one of its
    /// isolated worlds (`world: Some(key)` from
    /// `ensure_frame_world`). A world key whose runtime is
    /// gone (frame navigated since) resolves to `None`, the
    /// same honest miss as a dead frame.
    pub(crate) fn frame_world_runtime(
        &self,
        frame_id: u64,
        world: Option<&str>,
    ) -> Option<(u64, SharedRuntime, NodeRef)> {
        let (tab_id, runtime, doc_root) = self.frame_runtime(frame_id)?;
        match world {
            None => Some((tab_id, runtime, doc_root)),
            Some(key) => {
                let tab = self.js_runtimes.get(&tab_id)?;
                tab.sandbox_runtimes
                    .get(key)
                    .map(|rt| (tab_id, rt.clone(), doc_root))
            }
        }
    }

    /// M184: lay out every child frame document of the active
    /// tab at its iframe box size and merge frame-LOCAL rects
    /// into the shared geometry map. Before this, child nodes
    /// had no geometry at all: getBoundingClientRect in the
    /// child was empty, CDP quads errored, and no input could
    /// hit-test the child. External stylesheets of the child
    /// are not applied (inline + UA only, Tier 1 deviation).
    pub(crate) fn layout_frames(&mut self, measurer: &dyn crate::TextMeasurer) {
        let tab_id = self.browser.active_tab().id;
        let Some(tab) = self.js_runtimes.get(&tab_id) else { return };
        let registry = tab.frames.registry.clone();
        let geometry_map = tab.geometry_map.clone();
        let mut frames: Vec<(
            u64,
            NodeRef,
            String,
            NodeRef,
            Option<u64>,
            SharedRuntime,
            veyra_core::DocumentPolicy,
        )> = {
            let reg = registry.borrow();
            reg.frames
                .iter()
                .map(|(id, e)| {
                    (
                        *id,
                        e.doc_root.clone(),
                        e.url.clone(),
                        e.iframe_node.clone(),
                        e.parent,
                        e.runtime.clone(),
                        e.policy.clone(),
                    )
                })
                .collect()
        };
        if frames.is_empty() { return; }
        // Parents first (nested iframe rects are frame-local in
        // the parent, already merged when the child runs).
        frames.sort_by_key(|f| f.0);
        for (_id, doc_root, url, iframe_node, _parent, runtime, frame_policy) in frames {
            let rect = geometry_map.borrow()
                .get(&(Rc::as_ptr(&iframe_node) as usize)).copied();
            let (w, h) = match rect {
                Some(r) if r.width > 0.0 && r.height > 0.0 => (r.width, r.height),
                _ => (300.0, 150.0),
            };
            let doc = veyra_dom::Document {
                root: doc_root,
                quirks_mode: false,
                url: Some(url),
            };
            let mut style_engine = crate::StyleEngine::new();
            let _ = style_engine.set_viewport(crate::Viewport::new(w, h)
                .with_color_scheme(self.color_scheme)
                .with_reduced_motion(self.reduced_motion));
            // M202: frame CSP style-src-elem/attr gate.
            style_engine
                .set_inline_style_attr_allowed(frame_policy.allows_inline_style_attr());
            let mut sheets = vec![(crate::user_agent_stylesheet(), veyra_style::Origin::UserAgent)];
            for sheet in crate::collect_author_stylesheets_ordered(&doc) {
                match sheet {
                    crate::AuthorSheet::Inline { sheet, nonce, .. } => {
                        if frame_policy.allows_inline_style_elem(nonce.as_deref()) {
                            sheets.push((sheet, veyra_style::Origin::Author));
                        }
                    }
                    // M239: adopted constructed sheets.
                    crate::AuthorSheet::Adopted(sheet) => {
                        sheets.push((sheet, veyra_style::Origin::Author));
                    }
                    crate::AuthorSheet::External(_) => {}
                }
            }
            style_engine.set_stylesheets(sheets);
            let styles = style_engine.compute(&doc);
            let mut layout_engine = veyra_layout::LayoutEngine::new(
                veyra_layout::LayoutSize::new(w, h));
            let tree = layout_engine.layout(&doc, &styles, 1, measurer);
            crate::dom::merge_geometry_map(&geometry_map, tree);
            runtime.borrow_mut().set_viewport(w, h);
        }
    }

    /// Kill every frame of a tab (M179): navigation and tab
    /// close. Releases each frame runtime (M47 discipline),
    /// records one `Destroyed` per frame, prunes `frame_hosts`.
    pub(crate) fn kill_frames_of_tab(&mut self, tab_id: u64) {
        let Some(tab) = self.js_runtimes.get_mut(&tab_id) else {
            return;
        };
        let mut registry = tab.frames.registry.borrow_mut();
        if registry.frames.is_empty() {
            registry.top_runtime = None;
            registry.top_doc_root = None;
            registry.top_url.clear();
            registry.top_policy = Default::default();
            return;
        }
        let mut ids: Vec<u64> = registry.frames.keys().copied().collect();
        ids.sort_unstable();
        let entries: Vec<(u64, FrameEntry)> = ids
            .iter()
            .filter_map(|id| registry.frames.remove(id).map(|e| (*id, e)))
            .collect();
        registry.by_node.clear();
        registry.top_runtime = None;
        registry.top_doc_root = None;
        registry.top_url.clear();
        registry.top_policy = Default::default();
        drop(registry);
        tab.frames.attr_keys.clear();
        for (frame_id, entry) in entries {
            entry.runtime.borrow_mut().release_document();
            self.frame_hosts.remove(&frame_id);
            self.frame_events.push(FrameEvent::Destroyed { frame_id, tab_id });
        }
        veyra_js::force_collect();
    }

    /// Synchronize the tab's frames with its documents (M179):
    /// scan the top document and every frame document for
    /// iframes; create frames for new elements, reload frames
    /// whose `src`/`srcdoc` attribute changed, discard frames
    /// whose element left the tree. Loops until stable (a child
    /// script can append an iframe to the parent, a load handler
    /// can remove one), bounded. Called at the end of
    /// `after_js_for_in_realm`, so initial frames load after the
    /// parent's scripts and before its DOMContentLoaded/load
    /// dispatch — a parent `iframe.onload` listener registered
    /// by a page script catches the load event.
    pub(crate) fn sync_frames(&mut self, tab_id: u64) {
        // Drain deferred frame navigations first (queued by
        // `contentWindow.location.href` sets in any realm).
        let navigations = self.take_frame_navigations(tab_id);
        for (frame_id, url) in navigations {
            if self.frame_tab(frame_id) == Some(tab_id) {
                self.navigate_frame(tab_id, frame_id, &url);
            }
        }
        for _ in 0..16 {
            // M202: frame form submissions / navigations
            // queued in frame realms (previously never
            // drained — allow-forms could not work end to
            // end, and frame location navigated the TOP).
            let drained = self.drain_frame_actions(tab_id);
            let synced = self.sync_frames_once(tab_id);
            if !drained && !synced {
                break;
            }
        }
    }

    /// M202/M214: drain submit/navigate actions queued by
    /// frame documents. `_self` (default) navigates the
    /// FRAME; `_top`/`_parent` navigates the top tab subject
    /// to sandbox `allow-top-navigation`; `_blank`/named
    /// opens a popup tab subject to sandbox `allow-popups`
    /// (M214 — was a vacuum). Sandbox `allow-forms` was
    /// already enforced at queue time in the binding.
    fn drain_frame_actions(&mut self, tab_id: u64) -> bool {
        let frames: Vec<(
            u64,
            Option<veyra_core::SandboxFlags>,
            SharedRuntime,
        )> = match self.js_runtimes.get(&tab_id) {
            Some(tab) => {
                let registry = tab.frames.registry.borrow();
                let mut v: Vec<_> = registry
                    .frames
                    .iter()
                    .map(|(id, e)| (*id, e.sandbox, e.runtime.clone()))
                    .collect();
                v.sort_by_key(|f| f.0);
                v
            }
            None => return false,
        };
        let mut changed = false;
        for (frame_id, sandbox, runtime) in frames {
            if self.frame_tab(frame_id) != Some(tab_id) {
                continue;
            }
            let submits = runtime.borrow_mut().take_submit_actions();
            for action in submits {
                changed = true;
                match action.target.as_deref() {
                    None | Some("_self") => {
                        self.navigate_frame_with_body(
                            tab_id,
                            frame_id,
                            &action.url,
                            &action.method,
                            action.body,
                            action.content_type.as_deref(),
                        );
                    }
                    Some("_top") | Some("_parent") => {
                        if sandbox
                            .is_some_and(|f| !f.allow_top_navigation)
                        {
                            continue;
                        }
                        #[cfg(feature = "network")]
                        if self.browser.switch_to_tab(tab_id) {
                            self.next_nav_referrer_policy =
                                action.referrer_policy.clone();
                            let _ = self.navigate_with_body_typed(
                                &action.url,
                                &action.method,
                                action.body,
                                action.content_type.as_deref(),
                            );
                        }
                    }
                    // M214: _blank / named popup from a frame.
                    Some(_) => {
                        if sandbox.is_some_and(|f| !f.allow_popups) {
                            continue;
                        }
                        #[cfg(feature = "network")]
                        self.open_popup(
                            tab_id,
                            Some(frame_id),
                            &action.url,
                            action.target.as_deref(),
                            &action.method,
                            action.body,
                            action.content_type.as_deref(),
                            action.referrer_policy.clone(),
                            None,
                            action.noopener,
                        );
                    }
                }
            }
            if self.frame_tab(frame_id) != Some(tab_id) {
                continue;
            }
            let navigations = runtime.borrow_mut().take_navigate_actions();
            for action in navigations {
                changed = true;
                match action.target.as_deref() {
                    Some("_top") | Some("_parent") => {
                        if sandbox
                            .is_some_and(|f| !f.allow_top_navigation)
                        {
                            continue;
                        }
                        #[cfg(feature = "network")]
                        if self.browser.switch_to_tab(tab_id) {
                            self.next_nav_referrer_policy =
                                action.referrer_policy.clone();
                            let _ = self.navigate_with_body(
                                &action.url,
                                "GET",
                                None,
                            );
                        }
                    }
                    Some(t) if t != "_self" => {
                        // M214: _blank / named popup (anchor or
                        // window.open inside the frame).
                        if sandbox.is_some_and(|f| !f.allow_popups) {
                            self.close_window_entry(action.window_id);
                            continue;
                        }
                        #[cfg(feature = "network")]
                        self.open_popup(
                            tab_id,
                            Some(frame_id),
                            &action.url,
                            action.target.as_deref(),
                            "GET",
                            None,
                            None,
                            action.referrer_policy.clone(),
                            action.window_id,
                            action.noopener,
                        );
                    }
                    _ => {
                        self.navigate_frame(tab_id, frame_id, &action.url);
                    }
                }
            }
        }
        changed
    }

    fn take_frame_navigations(&mut self, tab_id: u64) -> Vec<(u64, String)> {
        let mut out = Vec::new();
        let Some(tab) = self.js_runtimes.get(&tab_id) else {
            return out;
        };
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
            out.extend(rt.borrow().take_frame_navigations());
        }
        out
    }

    /// One sync pass; returns whether anything changed.
    fn sync_frames_once(&mut self, tab_id: u64) -> bool {
        let desired = self.desired_frames(tab_id);
        let desired_nodes: HashSet<usize> = desired
            .iter()
            .map(|d| Rc::as_ptr(&d.node) as usize)
            .collect();
        let mut changed = false;

        // Discard frames whose element is gone (subtree
        // included: a descendant's element lives in the
        // discarded frame's document, so it is absent from
        // `desired` too — but only after the parent frame is
        // dropped from the scan, hence the loop in the caller).
        let stale: Vec<u64> = match self.js_runtimes.get(&tab_id) {
            Some(tab) => {
                let registry = tab.frames.registry.borrow();
                registry
                    .frames
                    .iter()
                    .filter(|(_, entry)| {
                        !desired_nodes.contains(&(Rc::as_ptr(&entry.iframe_node) as usize))
                    })
                    .map(|(id, _)| *id)
                    .collect()
            }
            None => Vec::new(),
        };
        for frame_id in stale {
            self.destroy_frame(tab_id, frame_id);
            changed = true;
        }

        for want in desired {
            let node_ptr = Rc::as_ptr(&want.node) as usize;
            let existing = match self.js_runtimes.get(&tab_id) {
                Some(tab) => tab.frames.registry.borrow().by_node.get(&node_ptr).copied(),
                None => None,
            };
            match existing {
                None => {
                    // M203 A200-H8: frame count + nesting
                    // depth caps. Beyond either, the frame is
                    // simply not created (`contentWindow`
                    // stays null — honest absence, no runtime
                    // is allocated for the loop's next iframe).
                    let live_frames = match self.js_runtimes.get(&tab_id) {
                        Some(tab) => tab.frames.registry.borrow().frames.len(),
                        None => 0,
                    };
                    if live_frames >= MAX_FRAMES_PER_TAB
                        || want.ancestors.len() > MAX_FRAME_DEPTH
                    {
                        continue;
                    }
                    let frame_id = self.next_frame_id;
                    self.next_frame_id += 1;
                    self.load_frame(tab_id, frame_id, &want, true);
                    changed = true;
                }
                Some(frame_id) => {
                    let last_key = self
                        .js_runtimes
                        .get(&tab_id)
                        .and_then(|tab| tab.frames.attr_keys.get(&frame_id).cloned());
                    if last_key.as_deref() != Some(want.key.as_str()) {
                        self.load_frame(tab_id, frame_id, &want, false);
                        changed = true;
                    } else {
                        // Keep the registry name in sync with the
                        // attribute (renaming does not reload).
                        if let Some(tab) = self.js_runtimes.get(&tab_id) {
                            let mut registry = tab.frames.registry.borrow_mut();
                            if let Some(entry) = registry.frames.get_mut(&frame_id) {
                                if entry.name != want.name {
                                    entry.name = want.name.clone();
                                }
                            }
                        }
                    }
                }
            }
        }
        changed
    }

    /// Every iframe element in the tab's documents right now:
    /// top document first, then frame documents in creation
    /// order. Nested iframes recurse naturally on the next
    /// sync pass (their parent frame exists by then).
    fn desired_frames(&self, tab_id: u64) -> Vec<DesiredFrame> {
        let mut out = Vec::new();
        let Some(tab) = self.js_runtimes.get(&tab_id) else {
            return out;
        };
        let registry = tab.frames.registry.borrow();
        // (frame id, root, url, policy, parent sandbox, ancestors)
        let mut docs: Vec<(
            u64,
            NodeRef,
            String,
            veyra_core::DocumentPolicy,
            Option<veyra_core::SandboxFlags>,
            Vec<String>,
        )> = Vec::new();
        if let Some(root) = &registry.top_doc_root {
            docs.push((
                0,
                root.clone(),
                registry.top_url.clone(),
                registry.top_policy.clone(),
                None,
                vec![registry.top_url.clone()],
            ));
        }
        let mut frame_ids: Vec<u64> = registry.frames.keys().copied().collect();
        frame_ids.sort_unstable();
        for frame_id in frame_ids {
            if let Some(entry) = registry.frames.get(&frame_id) {
                // Ancestor chain nearest-first.
                let mut ancestors = vec![entry.url.clone()];
                let mut current = entry.parent.unwrap_or(0);
                loop {
                    if current == 0 {
                        ancestors.push(registry.top_url.clone());
                        break;
                    }
                    match registry.frames.get(&current) {
                        Some(parent) => {
                            ancestors.push(parent.url.clone());
                            current = parent.parent.unwrap_or(0);
                        }
                        None => break,
                    }
                }
                docs.push((
                    frame_id,
                    entry.doc_root.clone(),
                    entry.url.clone(),
                    entry.policy.clone(),
                    entry.sandbox,
                    ancestors,
                ));
            }
        }
        drop(registry);
        for (parent_frame_id, root, parent_url, parent_policy, parent_sandbox, ancestors) in docs {
            for node in descendants_inclusive(&root) {
                if matches!(node.borrow().tag_name(), Some("iframe") | Some("frame")) {
                    let (key, name, own_sandbox, allow_attr, referrer_policy_attr) =
                        iframe_key(&node);
                    // Nested sandbox inheritance: intersection.
                    let sandbox = match (own_sandbox, parent_sandbox) {
                        (Some(own), Some(parent)) => Some(own.intersect(parent)),
                        (Some(own), None) => Some(own),
                        (None, Some(parent)) => Some(parent),
                        (None, None) => None,
                    };
                    out.push(DesiredFrame {
                        node,
                        parent_frame_id,
                        parent_url: parent_url.clone(),
                        key,
                        name,
                        sandbox,
                        parent_policy: parent_policy.clone(),
                        ancestors: ancestors.clone(),
                        allow_attr,
                        referrer_policy_attr,
                    });
                }
            }
        }
        out
    }

    fn destroy_frame(&mut self, tab_id: u64, frame_id: u64) {
        let entry = match self.js_runtimes.get_mut(&tab_id) {
            Some(tab) => {
                tab.frames.attr_keys.remove(&frame_id);
                let mut registry = tab.frames.registry.borrow_mut();
                let entry = registry.frames.remove(&frame_id);
                if let Some(entry) = &entry {
                    registry
                        .by_node
                        .remove(&(Rc::as_ptr(&entry.iframe_node) as usize));
                }
                entry
            }
            None => None,
        };
        if let Some(entry) = entry {
            entry.runtime.borrow_mut().release_document();
            // M204 H13: isolated worlds share the dead document.
            self.drop_frame_worlds(tab_id, frame_id);
            self.frame_hosts.remove(&frame_id);
            self.frame_events
                .push(FrameEvent::Destroyed { frame_id, tab_id });
            veyra_js::force_collect();
        }
    }

    /// Load (or reload) one frame from its desired state, then
    /// fire `load` on the iframe element in the parent realm.
    fn load_frame(&mut self, tab_id: u64, frame_id: u64, want: &DesiredFrame, created: bool) {
        let (url, html, policy) = self.frame_document(tab_id, want, None);
        self.install_frame_document(
            tab_id,
            frame_id,
            want.parent_frame_id,
            want.node.clone(),
            &want.name,
            url,
            &html,
            created,
            want.sandbox,
            policy,
            want,
        );
        if let Some(tab) = self.js_runtimes.get_mut(&tab_id) {
            tab.frames.attr_keys.insert(frame_id, want.key.clone());
        }
        self.fire_iframe_load(tab_id, want.parent_frame_id, &want.node);
    }

    /// Navigate an existing frame to a URL (`location.href`
    /// set / BiDi `browsingContext.navigate` on the frame).
    pub fn navigate_frame(&mut self, tab_id: u64, frame_id: u64, url: &str) -> Option<FrameInfo> {
        self.navigate_frame_with_body(tab_id, frame_id, url, "GET", None, None)
    }

    /// M202: frame navigation with a form body (POST).
    pub fn navigate_frame_with_body(
        &mut self,
        tab_id: u64,
        frame_id: u64,
        url: &str,
        method: &str,
        body: Option<Vec<u8>>,
        content_type: Option<&str>,
    ) -> Option<FrameInfo> {
        let Some((parent_frame_id, node, name, sandbox, parent_url, parent_policy, ancestors)) =
            self.js_runtimes.get(&tab_id).and_then(|tab| {
                let registry = tab.frames.registry.borrow();
                let entry = registry.frames.get(&frame_id)?;
                let parent_id = entry.parent.unwrap_or(0);
                let (parent_url, parent_policy) = if parent_id == 0 {
                    (registry.top_url.clone(), registry.top_policy.clone())
                } else {
                    registry
                        .frames
                        .get(&parent_id)
                        .map(|p| (p.url.clone(), p.policy.clone()))
                        .unwrap_or_default()
                };
                let mut ancestors = vec![parent_url.clone()];
                let mut current = parent_id;
                while current != 0 {
                    match registry.frames.get(&current) {
                        Some(parent) => {
                            current = parent.parent.unwrap_or(0);
                            if current == 0 {
                                ancestors.push(registry.top_url.clone());
                            } else if let Some(grand) = registry.frames.get(&current) {
                                ancestors.push(grand.url.clone());
                            }
                        }
                        None => break,
                    }
                }
                Some((
                    parent_id,
                    entry.iframe_node.clone(),
                    entry.name.clone(),
                    entry.sandbox,
                    parent_url,
                    parent_policy,
                    ancestors,
                ))
            })
        else {
            return None;
        };
        let (_, _, _, allow_attr, referrer_policy_attr) = iframe_key(&node);
        let want = DesiredFrame {
            node: node.clone(),
            parent_frame_id,
            parent_url,
            key: format!("src:{url}"),
            name: name.clone(),
            sandbox,
            parent_policy,
            ancestors,
            allow_attr,
            referrer_policy_attr,
        };
        let submission = if method.eq_ignore_ascii_case("get") && body.is_none() {
            None
        } else {
            Some((
                method.to_string(),
                body,
                content_type.map(|c| c.to_string()),
            ))
        };
        let (final_url, html, policy) =
            self.frame_document(tab_id, &want, submission);
        self.install_frame_document(
            tab_id,
            frame_id,
            parent_frame_id,
            node.clone(),
            &name,
            final_url,
            &html,
            false,
            sandbox,
            policy,
            &want,
        );
        self.fire_iframe_load(tab_id, parent_frame_id, &node);
        self.list_frames(tab_id)
            .into_iter()
            .find(|info| info.frame_id == frame_id)
    }

    /// Resolve what a frame loads: `srcdoc` HTML (URL
    /// `about:srcdoc`), a fetched `src` document, or an empty
    /// `about:blank`. A fetch failure loads an empty document
    /// at the resolved URL (the load event still fires, like a
    /// browser error page — Tier 1 records no network error
    /// surface for frames; see the evaluation doc).
    fn frame_document(
        &mut self,
        tab_id: u64,
        want: &DesiredFrame,
        submission: Option<(String, Option<Vec<u8>>, Option<String>)>,
    ) -> (String, String, veyra_core::DocumentPolicy) {
        let key = want.key.split('\u{1}').next().unwrap_or(&want.key);
        if let Some(srcdoc) = key.strip_prefix("srcdoc:") {
            // M202: srcdoc inherits the parent document's
            // policy (CSP included), per spec.
            return (
                "about:srcdoc".to_string(),
                srcdoc.to_string(),
                want.parent_policy.clone(),
            );
        }
        if let Some(src) = key.strip_prefix("src:") {
            let mut resolved = resolve_against(&want.parent_url, src)
                .unwrap_or_else(|| src.to_string());
            // M202: upgrade-insecure-requests / block-all-
            // mixed-content on the frame navigation.
            if want.parent_policy.upgrade_insecure_requests() {
                if let Some(up) = veyra_core::upgraded_url(&resolved) {
                    resolved = up;
                }
            } else if want.parent_policy.block_all_mixed_content()
                && want.parent_url.starts_with("https://")
                && resolved.starts_with("http://")
            {
                return ("about:blank".to_string(), String::new(), Default::default());
            }
            if resolved == "about:blank" {
                return (resolved, String::new(), Default::default());
            }
            // M201 H3: parent CSP frame-src.
            if (resolved.starts_with("http://") || resolved.starts_with("https://"))
                && !want
                    .parent_policy
                    .allows_url("frame-src", &want.parent_url, &resolved)
            {
                return ("about:blank".to_string(), String::new(), Default::default());
            }
            if resolved.starts_with("http://") || resolved.starts_with("https://") {
                let ctx_id = self
                    .browser
                    .tabs()
                    .iter()
                    .find(|t| t.id == tab_id)
                    .map(|t| t.browser_context_id.clone())
                    .unwrap_or_else(|| "default".to_string());
                let mut fr = FetchRequest::new(ctx_id.clone(), resolved.clone());
                if let Some((method, body, content_type)) = &submission {
                    fr.method = method.clone();
                    fr.body = body.clone();
                    if method.eq_ignore_ascii_case("post") {
                        fr.headers = vec![(
                            "content-type".to_string(),
                            content_type
                                .clone()
                                .unwrap_or_else(|| {
                                    "application/x-www-form-urlencoded"
                                        .to_string()
                                }),
                        )];
                    }
                }
                fr.req_ctx = RequestContext::new(
                    Some(want.parent_url.clone()),
                    RequestKind::FrameNavigation,
                )
                .with_top_level(
                    want.ancestors
                        .last()
                        .cloned()
                        .or_else(|| Some(want.parent_url.clone())),
                );
                fr.req_ctx.referrer_policy = want
                    .referrer_policy_attr
                    .clone()
                    .or_else(|| want.parent_policy.referrer_policy.clone());
                let fetched = self.http_client.borrow_mut().fetch_request(&fr);
                return match fetched {
                    Ok(resp) => {
                        let final_url = if resp.final_url.is_empty() {
                            resolved
                        } else {
                            resp.final_url.clone()
                        };
                        let policy =
                            veyra_core::DocumentPolicy::from_headers(&resp.headers);
                        // M201 H3: XFO / frame-ancestors.
                        if !policy.allows_framing(&final_url, &want.ancestors) {
                            return (final_url, String::new(), policy);
                        }
                        // M220 A200-M8: frame documents get the
                        // same MIME gate as top-level navigation
                        // (HTML/XHTML, or missing type on an
                        // HTML-looking path) — a text/plain or
                        // image body is not parsed as HTML.
                        // Error-status HTML still loads (404
                        // pages in frames are real); 204/205
                        // carry no document.
                        if matches!(resp.status, 204 | 205) {
                            return (final_url, String::new(), policy);
                        }
                        let media_type = resp.content_type().unwrap_or_default();
                        let is_html = media_type == "text/html"
                            || media_type == "application/xhtml+xml"
                            || (media_type.is_empty()
                                && veyra_core::parse_url(&final_url)
                                    .is_ok_and(|u| crate::is_html_path(&u)));
                        if !is_html {
                            return (final_url, String::new(), policy);
                        }
                        (final_url, resp.text_decoded(), policy)
                    }
                    Err(_) => (resolved, String::new(), Default::default()),
                };
            }
            return (resolved, String::new(), Default::default());
        }
        ("about:blank".to_string(), String::new(), Default::default())
    }

    /// Build the frame's document + runtime, run its scripts,
    /// register it, and record the lifecycle events.
    #[allow(clippy::too_many_arguments)]
    fn install_frame_document(
        &mut self,
        tab_id: u64,
        frame_id: u64,
        parent_frame_id: u64,
        iframe_node: NodeRef,
        name: &str,
        url: String,
        html: &str,
        created: bool,
        sandbox: Option<veyra_core::SandboxFlags>,
        mut policy: veyra_core::DocumentPolicy,
        want: &DesiredFrame,
    ) {
        let mut document = veyra_html::parse_document(html).document;
        document.url = Some(url.clone());
        let doc_root = document.root.clone();
        crate::merge_meta_policy(&doc_root, &mut policy);
        // M202: Permissions-Policy delegation (parent policy
        // + iframe allow attribute) folded into the frame
        // policy; document.referrer from the parent URL
        // under the effective referrer policy.
        policy.apply_iframe_delegation(
            &want.parent_policy,
            want.allow_attr.as_deref(),
            &want.parent_url,
            &url,
        );
        let effective_referrer_policy = want
            .referrer_policy_attr
            .clone()
            .or_else(|| want.parent_policy.referrer_policy.clone());
        let document_referrer = veyra_core::referer_for(
            effective_referrer_policy.as_deref(),
            &want.parent_url,
            &url,
        )
        .unwrap_or_default();

        // Tab-scoped hook inputs, cloned before the runtime is
        // built (the install borrows `self` mutably).
        let (ctx_id, network_sink, image_states, style_snapshot, style_live, geometry_map, mtp, tz) =
            match self.js_runtimes.get(&tab_id) {
                Some(tab) => (
                    self.browser
                        .tabs()
                        .iter()
                        .find(|t| t.id == tab_id)
                        .map(|t| t.browser_context_id.clone())
                        .unwrap_or_else(|| "default".to_string()),
                    tab.network_sink.clone(),
                    tab.image_states.clone(),
                    tab.style_snapshot.clone(),
                    tab.style_live.clone(),
                    tab.geometry_map.clone(),
                    tab.max_touch_points,
                    tab.timezone_override.clone(),
                ),
                None => return,
            };
        let registry = match self.js_runtimes.get(&tab_id) {
            Some(tab) => tab.frames.registry.clone(),
            None => return,
        };

        let runtime = match BoaRuntime::new(&document) {
            Ok(mut runtime) => {
                self.install_runtime_hooks(
                    tab_id,
                    &mut runtime,
                    url.clone(),
                    &doc_root,
                    ctx_id.clone(),
                    1,
                    0,
                    mtp,
                    tz,
                    &network_sink,
                    &image_states,
                    &style_snapshot,
                    &style_live,
                    &geometry_map,
                    policy.clone(),
                    // M202 H5: site-for-cookies = outermost
                    // ancestor (ancestors is nearest-first).
                    want.ancestors
                        .last()
                        .cloned()
                        .unwrap_or_else(|| want.parent_url.clone()),
                );
                runtime.set_document_policy(policy.clone(), sandbox);
                runtime.set_document_referrer(document_referrer.clone());
                runtime.set_frame_registry(registry.clone(), Some(frame_id));
                Rc::new(RefCell::new(runtime))
            }
            Err(_) => return,
        };

        // Register BEFORE running child scripts: a child script
        // reading `parent.frames.length` / its own
        // `frameElement` sees itself, like a browser.
        // M204 A200-M18: a reload bumps the document
        // generation (the realm id rotates with it).
        let generation = {
            let mut reg = registry.borrow_mut();
            let generation = reg
                .frames
                .get(&frame_id)
                .map(|entry| entry.generation + 1)
                .unwrap_or(0);
            if let Some(old) = reg.frames.insert(
                frame_id,
                FrameEntry {
                    generation,
                    runtime: runtime.clone(),
                    doc_root: doc_root.clone(),
                    url: url.clone(),
                    name: name.to_string(),
                    parent: if parent_frame_id == 0 {
                        None
                    } else {
                        Some(parent_frame_id)
                    },
                    iframe_node: iframe_node.clone(),
                    sandbox,
                    policy: policy.clone(),
                    document_referrer: document_referrer.clone(),
                    top_level_url: want
                        .ancestors
                        .last()
                        .cloned()
                        .unwrap_or_else(|| want.parent_url.clone()),
                },
            ) {
                // Reload: the old realm dies (M47 discipline),
                // and so do its isolated worlds (M204 H13) —
                // they share the old document.
                old.runtime.borrow_mut().release_document();
                self.drop_frame_worlds(tab_id, frame_id);
            }
            reg.by_node
                .insert(Rc::as_ptr(&iframe_node) as usize, frame_id);
            generation
        };
        self.frame_hosts.insert(frame_id, tab_id);

        // Init scripts (main-realm registrations for this tab)
        // run in the frame too — Playwright's addInitScript
        // contract. Sandbox-scoped ones stay out (Tier 1).
        if self.scripts_enabled {
            let init_entries: Vec<veyra_js::ScriptEntry> = self
                .init_scripts
                .iter()
                .filter(|script| {
                    script.sandbox.is_none() && self.init_script_applies(script, tab_id)
                })
                .map(|script| veyra_js::ScriptEntry {
                    source: script.source.clone(),
                    kind: veyra_js::ScriptKind::Classic,
                    defer: false,
                    async_: false,
                    order: 0,
                    invoke_if_callable: script.from_bidi,
                    url: Some(format!("init-script:{}", script.id)),
                    credentials_mode: None,
                    inline: false,
                    nonce: None,
                    element: None,
                })
                .collect();
            if !init_entries.is_empty() {
                let mut guard = runtime.borrow_mut();
                let _ = veyra_js::run_scripts(&mut *guard, &init_entries, false);
            }
            // Child page scripts: gated by sandbox
            // allow-scripts + CSP script-src (M201 H2/H3).
            // Init scripts above are automation, not page
            // script, and still run.
            let scripts_allowed =
                sandbox.is_none_or(|flags| flags.allow_scripts);
            let sources = if scripts_allowed {
                self.frame_script_sources(
                    &document,
                    &url,
                    &ctx_id,
                    &policy,
                    want.ancestors.last().map(|u| u.as_str()),
                )
            } else {
                HashMap::new()
            };
            let (entries, _skipped) =
                veyra_js::collect_scripts_with_sources(&document, &sources);
            let entries: Vec<veyra_js::ScriptEntry> = if scripts_allowed {
                entries
                    .into_iter()
                    .filter(|entry| {
                        if entry.inline {
                            policy.allows_inline_script(entry.nonce.as_deref())
                        } else {
                            entry.url.as_deref().is_none_or(|u| {
                                policy.allows_url("script-src", &url, u)
                            })
                        }
                    })
                    .collect()
            } else {
                Vec::new()
            };
            if !entries.is_empty() {
                let mut guard = runtime.borrow_mut();
                let _ = veyra_js::run_scripts(&mut *guard, &entries, true);
            }
        }
        {
            let mut guard = runtime.borrow_mut();
            guard.set_ready_state(ReadyState::Interactive);
            guard.dispatch_dom_content_loaded();
            guard.set_ready_state(ReadyState::Complete);
            guard.dispatch_load();
        }

        let info = FrameInfo {
            frame_id,
            tab_id,
            parent_frame_id,
            url,
            name: name.to_string(),
            generation,
        };
        if created {
            self.frame_events.push(FrameEvent::Created(info.clone()));
        }
        self.frame_events.push(FrameEvent::Navigated {
            info,
            initial: created,
        });
    }

    /// Fetch the frame document's external script sources
    /// (resolved URL → source), the `collect_scripts_with_sources`
    /// input. Failures are simply absent (skipped + counted by
    /// the collector), never faked.
    fn frame_script_sources(
        &mut self,
        document: &veyra_dom::Document,
        doc_url: &str,
        ctx_id: &str,
        policy: &veyra_core::DocumentPolicy,
        top_level: Option<&str>,
    ) -> HashMap<String, String> {
        let mut sources = HashMap::new();
        for node in descendants_inclusive(&document.root) {
            if node.borrow().tag_name() != Some("script") {
                continue;
            }
            let Some(src) = node
                .borrow()
                .get_attribute("src")
                .map(|s| s.to_string())
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let Some(mut resolved) = resolve_against(doc_url, &src) else {
                continue;
            };
            if sources.contains_key(&resolved) {
                continue;
            }
            // M202: UIR upgrade; SRI + referrerpolicy attrs.
            let integrity = node
                .borrow()
                .get_attribute("integrity")
                .map(|s| s.to_string());
            let element_referrer_policy = node
                .borrow()
                .get_attribute("referrerpolicy")
                .map(|v| v.trim().to_ascii_lowercase())
                .filter(|v| veyra_core::policy::is_referrer_policy(v));
            let key_url = resolved.clone();
            if policy.upgrade_insecure_requests() {
                if let Some(up) = veyra_core::upgraded_url(&resolved) {
                    resolved = up;
                }
            }
            if (resolved.starts_with("http://") || resolved.starts_with("https://"))
                && policy.allows_url("script-src", doc_url, &resolved)
                && !(policy.block_all_mixed_content()
                    && doc_url.starts_with("https://")
                    && resolved.starts_with("http://"))
            {
                let mut fr = FetchRequest::new(ctx_id, resolved.clone());
                fr.req_ctx = RequestContext::new(
                    Some(doc_url.to_string()),
                    RequestKind::Subresource,
                )
                .with_top_level(top_level.map(|u| u.to_string()));
                fr.req_ctx.referrer_policy = element_referrer_policy
                    .or_else(|| policy.referrer_policy.clone());
                if let Ok(resp) = self.http_client.borrow_mut().fetch_request(&fr) {
                    // M202 SRI: mismatch = script absent.
                    if let Some(metadata) = &integrity {
                        if !veyra_resource::verify_integrity(metadata, &resp.body)
                        {
                            continue;
                        }
                    }
                    sources.insert(key_url, resp.text_decoded());
                }
            }
        }
        sources
    }

    /// Fire `load` on the iframe element in the PARENT realm
    /// (bubbles=false, per spec).
    fn fire_iframe_load(&mut self, tab_id: u64, parent_frame_id: u64, node: &NodeRef) {
        let parent_runtime = if parent_frame_id == 0 {
            self.js_runtimes
                .get(&tab_id)
                .and_then(|tab| tab.runtime.clone())
        } else {
            self.frame_runtime(parent_frame_id).map(|(_, rt, _)| rt)
        };
        if let Some(rt) = parent_runtime {
            rt.borrow_mut().dispatch_event(node, "load", false, false);
        }
    }

    // -- Frame-addressed JS entry points (M179) ------------------
    // Mirror the worker shapes: layout first, run in the frame
    // runtime, then drain the tab (`after_js_for`) so frame-side
    // mutations/navigations land exactly like main-realm ones.

    pub fn evaluate_in_frame(
        &mut self,
        frame_id: u64,
        world: Option<&str>,
        source: &str,
    ) -> Result<JsValue, JsError> {
        self.layout_before_js();
        self.ensure_frame_world_key(frame_id, world)?;
        let Some((tab_id, runtime, _)) = self.frame_world_runtime(frame_id, world) else {
            return Err(JsError::new(format!("no such frame: {frame_id}")));
        };
        let out = runtime.borrow_mut().eval(source, "<devtools>");
        self.after_js_for(tab_id);
        out
    }

    #[cfg(feature = "js")]
    pub fn evaluate_awaited_in_frame(
        &mut self,
        frame_id: u64,
        world: Option<&str>,
        source: &str,
        wait: Option<std::time::Duration>,
    ) -> Result<JsValue, JsError> {
        self.layout_before_js();
        self.ensure_frame_world_key(frame_id, world)?;
        let Some((tab_id, runtime, _)) = self.frame_world_runtime(frame_id, world) else {
            return Err(JsError::new(format!("no such frame: {frame_id}")));
        };
        let start = runtime.borrow_mut().eval_awaited_start(source, "<devtools>");
        let out = match start {
            Ok(veyra_js::AwaitedStart::Settled(v)) => Ok(v),
            Ok(veyra_js::AwaitedStart::Pending(id)) => {
                self.drive_await_frame(tab_id, frame_id, world, id, wait)
            }
            Err(e) => Err(e),
        };
        self.after_js_for(tab_id);
        out
    }

    /// Drive a pending frame await: ticks ALL runtimes each
    /// round (frame timers tick via `tick_js`) and polls the
    /// await on the frame runtime — the `drive_await_worker`
    /// shape.
    #[cfg(feature = "js")]
    fn drive_await_frame(
        &mut self,
        tab_id: u64,
        frame_id: u64,
        world: Option<&str>,
        id: u64,
        wait: Option<std::time::Duration>,
    ) -> Result<JsValue, JsError> {
        let Some(bound) = wait else {
            if let Some((_, runtime, _)) = self.frame_world_runtime(frame_id, world) {
                runtime.borrow_mut().cancel_awaited(id);
            }
            return Err(JsError::new("promise did not settle after draining jobs")
                .with_filename("<devtools>"));
        };
        let deadline = std::time::Instant::now() + bound;
        loop {
            self.tick_js(std::time::Instant::now());
            let polled = match self.frame_world_runtime(frame_id, world) {
                Some((_, runtime, _)) => runtime.borrow_mut().poll_awaited(id, "<devtools>"),
                None => None,
            };
            if let Some(result) = polled {
                return result;
            }
            if std::time::Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        if let Some((_, runtime, _)) = self.frame_world_runtime(frame_id, world) {
            runtime.borrow_mut().cancel_awaited(id);
        }
        let _ = tab_id;
        Err(JsError::new("promise did not settle after draining jobs")
            .with_filename("<devtools>"))
    }

    #[cfg(feature = "js")]
    pub fn call_function_in_frame(
        &mut self,
        frame_id: u64,
        world: Option<&str>,
        function_source: &str,
        this: Option<veyra_js::CallArgument>,
        args: &[veyra_js::CallArgument],
        await_promise: bool,
        wait: Option<std::time::Duration>,
    ) -> Result<JsValue, JsError> {
        self.layout_before_js();
        self.ensure_frame_world_key(frame_id, world)?;
        let Some((tab_id, runtime, _)) = self.frame_world_runtime(frame_id, world) else {
            return Err(JsError::new(format!("no such frame: {frame_id}")));
        };
        // Node references resolve by sharedId into a wrapper
        // minted in the FRAME realm (the M111 rule).
        let this_object: Option<veyra_js::JsObjectId> = match this {
            None => None,
            Some(veyra_js::CallArgument::ObjectId(id)) => Some(id),
            Some(veyra_js::CallArgument::NodeSharedId(shared_id)) => {
                Some(self.resolve_node_shared_id_in_frame(frame_id, world, &shared_id)?)
            }
            Some(veyra_js::CallArgument::Value(_))
            | Some(veyra_js::CallArgument::Json(_)) => {
                return Err(JsError::new(
                    "callFunction `this` must be an object handle or a node reference",
                ));
            }
        };
        let mut resolved_args: Vec<veyra_js::CallArgument> = Vec::with_capacity(args.len());
        for arg in args {
            match arg {
                veyra_js::CallArgument::NodeSharedId(shared_id) => resolved_args.push(
                    veyra_js::CallArgument::ObjectId(
                        self.resolve_node_shared_id_in_frame(frame_id, world, shared_id)?,
                    ),
                ),
                other => resolved_args.push(other.clone()),
            }
        }
        // Cross-realm handle pre-validation (the sandbox rule).
        if let Some(id) = this_object {
            if !runtime.borrow_mut().object_exists(id) {
                return Err(JsError::new(format!("no such handle: {id}")));
            }
        }
        for arg in &resolved_args {
            if let veyra_js::CallArgument::ObjectId(id) = arg {
                if !runtime.borrow_mut().object_exists(*id) {
                    return Err(JsError::new(format!("no such handle: {id}")));
                }
            }
        }
        let start = runtime.borrow_mut().call_function_on_start(
            function_source,
            this_object,
            &resolved_args,
            await_promise,
        );
        let out = match start {
            Ok(veyra_js::AwaitedStart::Settled(v)) => Ok(v),
            Ok(veyra_js::AwaitedStart::Pending(id)) => {
                self.drive_await_frame(tab_id, frame_id, world, id, wait)
            }
            Err(e) => Err(e),
        };
        self.after_js_for(tab_id);
        out
    }

    #[cfg(feature = "js")]
    pub fn serialize_object_in_frame(
        &mut self,
        frame_id: u64,
        world: Option<&str>,
        id: veyra_js::JsObjectId,
        max_depth: u32,
    ) -> Option<veyra_js::SerializedValue> {
        let (_, runtime, _) = self.frame_world_runtime(frame_id, world)?;
        let out = runtime.borrow_mut().serialize_object(id, max_depth);
        out
    }

    #[cfg(not(feature = "js"))]
    pub fn evaluate_awaited_in_frame(
        &mut self,
        _frame_id: u64,
        _world: Option<&str>,
        _source: &str,
        _wait: Option<std::time::Duration>,
    ) -> Result<JsValue, JsError> {
        Err(JsError::new(
            "JavaScript is disabled in this build (feature `js` off)",
        ))
    }

    #[cfg(not(feature = "js"))]
    pub fn call_function_in_frame(
        &mut self,
        _frame_id: u64,
        _world: Option<&str>,
        _function_source: &str,
        _this: Option<veyra_js::CallArgument>,
        _args: &[veyra_js::CallArgument],
        _await_promise: bool,
        _wait: Option<std::time::Duration>,
    ) -> Result<JsValue, JsError> {
        Err(JsError::new(
            "JavaScript is disabled in this build (feature `js` off)",
        ))
    }

    #[cfg(not(feature = "js"))]
    pub fn serialize_object_in_frame(
        &mut self,
        _frame_id: u64,
        _world: Option<&str>,
        _id: veyra_js::JsObjectId,
        _max_depth: u32,
    ) -> Option<veyra_js::SerializedValue> {
        None
    }

    pub fn object_properties_in_frame(
        &mut self,
        frame_id: u64,
        world: Option<&str>,
        id: veyra_js::JsObjectId,
        own_only: bool,
    ) -> Result<Vec<veyra_js::ObjectProperty>, JsError> {
        let Some((_, runtime, _)) = self.frame_world_runtime(frame_id, world) else {
            return Err(JsError::new(format!("no such frame: {frame_id}")));
        };
        let out = runtime.borrow_mut().object_properties(id, own_only);
        out
    }

    pub fn release_object_in_frame(
        &mut self,
        frame_id: u64,
        world: Option<&str>,
        id: veyra_js::JsObjectId,
    ) -> Result<(), JsError> {
        let Some((_, runtime, _)) = self.frame_world_runtime(frame_id, world) else {
            return Err(JsError::new(format!("no such frame: {frame_id}")));
        };
        runtime.borrow_mut().release_object(id);
        Ok(())
    }

    /// Whether an object handle exists in a frame realm
    /// (M179) — the `script.disown` check.
    pub fn object_exists_in_frame(
        &mut self,
        frame_id: u64,
        world: Option<&str>,
        id: veyra_js::JsObjectId,
    ) -> bool {
        match self.frame_world_runtime(frame_id, world) {
            Some((_, runtime, _)) => runtime.borrow_mut().object_exists(id),
            None => false,
        }
    }

    /// Is the object a DOM node wrapper in a frame realm
    /// (M179)? The CDP `subtype: "node"` check for frame
    /// contexts.
    pub fn object_is_node_in_frame(
        &mut self,
        frame_id: u64,
        world: Option<&str>,
        id: veyra_js::JsObjectId,
    ) -> bool {
        match self.frame_world_runtime(frame_id, world) {
            Some((_, runtime, _)) => runtime.borrow_mut().is_node_object(id),
            None => false,
        }
    }

    /// Console entries recorded in a frame realm (M179) — the
    /// actor diffs these like the worker console.
    pub fn console_logs_in_frame(
        &self,
        frame_id: u64,
        world: Option<&str>,
    ) -> Vec<veyra_js::ConsoleEntry> {
        match self.frame_world_runtime(frame_id, world) {
            Some((_, runtime, _)) => runtime.borrow().console_logs().to_vec(),
            None => Vec::new(),
        }
    }

    /// Script errors recorded in a frame realm (M179).
    pub fn script_errors_in_frame(&self, frame_id: u64, world: Option<&str>) -> Vec<JsError> {
        match self.frame_world_runtime(frame_id, world) {
            Some((_, runtime, _)) => runtime.borrow().script_errors().to_vec(),
            None => Vec::new(),
        }
    }
}

/// Install the registry into a tab's main runtime and refresh
/// the top-window slots (M179). Called from `setup_js_for`
/// after hooks; sandbox runtimes get it in
/// `ensure_sandbox_runtime`.
pub(crate) fn install_registry_on_tab(tab: &mut TabJs, doc_url: &str, doc_root: &NodeRef) {
    {
        let mut registry = tab.frames.registry.borrow_mut();
        registry.top_runtime = tab.runtime.clone();
        registry.top_doc_root = Some(doc_root.clone());
        registry.top_url = doc_url.to_string();
        // M184: new top document — drop stale input states
        // (node pointers of the dead document).
        registry.clear_input_state();
    }
    if let Some(runtime) = &tab.runtime {
        runtime
            .borrow_mut()
            .set_frame_registry(tab.frames.registry.clone(), None);
    }
}
