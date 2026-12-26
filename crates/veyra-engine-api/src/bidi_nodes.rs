//! BiDi node references (M53): `browsingContext.locateNodes`,
//! the sharedId node store, `script.disown`, and the Tier 2
//! node shape for `script.evaluate` / `script.callFunction`
//! results.
//!
//! The store lives in the ENGINE, per tab, inside `TabJs` —
//! so it dies with the runtime on navigation / tab close
//! (M41), and can never hold a dead document root past its
//! realm. It holds WEAK refs: a lookup upgrades the weak ref;
//! a dead upgrade is `no such handle` (a stale sharedId is an
//! honest error, not a resurrection). Minted ids are
//! `"shared-<tab>-<n>"` (counter per tab), idempotent per node
//! pointer — locating the same node twice returns the same
//! sharedId.
//!
//! `script.disown` drops the BiDi-level mapping only: the
//! `__veyra_refs` entry stays until realm teardown (the plan's
//! §4 — no immediate Boa-side release).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};

use serde_json::{json, Value};
use veyra_dom::{descendants_inclusive, NodeKind, NodeRef};
use veyra_js::{inner_text, JsError, JsObjectId};
use veyra_style::{matches_selector_str, ComputedStyle};

use crate::{Engine, SharedRuntime};

/// The XHTML namespace (M48 `namespaceURI`): every HTML
/// element's namespace in Veyra.
pub const XHTML_NS: &str = "http://www.w3.org/1999/xhtml";

/// The per-tab BiDi node store: sharedId ↔ node (weak), plus
/// the reverse maps for idempotent minting and disown-by-handle.
/// Created fresh on every document load (a `TabJs` field).
pub(crate) struct BidiNodeStore {
    next: u64,
    by_id: HashMap<String, Weak<RefCell<veyra_dom::Node>>>,
    by_ptr: HashMap<usize, String>,
    by_handle: HashMap<JsObjectId, String>,
}

impl BidiNodeStore {
    pub(crate) fn new() -> Self {
        BidiNodeStore {
            next: 1,
            by_id: HashMap::new(),
            by_ptr: HashMap::new(),
            by_handle: HashMap::new(),
        }
    }

    /// The sharedId for `node`, minting a fresh one on first
    /// sight. Idempotent per node pointer: the same live node
    /// always maps to the same id. A dead entry under the same
    /// pointer (the old node freed, the pointer reused) is
    /// re-stored under the same id — the old node is gone, so
    /// the id now names the new node.
    pub(crate) fn mint(&mut self, tab_id: u64, node: &NodeRef) -> String {
        let ptr = Rc::as_ptr(node) as usize;
        if let Some(id) = self.by_ptr.get(&ptr) {
            let id = id.clone();
            self.by_id.insert(id.clone(), Rc::downgrade(node));
            return id;
        }
        let id = format!("shared-{tab_id}-{}", self.next);
        self.next += 1;
        self.by_ptr.insert(ptr, id.clone());
        self.by_id.insert(id.clone(), Rc::downgrade(node));
        id
    }

    /// Upgrade a sharedId to its node. A dead upgrade prunes
    /// all three maps' entries for the id and returns `None`
    /// (the caller maps it to `no such handle`).
    pub(crate) fn resolve(&mut self, shared_id: &str) -> Option<NodeRef> {
        let weak = self.by_id.get(shared_id)?;
        match weak.upgrade() {
            Some(node) => Some(node),
            None => {
                self.by_id.remove(shared_id);
                self.by_ptr.retain(|_, v| v.as_str() != shared_id);
                self.by_handle.retain(|_, v| v.as_str() != shared_id);
                None
            }
        }
    }

    /// Record that `handle` (a fresh `__veyra_refs` id minted
    /// for this node) names `shared_id`, so `script.disown`
    /// by handle can drop the mapping.
    pub(crate) fn record_handle(&mut self, shared_id: &str, handle: JsObjectId) {
        self.by_handle.insert(handle, shared_id.to_string());
    }

    /// Drop every mapping for `shared_id`. `false` = the id
    /// was never minted (or already disowned).
    pub(crate) fn disown_shared(&mut self, shared_id: &str) -> bool {
        if self.by_id.remove(shared_id).is_none() {
            return false;
        }
        self.by_ptr.retain(|_, v| v.as_str() != shared_id);
        self.by_handle.retain(|_, v| v.as_str() != shared_id);
        true
    }

    /// Drop the sharedId named by `handle` (if any). `None` =
    /// no mapping for this handle (a plain JS object handle, or
    /// an already-disowned node).
    pub(crate) fn disown_handle(&mut self, handle: JsObjectId) -> Option<String> {
        let shared = self.by_handle.remove(&handle)?;
        // M111: one node has one wrapper per realm — disowning
        // one realm's handle drops ONLY that handle. The
        // sharedId mapping (by_id/by_ptr) survives while any
        // handle for the node remains: Puppeteer's `page.$`
        // disowns the sandbox wrapper (handle 12) and keeps
        // using the main-realm wrapper (handle 16) for the same
        // node — dropping the sharedId here made the next call
        // fail with `no such handle: shared-2-2`. The mapping
        // drops only when the LAST handle for the node is gone.
        if !self.by_handle.values().any(|v| v == &shared) {
            self.disown_shared(&shared);
        }
        Some(shared)
    }
}

/// A `browsingContext.locateNodes` locator, parsed by the BiDi
/// dispatcher (the JSON lives there; the engine only ever sees
/// this enum). The `context` variant carries the raw context id
/// string; `Unknown` carries the raw `type` string.
#[derive(Debug, Clone)]
pub enum BidiLocator {
    Css(String),
    InnerText {
        value: String,
        ignore_case: bool,
        match_type: InnerTextMatch,
        max_depth: Option<usize>,
    },
    Context(String),
    Xpath(String),
    Accessibility {
        name: Option<String>,
        role: Option<String>,
    },
    Unknown(String),
}

/// `innerText` locator match mode: `full` = equality,
/// `partial` = contains.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InnerTextMatch {
    Full,
    Partial,
}

/// One `locateNodes` start node, as the client sent it: a
/// `sharedId` (primary) and/or a `handle` (fallback — the shape
/// `evaluateHandle` results carry). At least one must be set.
#[derive(Debug, Clone)]
pub struct BidiStartNode {
    pub shared_id: Option<String>,
    pub handle: Option<JsObjectId>,
}

/// One `script.disown` handle: a sharedId, or a `__veyra_refs`
/// id (the shape Puppeteer's `destroyHandles` sends — bare
/// strings, not SharedReference objects).
#[derive(Debug, Clone)]
pub enum BidiDisownHandle {
    SharedId(String),
    Handle(JsObjectId),
}

/// The `accessibility` locator walk (M164, spec "collect nodes
/// using accessibility attributes"): depth-first pre-order; the
/// node itself is checked when it is an Element, then the
/// recursion descends into element children only (a non-Element
/// context node never matches, but its element children are
/// still searched). Exact, case-sensitive equality on both
/// fields; `name: ""` matches nameless elements (their
/// accessible name IS `""`) — no special case. No visibility
/// filter: the role/name computation is the same one the tree
/// builder uses, and it computes a hidden node's own name.
fn walk_accessibility(
    node: &NodeRef,
    matcher: &mut crate::ax::AxRoleName,
    name: &Option<String>,
    role: &Option<String>,
    seen: &mut HashSet<usize>,
    matched: &mut Vec<NodeRef>,
) {
    if matches!(node.borrow().kind, NodeKind::Element(_)) {
        let (computed_role, computed_name) = matcher.role_and_name(node);
        let role_ok = role.as_ref().map_or(true, |w| w == &computed_role);
        let name_ok = name.as_ref().map_or(true, |w| w == &computed_name);
        if role_ok && name_ok && seen.insert(Rc::as_ptr(node) as usize) {
            matched.push(node.clone());
        }
    }
    for child in node.borrow().children.iter() {
        if matches!(child.borrow().kind, NodeKind::Element(_)) {
            walk_accessibility(child, matcher, name, role, seen, matched);
        }
    }
}

/// The engine-side locate/disown failure, mapped to BiDi wire
/// error codes by the dispatcher. The message is the wire
/// message verbatim.
#[derive(Debug, Clone)]
pub enum BidiNodeError {
    InvalidArgument(String),
    /// M164: the `accessibility` locator with neither `role`
    /// nor `name` — the spec names this `invalid selector`,
    /// a distinct code from `invalid argument` (WPT
    /// distinguishes it).
    InvalidSelector(String),
    NoSuchHandle(String),
    NoSuchBrowsingContext(String),
    UnsupportedOperation(String),
}

impl BidiNodeError {
    pub fn message(&self) -> &str {
        match self {
            BidiNodeError::InvalidArgument(m)
            | BidiNodeError::InvalidSelector(m)
            | BidiNodeError::NoSuchHandle(m)
            | BidiNodeError::NoSuchBrowsingContext(m)
            | BidiNodeError::UnsupportedOperation(m) => m,
        }
    }
}

/// `querySelectorAll` core, engine-side: descendants of `node`
/// (excluding `node` itself), in document order, through the
/// FULL selector engine (`matches_selector_str` — the same
/// function the in-page `querySelectorAll` uses, so driver CSS
/// == in-page CSS; NOT the `query_selector_all_simple` subset).
/// An invalid selector is an error, never a silent empty result.
fn select_descendants(node: &NodeRef, selector: &str) -> Result<Vec<NodeRef>, String> {
    let mut out = Vec::new();
    for candidate in descendants_inclusive(node) {
        if Rc::ptr_eq(&candidate, node) {
            continue;
        }
        let matches = matches_selector_str(&candidate, selector)
            .map_err(|e| format!("invalid selector {selector:?}: {e}"))?;
        if matches {
            out.push(candidate);
        }
    }
    Ok(out)
}

/// `innerText` locator walk: elements in `root`'s subtree
/// (excluding `root` itself — the `querySelectorAll` shape),
/// in document order, whose M48 `innerText` matches. `depth`
/// is 1 for `root`'s children; an element is a candidate only
/// when `depth <= max_depth` (when set), and the walk does not
/// descend past `max_depth`. `innerText` is computed per
/// element (O(subtree) each — the same cost class as the
/// selector engine's O(n) parses; fixtures are small).
fn walk_inner_text(
    root: &NodeRef,
    value: &str,
    ignore_case: bool,
    match_type: &InnerTextMatch,
    max_depth: Option<usize>,
    style: &dyn Fn(&NodeRef) -> Option<Rc<ComputedStyle>>,
    out: &mut Vec<NodeRef>,
) {
    fn rec(
        node: &NodeRef,
        depth: usize,
        value: &str,
        ignore_case: bool,
        match_type: &InnerTextMatch,
        max_depth: Option<usize>,
        style: &dyn Fn(&NodeRef) -> Option<Rc<ComputedStyle>>,
        out: &mut Vec<NodeRef>,
    ) {
        for child in node.borrow().children.clone() {
            let child_depth = depth + 1;
            if child.borrow().is_element()
                && max_depth.map_or(true, |m| child_depth <= m)
            {
                let text = inner_text(&child, style);
                let matched = match (match_type, ignore_case) {
                    (InnerTextMatch::Full, false) => text == value,
                    (InnerTextMatch::Full, true) => {
                        text.to_lowercase() == value.to_lowercase()
                    }
                    (InnerTextMatch::Partial, false) => text.contains(value),
                    (InnerTextMatch::Partial, true) => text
                        .to_lowercase()
                        .contains(&value.to_lowercase()),
                };
                if matched {
                    out.push(child.clone());
                }
            }
            if max_depth.map_or(true, |m| child_depth < m) {
                rec(
                    &child, child_depth, value, ignore_case, match_type, max_depth, style,
                    out,
                );
            }
        }
    }
    rec(root, 0, value, ignore_case, match_type, max_depth, style, out);
}

impl Engine {
    /// Resolve one `locateNodes` start node to its DOM node.
    /// `sharedId` first; `handle` falls back through the JS
    /// runtime (the node wrapper). A stale sharedId is
    /// `no such handle`; a handle that exists but is not a node
    /// wrapper is `invalid argument`; a handle that exists
    /// nowhere is `no such handle`.
    fn bidi_resolve_start_node(
        &mut self,
        start: &BidiStartNode,
    ) -> Result<NodeRef, BidiNodeError> {
        if let Some(shared_id) = &start.shared_id {
            return self
                .tab_js()
                .bidi_node_store
                .resolve(shared_id)
                .ok_or_else(|| {
                    BidiNodeError::NoSuchHandle(format!("no such handle: {shared_id}"))
                });
        }
        let Some(handle) = start.handle else {
            return Err(BidiNodeError::InvalidArgument(
                "start node needs sharedId or handle".to_string(),
            ));
        };
        let Some(mut rt) = self.tab_js().runtime_mut() else {
            return Err(BidiNodeError::NoSuchHandle(format!(
                "no such handle: {handle}"
            )));
        };
        if rt.is_node_object(handle) {
            return rt
                .node_for_object_id(handle)
                .map_err(|e| BidiNodeError::InvalidArgument(e.message));
        }
        if rt.object_exists(handle) {
            return Err(BidiNodeError::InvalidArgument(format!(
                "start node handle {handle} is not a DOM node"
            )));
        }
        Err(BidiNodeError::NoSuchHandle(format!(
            "no such handle: {handle}"
        )))
    }

    /// The `__veyra_refs` id for a sharedId: resolve the node,
    /// then mint a FRESH wrapper id for it (the M34 rule — one
    /// fresh id per resolve, so releasing one handle never kills
    /// another handle to the same node). The fresh id is
    /// recorded in the store, so `script.disown` by handle can
    /// drop the mapping. Unknown sharedId → `no such handle`.
    fn bidi_handle_for_shared_id(
        &mut self,
        shared_id: &str,
        sandbox: Option<&str>,
    ) -> Result<JsObjectId, BidiNodeError> {
        let node = self
            .tab_js()
            .bidi_node_store
            .resolve(shared_id)
            .ok_or_else(|| {
                BidiNodeError::NoSuchHandle(format!("no such handle: {shared_id}"))
            })?;
        // M111: the wrapper is minted in the RUNNING realm's
        // refs — a node passed into a sandbox callFunction must
        // resolve to a wrapper that realm holds (Puppeteer's
        // `page.$` passes the main-realm document into its
        // internal sandbox realm; minting in the main runtime
        // made the sandbox pre-validation reject it).
        let id = {
            let Some(rt) = Self::running_runtime(&mut *self.tab_js(), sandbox) else {
                return Err(BidiNodeError::InvalidArgument(
                    "no JavaScript runtime: no document loaded".to_string(),
                ));
            };
            // M121: bind the `RefMut` — a temporary here would
            // outlive the `Rc` it borrows (tail-expression
            // temporaries drop after the block's locals).
            let mut guard = rt.borrow_mut();
            guard.object_id_for_node(&node)
                .map_err(|e| BidiNodeError::InvalidArgument(e.message))?
        };
        self.tab_js()
            .bidi_node_store
            .record_handle(shared_id, id);
        Ok(id)
    }

    /// One node's `NodeRemoteValue` (spec `Script.NodeRemoteValue`):
    /// `{type: 'node', sharedId, handle, value: NodeProperties}`
    /// — the sharedId is minted idempotently, the handle is a
    /// fresh `__veyra_refs` id for the node's wrapper (recorded,
    /// so disown-by-handle works). `max_dom_depth` controls the
    /// `children` recursion (0 = no children).
    fn bidi_node_remote_value(
        &mut self,
        node: &NodeRef,
        max_dom_depth: u32,
        sandbox: Option<&str>,
    ) -> Result<Value, BidiNodeError> {
        self.bidi_node_remote_value_in(node, max_dom_depth, sandbox, None)
    }

    /// Frame-aware `bidi_node_remote_value` (M179): with
    /// `frame: Some(id)` the handle is minted in the FRAME
    /// realm's refs and the sharedId in the owning tab's store
    /// (sharedIds stay realm-independent, the M111 rule).
    fn bidi_node_remote_value_in(
        &mut self,
        node: &NodeRef,
        max_dom_depth: u32,
        sandbox: Option<&str>,
        frame: Option<u64>,
    ) -> Result<Value, BidiNodeError> {
        let tab_id = match frame {
            Some(frame_id) => self.frame_tab(frame_id).unwrap_or_else(|| self.browser.active_tab().id),
            None => self.browser.active_tab().id,
        };
        let shared_id = self.tab_js().bidi_node_store.mint(tab_id, node);
        // M111: the handle is minted in the RUNNING realm's refs
        // (see `bidi_handle_for_shared_id`): a node returned by
        // a sandbox call must carry a handle that realm holds,
        // or a later call in that realm cannot use it.
        let handle = {
            let runtime: Option<SharedRuntime> = match frame {
                Some(frame_id) => self.frame_runtime(frame_id).map(|(_, rt, _)| rt),
                None => Self::running_runtime(&mut *self.tab_js(), sandbox),
            };
            let Some(rt) = runtime else {
                return Err(BidiNodeError::InvalidArgument(
                    "no JavaScript runtime: no document loaded".to_string(),
                ));
            };
            // M121: bind the `RefMut` (see above).
            let mut guard = rt.borrow_mut();
            guard.object_id_for_node(node)
                .map_err(|e| BidiNodeError::InvalidArgument(e.message))?
        };
        self.tab_js()
            .bidi_node_store
            .record_handle(&shared_id, handle);
        let value = self.bidi_node_properties_in(node, max_dom_depth, sandbox, frame)?;
        Ok(json!({
            "type": "node",
            "sharedId": shared_id,
            "handle": handle.to_string(),
            "value": value,
        }))
    }

    /// One node's `NodeProperties`: `nodeType`,
    /// `childNodeCount`, `attributes` (elements only, as a MAP
    /// — the spec shape, NOT CDP's flat array), `localName`
    /// (elements), `namespaceURI` (elements, XHTML), `nodeValue`
    /// (text/comment), `children` only when `max_dom_depth > 0`
    /// (each child a full NodeRemoteValue, recursively to that
    /// depth). `shadowRoot` (M180) is the host's shadow root as
    /// a NodeRemoteValue when one exists (omitted otherwise);
    /// `mode` is present on a shadow root node itself.
    fn bidi_node_properties_in(
        &mut self,
        node: &NodeRef,
        max_dom_depth: u32,
        sandbox: Option<&str>,
        frame: Option<u64>,
    ) -> Result<Value, BidiNodeError> {
        let (node_type, local_name, node_value, attributes, is_element) = {
            let n = node.borrow();
            match &n.kind {
                NodeKind::Document => (9, None, None, None, false),
                NodeKind::DocumentType { .. } => (10, None, None, None, false),
                NodeKind::Element(data) => (
                    1,
                    Some(data.tag.clone()),
                    None,
                    Some(data.attributes.clone()),
                    true,
                ),
                NodeKind::Text(text) => (3, None, Some(text.clone()), None, false),
                // M243: CDATA / PI nodes (DOMParser XML).
                NodeKind::CdataSection(text) => (4, None, Some(text.clone()), None, false),
                NodeKind::ProcessingInstruction { data, .. } => {
                    (7, None, Some(data.clone()), None, false)
                }
                NodeKind::Comment(text) => (8, None, Some(text.clone()), None, false),
                NodeKind::DocumentFragment | NodeKind::ShadowRoot { .. } => {
                    (11, None, None, None, false)
                }
            }
        };
        let shadow_root: Option<NodeRef> = node.borrow().shadow_root.clone();
        let shadow_mode = node.borrow().shadow_mode();
        let children: Vec<NodeRef> = node.borrow().children.clone();
        let mut obj = serde_json::Map::new();
        obj.insert("nodeType".to_string(), json!(node_type));
        obj.insert("childNodeCount".to_string(), json!(children.len()));
        if let Some(attrs) = attributes {
            let map: serde_json::Map<String, Value> = attrs
                .into_iter()
                .map(|a| (a.name.clone(), json!(a.value)))
                .collect();
            obj.insert("attributes".to_string(), Value::Object(map));
        }
        if let Some(name) = local_name {
            obj.insert("localName".to_string(), json!(name));
        }
        if is_element {
            obj.insert("namespaceURI".to_string(), json!(XHTML_NS));
        }
        if let Some(v) = node_value {
            obj.insert("nodeValue".to_string(), json!(v));
        }
        if let Some(mode) = shadow_mode {
            obj.insert(
                "mode".to_string(),
                json!(match mode {
                    veyra_dom::ShadowMode::Open => "open",
                    veyra_dom::ShadowMode::Closed => "closed",
                }),
            );
        }
        if let Some(root) = shadow_root {
            let value = self.bidi_node_remote_value_in(
                &root,
                max_dom_depth,
                sandbox,
                frame,
            )?;
            obj.insert("shadowRoot".to_string(), value);
        }
        if max_dom_depth > 0 {
            let mut kids = Vec::with_capacity(children.len());
            for child in &children {
                kids.push(self.bidi_node_remote_value_in(
                    child,
                    max_dom_depth - 1,
                    sandbox,
                    frame,
                )?);
            }
            obj.insert("children".to_string(), Value::Array(kids));
        }
        Ok(Value::Object(obj))
    }

    /// BiDi `browsingContext.locateNodes` (M53): run `locator`
    /// against the live DOM of `tab_id` and return one
    /// NodeRemoteValue per match, in document order (start
    /// nodes in the order given, de-duplicated by pointer when
    /// subtrees overlap). `max_node_count` caps AFTER matching;
    /// `max_dom_depth` controls `children` in NodeProperties.
    ///
    /// Locator semantics: `css` = the full selector engine
    /// from the document root (or each start node's subtree,
    /// descendants only — the `querySelectorAll` shape);
    /// `innerText` = the M48 style-aware getter per element
    /// (full = equality, partial = contains; `ignoreCase`
    /// folds both sides; `maxDepth` limits the search depth —
    /// the root's children are depth 1); `context` = `[]` for
    /// a valid context id (no sub-frames exist — a top-level
    /// context has no owning element); `xpath` = the M103
    /// XPath 1.0 core, evaluated once per start node (the
    /// expression is evaluated with the start node as context;
    /// axes may walk the whole document — a non-node-set result
    /// is `invalid argument`); `accessibility` = the M164 arm
    /// (spec "locate nodes using accessibility attributes":
    /// exact case-sensitive role/name match against the
    /// computed role + accessible name from `ax.rs`, the start
    /// node itself checked, element children only, no
    /// visibility filter; neither field is `invalid selector`,
    /// a non-string field is `invalid argument` at parse
    /// time); unknown `type` = `invalid argument`. The
    /// unknown-context check runs before the locator dispatch.
    /// Layout runs first so the style snapshot the innerText
    /// walk reads is current (a no-op when the tree is clean).
    pub fn bidi_locate_nodes(
        &mut self,
        tab_id: u64,
        locator: BidiLocator,
        max_node_count: Option<usize>,
        max_dom_depth: u32,
        start_nodes: Vec<BidiStartNode>,
    ) -> Result<Vec<Value>, BidiNodeError> {
        self.bidi_locate_nodes_inner(tab_id, locator, max_node_count, max_dom_depth, start_nodes, None)
    }

    /// `browsingContext.locateNodes` against a child frame's
    /// document (M179): same locator semantics, rooted at the
    /// frame document, handles minted in the frame realm.
    pub fn bidi_locate_nodes_in_frame(
        &mut self,
        frame_id: u64,
        locator: BidiLocator,
        max_node_count: Option<usize>,
        max_dom_depth: u32,
        start_nodes: Vec<BidiStartNode>,
    ) -> Result<Vec<Value>, BidiNodeError> {
        let Some(tab_id) = self.frame_tab(frame_id) else {
            return Err(BidiNodeError::NoSuchBrowsingContext(format!(
                "no such browsing context: {frame_id}"
            )));
        };
        self.bidi_locate_nodes_inner(
            tab_id,
            locator,
            max_node_count,
            max_dom_depth,
            start_nodes,
            Some(frame_id),
        )
    }

    fn bidi_locate_nodes_inner(
        &mut self,
        tab_id: u64,
        locator: BidiLocator,
        max_node_count: Option<usize>,
        max_dom_depth: u32,
        start_nodes: Vec<BidiStartNode>,
        frame: Option<u64>,
    ) -> Result<Vec<Value>, BidiNodeError> {
        if !self.browser.switch_to_tab(tab_id) {
            return Err(BidiNodeError::NoSuchBrowsingContext(format!(
                "no such browsing context: {tab_id}"
            )));
        }
        if let BidiLocator::Context(ctx) = &locator {
            // M179: a child-frame context id is valid too; the
            // owning-element lookup is not implemented (empty
            // result, recorded in the evaluation doc).
            let exists = self
                .browser
                .tabs()
                .iter()
                .any(|t| t.id.to_string() == *ctx)
                || ctx
                    .parse::<u64>()
                    .map(|id| self.frame_tab(id).is_some())
                    .unwrap_or(false);
            if !exists {
                return Err(BidiNodeError::NoSuchBrowsingContext(format!(
                    "no such browsing context: {ctx}"
                )));
            }
            // M184: a child-frame context locates its owning
            // iframe element (Puppeteer frameElement() ->
            // boundingBox offset chain). Top-level = no owner.
            if let Ok(frame_id) = ctx.parse::<u64>() {
                if self.frame_tab(frame_id) == Some(tab_id) {
                    let registry = self.tab_js().frames.registry.clone();
                    let iframe_node = registry
                        .borrow()
                        .frames
                        .get(&frame_id)
                        .map(|e| e.iframe_node.clone());
                    if let Some(node) = iframe_node {
                        let value = self.bidi_node_remote_value_in(
                            &node,
                            max_dom_depth,
                            None,
                            frame,
                        )?;
                        return Ok(vec![value]);
                    }
                }
            }
            return Ok(Vec::new());
        }
        // M103: the xpath rejection is gone — the M53 rejection
        // was "Veyra has no XPath engine"; the engine exists now.
        // M164: the accessibility rejection is gone too — the
        // tree exists since M153 (the M53 message was stale);
        // the arm below implements it.
        if let BidiLocator::Unknown(t) = &locator {
            return Err(BidiNodeError::InvalidArgument(format!(
                "unknown locator type {t:?}"
            )));
        }
        // M164: neither `role` nor `name` is `invalid
        // selector` (spec step 1). Checked here — before any
        // document or runtime use — so the error is honest in
        // every build (the stub build has no runtime to mint
        // handles through).
        if let BidiLocator::Accessibility {
            name: None,
            role: None,
        } = &locator
        {
            return Err(BidiNodeError::InvalidSelector(
                "accessibility locator needs a role and/or a name".to_string(),
            ));
        }
        let frame_root = frame.and_then(|frame_id| {
            self.frame_runtime(frame_id).map(|(_, _, root)| root)
        });
        let Some(root) = frame_root.or_else(|| {
            self.browser
                .active_tab()
                .document
                .as_ref()
                .map(|d| d.root.clone())
        }) else {
            return Err(BidiNodeError::InvalidArgument(
                "no document loaded".to_string(),
            ));
        };
        self.layout_before_js();
        let roots: Vec<NodeRef> = if start_nodes.is_empty() {
            // Cloned, not moved: the xpath arm below still needs
            // the document root for its order map.
            vec![root.clone()]
        } else {
            let mut v = Vec::with_capacity(start_nodes.len());
            for s in &start_nodes {
                v.push(self.bidi_resolve_start_node(s)?);
            }
            v
        };
        let mut matched: Vec<NodeRef> = Vec::new();
        let mut seen: HashSet<usize> = HashSet::new();
        match &locator {
            BidiLocator::Css(selector) => {
                for r in &roots {
                    let found = select_descendants(r, selector)
                        .map_err(BidiNodeError::InvalidArgument)?;
                    for n in found {
                        if seen.insert(Rc::as_ptr(&n) as usize) {
                            matched.push(n);
                        }
                    }
                }
            }
            BidiLocator::InnerText {
                value,
                ignore_case,
                match_type,
                max_depth,
            } => {
                let snapshot = self.tab_js().style_snapshot.clone();
                let style =
                    |n: &NodeRef| snapshot.borrow().get(&(Rc::as_ptr(n) as usize)).cloned();
                for r in &roots {
                    let mut found = Vec::new();
                    walk_inner_text(
                        r, value, *ignore_case, match_type, *max_depth, &style, &mut found,
                    );
                    for n in found {
                        if seen.insert(Rc::as_ptr(&n) as usize) {
                            matched.push(n);
                        }
                    }
                }
            }
            BidiLocator::Xpath(expr) => {
                for r in &roots {
                    let outcome =
                        veyra_js::xpath::evaluate_xpath_simple(&root, r, expr).map_err(|e| {
                            BidiNodeError::InvalidArgument(format!("invalid xpath: {e}"))
                        })?;
                    let Some(nodes) = outcome.nodes else {
                        return Err(BidiNodeError::InvalidArgument(
                            "xpath expression did not evaluate to a node-set".to_string(),
                        ));
                    };
                    for n in nodes {
                        if seen.insert(Rc::as_ptr(&n) as usize) {
                            matched.push(n);
                        }
                    }
                }
            }
            BidiLocator::Accessibility { name, role } => {
                // The neither-field case is `invalid selector`,
                // checked before the match (above). Unknown
                // roles are NOT an error — the computed role
                // simply never equals them, so the result is
                // empty.
                // One matcher per call: the `id_index` is
                // built once (aria-labelledby resolution),
                // then every element is matched through the
                // tree builder's own role/name computation
                // (D1 — no parallel implementation, no walk
                // of the pruned tree). The matcher borrows
                // `self` as the `AxContext`; it is dropped
                // at the end of this arm, before the
                // serialization below needs `self` again.
                let mut matcher = crate::ax::AxRoleName::new(&root, self);
                for r in &roots {
                    walk_accessibility(r, &mut matcher, name, role, &mut seen, &mut matched);
                }
            }
            _ => unreachable!("locator variants handled above"),
        }
        let capped: Vec<NodeRef> = match max_node_count {
            Some(n) => matched.into_iter().take(n).collect(),
            None => matched,
        };
        let mut out = Vec::with_capacity(capped.len());
        for node in &capped {
            // `locateNodes` is context-scoped (no realm): its
            // handles are minted in the main realm, as before.
            out.push(self.bidi_node_remote_value_in(node, max_dom_depth, None, frame)?);
        }
        Ok(out)
    }

    /// BiDi `script.disown` (M53): drop the named mappings.
    /// A sharedId drops its node mapping (unknown id →
    /// `no such handle`); a handle drops the mapping its id
    /// names (if any) — a known non-node handle is a
    /// mapping-only no-op (there is nothing to drop and the
    /// Boa ref stays until realm teardown, per the plan's §4);
    /// an unknown handle id is `no such handle`. Fail-fast:
    /// the first bad handle aborts the rest (documented).
    /// Main-realm shorthand for `bidi_disown_in_realm` (M111).
    pub fn bidi_disown(
        &mut self,
        tab_id: u64,
        handles: Vec<BidiDisownHandle>,
    ) -> Result<(), BidiNodeError> {
        self.bidi_disown_in_realm(tab_id, handles, None)
    }

    /// Realm-aware `bidi_disown` (M111): a handle is checked
    /// against the RUNNING realm's refs — a handle disowned in
    /// the wrong realm is `no such handle` (the node-store
    /// mapping itself is realm-independent, so a sharedId
    /// disown is identical in every realm).
    pub fn bidi_disown_in_realm(
        &mut self,
        tab_id: u64,
        handles: Vec<BidiDisownHandle>,
        sandbox: Option<&str>,
    ) -> Result<(), BidiNodeError> {
        if !self.browser.switch_to_tab(tab_id) {
            return Err(BidiNodeError::NoSuchBrowsingContext(format!(
                "no such browsing context: {tab_id}"
            )));
        }
        for handle in handles {
            match handle {
                BidiDisownHandle::SharedId(id) => {
                    if !self.tab_js().bidi_node_store.disown_shared(&id) {
                        return Err(BidiNodeError::NoSuchHandle(format!(
                            "no such handle: {id}"
                        )));
                    }
                }
                BidiDisownHandle::Handle(id) => {
                    if self.tab_js().bidi_node_store.disown_handle(id).is_some() {
                        continue;
                    }
                    let exists = match sandbox {
                        Some(name) => {
                            match self.ensure_sandbox_runtime(tab_id, name) {
                                Ok(()) => match self.tab_js().sandbox_mut(name) {
                                    Some(mut rt) => rt.object_exists(id),
                                    None => false,
                                },
                                Err(_) => false,
                            }
                        }
                        None => match self.tab_js().runtime_mut() {
                            Some(mut rt) => rt.object_exists(id),
                            None => false,
                        },
                    };
                    if !exists {
                        return Err(BidiNodeError::NoSuchHandle(format!(
                            "no such handle: {id}"
                        )));
                    }
                    // Known non-node handle: no mapping to drop.
                }
            }
        }
        Ok(())
    }

    /// Realm-aware `bidi_disown` for a worker realm (M120):
    /// mirrors `bidi_disown_in_realm` with the worker runtime
    /// as the handle scope — a handle disowned in the wrong
    /// realm is `no such handle`. A sharedId disown is
    /// identical (the node-store mapping is realm-independent,
    /// and a worker has no nodes of its own). A known
    /// non-node handle is a mapping-only no-op (the Boa ref
    /// stays until worker teardown, per the M53 plan's §4).
    pub fn bidi_disown_in_worker(
        &mut self,
        tab_id: u64,
        worker_id: u64,
        handles: Vec<BidiDisownHandle>,
    ) -> Result<(), BidiNodeError> {
        if !self.browser.switch_to_tab(tab_id) {
            return Err(BidiNodeError::NoSuchBrowsingContext(format!(
                "no such browsing context: {tab_id}"
            )));
        }
        for handle in handles {
            match handle {
                BidiDisownHandle::SharedId(id) => {
                    if !self.tab_js().bidi_node_store.disown_shared(&id) {
                        return Err(BidiNodeError::NoSuchHandle(format!(
                            "no such handle: {id}"
                        )));
                    }
                }
                BidiDisownHandle::Handle(id) => {
                    if self.tab_js().bidi_node_store.disown_handle(id).is_some() {
                        continue;
                    }
                    let exists = match self
                        .js_runtimes
                        .get_mut(&tab_id)
                        .and_then(|tab| tab.worker_runtimes.get_mut(&worker_id))
                    {
                        Some(w) => w.runtime.borrow_mut().object_exists(id),
                        None => false,
                    };
                    if !exists {
                        return Err(BidiNodeError::NoSuchHandle(format!(
                            "no such handle: {id}"
                        )));
                    }
                    // Known non-node handle: no mapping to drop.
                }
            }
        }
        Ok(())
    }

    /// The Tier 2 node shape for a `script.evaluate` /
    /// `script.callFunction` result: when the result object
    /// `object_id` wraps a DOM node, its NodeRemoteValue
    /// (`{type: 'node', sharedId, handle, value}` with
    /// `maxDomDepth` 0 — no children). `None` = not a node
    /// (or no runtime / no such target) — the caller keeps the
    /// existing `{type: 'object', handle}` behaviour.
    /// Main-realm shorthand for `bidi_node_for_object_in_realm`
    /// (M111).
    pub fn bidi_node_for_object(
        &mut self,
        tab_id: u64,
        object_id: JsObjectId,
    ) -> Option<Value> {
        self.bidi_node_for_object_in_realm(tab_id, object_id, None)
    }

    /// Realm-aware `bidi_node_for_object` (M111): the node
    /// check runs in the RUNNING realm's refs — a node obtained
    /// in one realm resolves to the SAME BiDi `sharedId` in
    /// another (the node store lives in `TabJs`, not in a
    /// runtime), so a foreign handle that IS a node wrapper in
    /// its own realm still maps to the same node here only when
    /// the running realm holds a wrapper for it.
    pub fn bidi_node_for_object_in_realm(
        &mut self,
        tab_id: u64,
        object_id: JsObjectId,
        sandbox: Option<&str>,
    ) -> Option<Value> {
        if !self.browser.switch_to_tab(tab_id) {
            return None;
        }
        let node = {
            if let Some(name) = sandbox {
                if self.ensure_sandbox_runtime(tab_id, name).is_err() {
                    return None;
                }
            }
            let Some(rt) = Self::running_runtime(&mut *self.tab_js(), sandbox) else {
                return None;
            };
            // M121: bind the `RefMut` (see above).
            let mut guard = rt.borrow_mut();
            if !guard.is_node_object(object_id) {
                return None;
            }
            guard.node_for_object_id(object_id).ok()?
        };
        self.bidi_node_remote_value(&node, 0, sandbox).ok()
    }

    /// Resolve a `CallArgument::NodeSharedId` (BiDi) to the
    /// object id the runtime takes — shared by `this` and
    /// argument resolution in `call_function_on` (lib.rs).
    /// Unknown sharedId → the `"no such handle: …"` host error
    /// the BiDi dispatcher maps to the wire code (the CDP path
    /// never produces this variant).
    pub(crate) fn resolve_node_shared_id(
        &mut self,
        shared_id: &str,
        sandbox: Option<&str>,
    ) -> Result<JsObjectId, JsError> {
        self.bidi_handle_for_shared_id(shared_id, sandbox)
            .map_err(|e| JsError::new(e.message().to_string()))
    }

    /// Realm-aware `bidi_disown` for a frame realm (M179):
    /// mirrors `bidi_disown_in_worker` with the frame runtime
    /// as the handle scope.
    pub fn bidi_disown_in_frame(
        &mut self,
        frame_id: u64,
        handles: Vec<BidiDisownHandle>,
    ) -> Result<(), BidiNodeError> {
        let Some(tab_id) = self.frame_tab(frame_id) else {
            return Err(BidiNodeError::NoSuchBrowsingContext(format!(
                "no such browsing context: {frame_id}"
            )));
        };
        if !self.browser.switch_to_tab(tab_id) {
            return Err(BidiNodeError::NoSuchBrowsingContext(format!(
                "no such browsing context: {tab_id}"
            )));
        }
        for handle in handles {
            match handle {
                BidiDisownHandle::SharedId(id) => {
                    if !self.tab_js().bidi_node_store.disown_shared(&id) {
                        return Err(BidiNodeError::NoSuchHandle(format!(
                            "no such handle: {id}"
                        )));
                    }
                }
                BidiDisownHandle::Handle(id) => {
                    if self.tab_js().bidi_node_store.disown_handle(id).is_some() {
                        continue;
                    }
                    if !self.object_exists_in_frame(frame_id, None, id) {
                        return Err(BidiNodeError::NoSuchHandle(format!(
                            "no such handle: {id}"
                        )));
                    }
                }
            }
        }
        Ok(())
    }

    /// Frame-aware `bidi_node_for_object` (M179): the node
    /// check runs in the frame realm's refs.
    pub fn bidi_node_for_object_in_frame(
        &mut self,
        frame_id: u64,
        object_id: JsObjectId,
    ) -> Option<Value> {
        let (tab_id, runtime, _) = self.frame_runtime(frame_id)?;
        if !self.browser.switch_to_tab(tab_id) {
            return None;
        }
        let node = {
            let mut guard = runtime.borrow_mut();
            if !guard.is_node_object(object_id) {
                return None;
            }
            guard.node_for_object_id(object_id).ok()?
        };
        self.bidi_node_remote_value_in(&node, 0, None, Some(frame_id))
            .ok()
    }

    /// M214: element identity for a file-chooser event: the
    /// owner-realm object id (CDP RemoteObject) plus the BiDi
    /// node RemoteValue (`{type, sharedId, handle}`), minted
    /// in the owner frame realm when the input lives in an
    /// iframe so accept (`input.setFiles` / CDP
    /// `DOM.setFileInputFiles`) resolves in that realm.
    pub fn file_chooser_element(
        &mut self,
        tab_id: u64,
        frame_id: Option<u64>,
        node: &NodeRef,
    ) -> Option<(u64, u64, Value)> {
        if !self.browser.switch_to_tab(tab_id) {
            return None;
        }
        let value = self
            .bidi_node_remote_value_in(node, 0, None, frame_id)
            .ok()?;
        let handle = value.get("handle")?.as_str()?.parse::<u64>().ok()?;
        // M214: CDP backendNodeId (Playwright 1.66 adopts the
        // element via DOM.resolveNode {backendNodeId}).
        let backend_node_id = self.tab_js().dom_registry.id_for(node);
        Some((handle, backend_node_id, value))
    }

    /// Resolve a node sharedId into a wrapper minted in the
    /// FRAME realm (M179) — the `call_function_in_frame` path.
    pub(crate) fn resolve_node_shared_id_in_frame(
        &mut self,
        frame_id: u64,
        world: Option<&str>,
        shared_id: &str,
    ) -> Result<JsObjectId, JsError> {
        let Some((tab_id, runtime, _)) = self.frame_world_runtime(frame_id, world) else {
            return Err(JsError::new(format!("no such frame: {frame_id}")));
        };
        if !self.browser.switch_to_tab(tab_id) {
            return Err(JsError::new(format!("no such frame: {frame_id}")));
        }
        let node = self
            .tab_js()
            .bidi_node_store
            .resolve(shared_id)
            .ok_or_else(|| JsError::new(format!("no such handle: {shared_id}")))?;
        let id = {
            let mut guard = runtime.borrow_mut();
            guard.object_id_for_node(&node)?
        };
        self.tab_js()
            .bidi_node_store
            .record_handle(shared_id, id);
        Ok(id)
    }
}
