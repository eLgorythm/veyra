//! CDP DOM domain (M27): the node registry and the `Engine::dom_*`
//! queries behind `DOM.getDocument`, `DOM.requestNode`,
//! `DOM.describeNode`, `DOM.resolveNode`, `DOM.getContentQuads`,
//! `DOM.getBoxModel` and `DOM.scrollIntoViewIfNeeded`.
//!
//! The registry is owned by the `Engine` (DOM lives on the engine
//! thread) and reset on every document load. Node ids are
//! monotonic and never reused while the engine lives; the
//! documented simplification is `nodeId == backendNodeId` (one
//! counter — Chrome separates them, no Playwright behavior
//! depends on them differing).
//!
//! Geometry comes only from the computed layout tree (the
//! own-box walk and the inline-fragment walk below) — never
//! guessed. All rects are absolute page coordinates in CSS px;
//! `dom_geometry` and `hit_test` translate them to viewport
//! coordinates by subtracting the scrolled-ancestor offsets
//! (`adjust`) and the document offset (M88) — the layout tree
//! itself is scroll-agnostic.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use serde_json::{json, Value};
use veyra_dom::{composed_parent, NodeKind, NodeRef, ShadowMode};
use veyra_js::{
    scroll_into_view_ancestors, scroll_into_view_offsets, Align, JsObjectId, ObjectProperty,
    ScrollInfo, ScrollMaps, SelectedFile, SivAncestor,
};
use veyra_layout::{BoxModel, Display, EdgeSizes, LayoutNode, LayoutRect, LayoutTree};

use crate::Engine;

/// Exact error strings — Playwright string-matches them.
pub const ERR_NO_LAYOUT: &str = "Node does not have a layout object";
pub const ERR_DETACHED: &str = "Node is detached from document";

/// The CDP node registry: `NodeRef` (pointer) ↔ monotonic id.
/// Ids are assigned lazily, on first sight, and never reused
/// while the engine lives; `clear()` runs on every document load.
pub struct DomRegistry {
    next_id: u64,
    by_ptr: HashMap<usize, u64>,
    by_id: HashMap<u64, NodeRef>,
}

impl DomRegistry {
    pub fn new() -> Self {
        DomRegistry {
            next_id: 1,
            by_ptr: HashMap::new(),
            by_id: HashMap::new(),
        }
    }

    pub fn clear(&mut self) {
        self.next_id = 1;
        self.by_ptr.clear();
        self.by_id.clear();
    }

    /// The id for a node, assigning a fresh one on first sight.
    pub fn id_for(&mut self, node: &NodeRef) -> u64 {
        let ptr = Rc::as_ptr(node) as *const () as usize;
        if let Some(id) = self.by_ptr.get(&ptr) {
            return *id;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.by_ptr.insert(ptr, id);
        self.by_id.insert(id, node.clone());
        id
    }

    pub fn node_for_id(&self, id: u64) -> Option<NodeRef> {
        self.by_id.get(&id).cloned()
    }
}

/// A `DOM.Node` as a `serde_json::Value`, built in this one place
/// (the server only passes it through). `depth`: 0 = no
/// `children`, 1 = direct children only, -1 = the whole subtree,
/// N > 0 = N levels. Assigns registry ids as it goes (the
/// parent's id is assigned by the caller when needed, so
/// `parentId` is always present except on the document node).
fn node_json(reg: &mut DomRegistry, frames: &HashMap<usize, u64>, doc_url: &str, node: &NodeRef, depth: i32) -> Value {
    let n = node.borrow();
    let (node_type, node_name, local_name, node_value, is_element) = match &n.kind {
        NodeKind::Document => (9, "#document".to_string(), String::new(), String::new(), false),
        NodeKind::DocumentType { name, .. } => {
            (10, name.clone(), String::new(), String::new(), false)
        }
        NodeKind::Element(data) => (
            1,
            data.tag.to_uppercase(),
            data.tag.clone(),
            String::new(),
            true,
        ),
        NodeKind::Text(text) => (3, "#text".to_string(), String::new(), text.clone(), false),
        // M243: CDATA / PI nodes (DOMParser XML documents).
        NodeKind::CdataSection(text) => {
            (4, "#cdata-section".to_string(), String::new(), text.clone(), false)
        }
        NodeKind::ProcessingInstruction { target, data } => {
            (7, target.clone(), String::new(), data.clone(), false)
        }
        NodeKind::Comment(text) => {
            (8, "#comment".to_string(), String::new(), text.clone(), false)
        }
        NodeKind::DocumentFragment | NodeKind::ShadowRoot { .. } => (
            11,
            "#document-fragment".to_string(),
            String::new(),
            String::new(),
            false,
        ),
    };
    let shadow_root: Option<NodeRef> = n.shadow_root.clone();
    let shadow_mode: Option<ShadowMode> = n.shadow_mode();
    let children: Vec<NodeRef> = n.children.clone();
    let attributes: Vec<(String, String)> = match &n.kind {
        NodeKind::Element(data) => data.attributes.iter().map(|a| (a.name.clone(), a.value.clone())).collect(),
        _ => Vec::new(),
    };
    let parent: Option<NodeRef> = n.parent.as_ref().and_then(|w| w.upgrade());
    let (public_id, system_id) = match &n.kind {
        NodeKind::DocumentType {
            public_id,
            system_id,
            ..
        } => (Some(public_id.clone()), Some(system_id.clone())),
        _ => (None, None),
    };
    drop(n);

    let node_id = reg.id_for(node);
    let mut obj = serde_json::Map::new();
    obj.insert("nodeId".to_string(), json!(node_id));
    if let Some(p) = parent {
        obj.insert("parentId".to_string(), json!(reg.id_for(&p)));
    }
    // Documented simplification: nodeId == backendNodeId.
    obj.insert("backendNodeId".to_string(), json!(node_id));
    obj.insert("nodeType".to_string(), json!(node_type));
    obj.insert("nodeName".to_string(), json!(node_name));
    obj.insert("localName".to_string(), json!(local_name));
    obj.insert("nodeValue".to_string(), json!(node_value));
    obj.insert("childNodeCount".to_string(), json!(children.len()));
    if is_element {
        let flat: Vec<Value> = attributes
            .iter()
            .flat_map(|(k, v)| [json!(k), json!(v)])
            .collect();
        obj.insert("attributes".to_string(), Value::Array(flat));
    }
    // M184: CDP DOM.Node.frameId on iframe/frame elements —
    // Playwright frameLocator maps the element to its frame
    // through this field (absent = resolution never lands).
    if let Some(frame_id) = frames.get(&(Rc::as_ptr(node) as usize)) {
        obj.insert("frameId".to_string(), json!(frame_id.to_string()));
    }
    if node_type == 9 {
        obj.insert("documentURL".to_string(), json!(doc_url));
        obj.insert("baseURL".to_string(), json!(doc_url));
    }
    if node_type == 10 {
        if let Some(p) = public_id {
            obj.insert("publicId".to_string(), json!(p));
        }
        if let Some(s) = system_id {
            obj.insert("systemId".to_string(), json!(s));
        }
    }
    if let Some(mode) = shadow_mode {
        // CDP `shadowRootType` on the root node itself (M180).
        obj.insert(
            "shadowRootType".to_string(),
            json!(match mode {
                ShadowMode::Open => "open",
                ShadowMode::Closed => "closed",
            }),
        );
    }
    if depth != 0 {
        let child_depth = if depth < 0 { -1 } else { depth - 1 };
        let kids: Vec<Value> = children
            .iter()
            .map(|c| node_json(reg, frames, doc_url, c, child_depth))
            .collect();
        obj.insert("children".to_string(), Value::Array(kids));
        // CDP `shadowRoots` on a host (M180 Tier 1: included
        // whenever children are, i.e. depth != 0 — the `pierce`
        // flag is accepted and the roots are always reported,
        // adjudicated in the eval §6).
        if let Some(root) = shadow_root {
            let root_json = node_json(reg, frames, doc_url, &root, child_depth);
            obj.insert("shadowRoots".to_string(), Value::Array(vec![root_json]));
        }
    }
    Value::Object(obj)
}

/// True when `node` is reachable from the document `root` by
/// walking `parent` links up. A node that fails this is detached
/// (e.g. `document.createElement` without `appendChild`).
fn is_connected(node: &NodeRef, root: &NodeRef) -> bool {
    let mut cur = node.clone();
    loop {
        if Rc::ptr_eq(&cur, root) {
            return true;
        }
        // Shadow-including (M180): nodes in a shadow tree are
        // connected through their host.
        match composed_parent(&cur) {
            Some(p) => cur = p,
            None => return false,
        }
    }
}

/// Clockwise quad from the top-left corner, in CSS px.
fn rect_to_quad(r: LayoutRect) -> [f64; 8] {
    let (x, y, w, h) = (r.x as f64, r.y as f64, r.width as f64, r.height as f64);
    [x, y, x + w, y, x + w, y + h, x, y + h]
}

/// The layout box built from `node` itself (its `LayoutNode.node`
/// field), ignoring inline fragments — a fragment match returns
/// the *container's* box, which is the wrong box for an inline
/// element. The display is carried along: a `Display::Inline`
/// element's own box is the UNION of its line fragments (see
/// `frag_insert` in veyra-layout), so it must NOT be used as the
/// element's content quad — the per-fragment quads are the CDP
/// answer for inline elements. Atomic inlines (`inline-block`,
/// `inline-flex`, `inline-grid`) have one real box, so they use
/// the own box like blocks.
fn find_own_box(tree: &LayoutTree, node: &NodeRef) -> Option<(BoxModel, Display)> {
    fn walk(n: &LayoutNode, node: &NodeRef) -> Option<(BoxModel, Display)> {
        if let Some(own) = &n.node {
            if Rc::ptr_eq(own, node) {
                return Some((n.box_model, n.display));
            }
        }
        n.children.iter().find_map(|c| walk(c, node))
    }
    tree.root.as_ref().and_then(|r| walk(r, node))
}

/// The geometry of one target, from the computed layout tree.
/// `own` is the element's own box (plus its display); `frags`
/// are its inline-fragment rects in document order.
struct DomGeometry {
    own: Option<(BoxModel, Display)>,
    frags: Vec<LayoutRect>,
}

impl DomGeometry {
    /// True when the element is a pure inline (spans lines):
    /// its quads are its fragments, not its (union) own box.
    fn is_inline(&self) -> bool {
        matches!(self.own, Some((_, Display::Inline))) && !self.frags.is_empty()
    }

    /// The content quads: one per line fragment for a pure
    /// inline, else the single content-box quad.
    fn content_quads(&self) -> Vec<[f64; 8]> {
        if self.is_inline() {
            self.frags.iter().map(|r| rect_to_quad(*r)).collect()
        } else {
            let content = self
                .own
                .expect("geometry present")
                .0
                .content;
            vec![rect_to_quad(content)]
        }
    }
}

/// Every inline-fragment rect belonging to `node`, in document
/// order — one per line the element spans.
fn collect_fragments(tree: &LayoutTree, node: &NodeRef) -> Vec<LayoutRect> {
    fn walk(n: &LayoutNode, node: &NodeRef, out: &mut Vec<LayoutRect>) {
        for line in &n.lines {
            for frag in &line.fragments {
                if let Some(fnode) = &frag.node {
                    if Rc::ptr_eq(fnode, node) {
                        out.push(frag.rect);
                    }
                }
            }
        }
        for c in &n.children {
            walk(c, node, out);
        }
    }
    let mut out = Vec::new();
    if let Some(root) = &tree.root {
        walk(root, node, &mut out);
    }
    out
}

/// Refresh the M35 geometry map from a freshly rebuilt layout
/// tree: DOM node pointer → final border box in CSS px
/// (`getBoundingClientRect` semantics). Replaces the map wholesale
/// (nodes removed from the DOM drop out). An inline node stores
/// the UNION of its line fragments across the whole tree (Chrome's
/// behaviour — a wrapped `<span>` spans all its lines); every
/// other node stores its own border box; an inline node with no
/// fragments (empty) falls back to its own border box. Anonymous
/// boxes (`node: None`) have no DOM node and are skipped.
pub(crate) fn refresh_geometry_map(
    map: &Rc<RefCell<HashMap<usize, LayoutRect>>>,
    tree: &LayoutTree,
) {
    let mut own: HashMap<usize, (LayoutRect, Display)> = HashMap::new();
    let mut frags: HashMap<usize, LayoutRect> = HashMap::new();
    if let Some(root) = &tree.root {
        collect_geometry(root, &mut own, &mut frags);
    }
    let mut fresh: HashMap<usize, LayoutRect> = HashMap::with_capacity(own.len());
    for (ptr, (border, display)) in own {
        let rect = if display == Display::Inline {
            frags.get(&ptr).copied().unwrap_or(border)
        } else {
            border
        };
        fresh.insert(ptr, rect);
    }
    *map.borrow_mut() = fresh;
}

/// M184: merge a child frame's layout geometry (frame-local
/// rects) into the shared map without dropping the top
/// document's entries.
pub(crate) fn merge_geometry_map(
    map: &Rc<RefCell<HashMap<usize, LayoutRect>>>,
    tree: &LayoutTree,
) {
    let tmp: Rc<RefCell<HashMap<usize, LayoutRect>>> =
        Rc::new(RefCell::new(HashMap::new()));
    refresh_geometry_map(&tmp, tree);
    let mut map = map.borrow_mut();
    for (ptr, rect) in tmp.borrow().iter() {
        map.insert(*ptr, *rect);
    }
}

/// Refresh the M88 scroll maps from a freshly rebuilt layout
/// tree + the DOM tree, next to `refresh_geometry_map` (same
/// call site, same rebuild trigger). Three parts:
/// 1. `ScrollInfo` per laid-out DOM node, from the layout
///    tree: max (content − scrollport, only when the node is
///    a scroll container — the `collect_scroll_containers`
///    rule), overflow size, and the clip rect in page
///    coordinates. Offsets are PRESERVED from the previous
///    map, clamped to the new max — a scroll survives a
///    layout rebuild (the compositor re-applies the preserved
///    offsets after its layer rebuild). Nodes that left the
///    layout drop out.
/// 2. The document clamp bound (`doc_max`): root overflow
///    vs the viewport; the document offset is clamped to it.
/// 3. `adjust` recomputed from the DOM tree: a node's
///    cumulative offset is its parent's adjust plus the
///    parent's own scroll offset (a node's own rect does not
///    move when IT scrolls — only its descendants' do). The
///    document offset is NOT folded in; readers add it.
pub(crate) fn refresh_scroll_info(
    maps: &ScrollMaps,
    tree: &LayoutTree,
    dom_root: &NodeRef,
    viewport: (f32, f32),
) {
    let mut fresh: HashMap<usize, ScrollInfo> = HashMap::new();
    if let Some(root) = &tree.root {
        collect_scroll_info(root, &mut fresh);
    }
    {
        let mut info = maps.info.borrow_mut();
        for (ptr, entry) in &fresh {
            let mut entry = *entry;
            if let Some(old) = info.get(ptr) {
                entry.offset_x = old.offset_x.clamp(0.0, entry.max_x);
                entry.offset_y = old.offset_y.clamp(0.0, entry.max_y);
            }
            info.insert(*ptr, entry);
        }
        info.retain(|ptr, _| fresh.contains_key(ptr));
    }
    let (content_w, content_h) = match &tree.root {
        Some(root) => (root.overflow_size.width, root.overflow_size.height),
        None => (viewport.0, viewport.1),
    };
    let doc_max = (
        (content_w - viewport.0).max(0.0),
        (content_h - viewport.1).max(0.0),
    );
    maps.doc_max.set(doc_max);
    let (dx, dy) = maps.doc_offset.get();
    maps.doc_offset
        .set((dx.clamp(0.0, doc_max.0), dy.clamp(0.0, doc_max.1)));
    let mut fresh_adjust: HashMap<usize, (f32, f32)> = HashMap::new();
    {
        let info = maps.info.borrow();
        collect_adjust(dom_root, (0.0, 0.0), &info, &mut fresh_adjust);
    }
    *maps.adjust.borrow_mut() = fresh_adjust;
}

/// One walk of the layout tree, filling `out` (one
/// `ScrollInfo` per DOM node with a box). First LayoutNode
/// wins for the own box — the same rule as
/// `collect_geometry` (a DOM node appears once as a box, but
/// text-run leaves share their parent element's `node`).
fn collect_scroll_info(node: &LayoutNode, out: &mut HashMap<usize, ScrollInfo>) {
    if let Some(dom) = &node.node {
        let ptr = Rc::as_ptr(dom) as usize;
        let content = node.box_model.content;
        let scrollable = node.clip.is_some()
            && (node.overflow_size.width > content.width + 0.01
                || node.overflow_size.height > content.height + 0.01);
        let (max_x, max_y) = if scrollable {
            (
                (node.overflow_size.width - content.width).max(0.0),
                (node.overflow_size.height - content.height).max(0.0),
            )
        } else {
            (0.0, 0.0)
        };
        // The clip IS the scrollport (padding box); a node
        // without one is not a container, so its clip value
        // is never consulted — the padding box stands in.
        let clip = node
            .clip
            .unwrap_or_else(|| node.box_model.padding_box());
        let mut info = ScrollInfo::new(
            max_x,
            max_y,
            node.overflow_size.width,
            node.overflow_size.height,
            (clip.x, clip.y, clip.width, clip.height),
        );
        // M216: clipping is independent of scrollability (a
        // fitting `overflow: hidden` box still clips).
        info.clips = node.clip.is_some();
        out.entry(ptr).or_insert(info);
    }
    for child in &node.children {
        collect_scroll_info(child, out);
    }
}

/// One walk of the DOM tree, filling `out` (node pointer →
/// cumulative ancestor container offset). `parent_adjust`
/// is the offset inherited from the ancestors; this node's
/// own scroll offset joins it for the CHILDREN only.
fn collect_adjust(
    node: &NodeRef,
    parent_adjust: (f32, f32),
    info: &HashMap<usize, ScrollInfo>,
    out: &mut HashMap<usize, (f32, f32)>,
) {
    let ptr = Rc::as_ptr(node) as usize;
    out.insert(ptr, parent_adjust);
    let own = info
        .get(&ptr)
        .map(|e| (e.offset_x, e.offset_y))
        .unwrap_or((0.0, 0.0));
    let child_adjust = (parent_adjust.0 + own.0, parent_adjust.1 + own.1);
    for child in node.borrow().children.clone() {
        collect_adjust(&child, child_adjust, info, out);
    }
}

/// One walk of the layout tree, filling `own` (each DOM node's
/// own border box + display) and `frags` (the union of each
/// node's inline-fragment rects). Fragments live in the `lines`
/// of ancestor formatting contexts, not on the element's own
/// node — so, like `collect_fragments`, this walks every line
/// of every node. First LayoutNode wins for the own box: a DOM
/// node appears once as a box, but text-run leaves share their
/// parent element's `node`, so a later leaf must not overwrite
/// the element's own box (pre-order visit: the element's box
/// is seen first).
fn collect_geometry(
    node: &LayoutNode,
    own: &mut HashMap<usize, (LayoutRect, Display)>,
    frags: &mut HashMap<usize, LayoutRect>,
) {
    if let Some(dom) = &node.node {
        let ptr = Rc::as_ptr(dom) as usize;
        own.entry(ptr)
            .or_insert((node.box_model.border_box(), node.display));
    }
    for line in &node.lines {
        for frag in &line.fragments {
            if let Some(fnode) = &frag.node {
                let ptr = Rc::as_ptr(fnode) as usize;
                frags
                    .entry(ptr)
                    .and_modify(|u| *u = u.union(frag.rect))
                    .or_insert(frag.rect);
            }
        }
    }
    for child in &node.children {
        collect_geometry(child, own, frags);
    }
}

/// Hit-test (M37): the elements whose border boxes contain
/// `(x, y)`, topmost first — deepest, ties broken by later
/// document order. That is the paint-order approximation for
/// non-positioned content (descendants paint above ancestors,
/// later siblings above earlier ones); `z-index`, transforms
/// and overflow clipping are NOT modeled (documented). The
/// geometry map is the M35 map (refreshed on every layout
/// rebuild); a node with no entry (`display:none`, never laid
/// out) or a zero-area rect never hits. Only elements can be
/// hit — text nodes never are. Half-open containment: a point
/// exactly on the right / bottom edge belongs to the neighbour.
///
/// M88: the map is page coordinates but `(x, y)` is a
/// VIEWPORT point, so each rect is translated by the node's
/// cumulative ancestor scroll offset (`adjust`) and the
/// document offset (`doc`) before containment — a scrolled
/// container's children hit at their visible position.
pub(crate) fn hit_test(
    map: &HashMap<usize, LayoutRect>,
    adjust: &HashMap<usize, (f32, f32)>,
    doc: (f32, f32),
    root: &NodeRef,
    x: f64,
    y: f64,
) -> Vec<NodeRef> {
    /// `(depth, document order, node)` for one hit.
    fn walk(
        node: &NodeRef,
        depth: usize,
        modal_seq: u64,
        map: &HashMap<usize, LayoutRect>,
        adjust: &HashMap<usize, (f32, f32)>,
        doc: (f32, f32),
        x: f64,
        y: f64,
        order: &mut usize,
        hits: &mut Vec<(u64, usize, usize, NodeRef)>,
    ) {
        // M222: descendants of a modal dialog hit above all
        // non-modal content (top layer), ordered by top seq.
        let modal_seq = if node.borrow().dialog_modal {
            node.borrow().dialog_top_seq.max(1)
        } else {
            modal_seq
        };
        if matches!(node.borrow().kind, NodeKind::Element(_)) {
            if let Some(r) = map.get(&(Rc::as_ptr(node) as usize)) {
                let (ax, ay) = adjust
                    .get(&(Rc::as_ptr(node) as usize))
                    .copied()
                    .unwrap_or((0.0, 0.0));
                let rx = r.x - ax - doc.0;
                let ry = r.y - ay - doc.1;
                if r.width > 0.0
                    && r.height > 0.0
                    && x >= rx as f64
                    && x < (rx + r.width) as f64
                    && y >= ry as f64
                    && y < (ry + r.height) as f64
                {
                    hits.push((modal_seq, depth, *order, node.clone()));
                }
            }
        }
        *order += 1;
        for child in node.borrow().children.clone() {
            walk(&child, depth + 1, modal_seq, map, adjust, doc, x, y, order, hits);
        }
    }
    let mut hits: Vec<(u64, usize, usize, NodeRef)> = Vec::new();
    let mut order = 0usize;
    walk(root, 0, 0, map, adjust, doc, x, y, &mut order, &mut hits);
    hits.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then(b.2.cmp(&a.2)));
    // M227 inert: with a modal open, background never hits; only
    // the topmost modal subtree (its backdrop covers the rest).
    let top_seq = hits.iter().map(|h| h.0).max().unwrap_or(0);
    // top_seq from hits alone misses a modal not under the point:
    // scan the tree for any open modal.
    fn any_modal(node: &NodeRef) -> u64 {
        let own = if node.borrow().dialog_modal { node.borrow().dialog_top_seq.max(1) } else { 0 };
        node.borrow().children.clone().iter().map(any_modal).max().unwrap_or(0).max(own)
    }
    let modal_seq = any_modal(root).max(top_seq);
    let filtered: Vec<NodeRef> = hits.into_iter()
        .filter(|(seq, _, _, _)| modal_seq == 0 || *seq == modal_seq)
        .map(|(_, _, _, node)| node)
        .collect();
    if modal_seq > 0 && filtered.is_empty() {
        // Backdrop: the point hits the modal dialog itself.
        fn find_modal(node: &NodeRef, seq: u64) -> Option<NodeRef> {
            if node.borrow().dialog_modal && node.borrow().dialog_top_seq.max(1) == seq {
                return Some(node.clone());
            }
            node.borrow().children.clone().iter().find_map(|c| find_modal(c, seq))
        }
        if let Some(d) = find_modal(root, modal_seq) {
            return vec![d];
        }
    }
    filtered
}

impl Engine {
    /// The active document's URL (or `about:blank`) plus its root
    /// node, as owned values so no borrow is held afterwards.
    /// `pub(crate)`: the accessibility-tree builder (`ax.rs`)
    /// needs the root without the JSON wrapper.
    pub(crate) fn dom_document(&self) -> Option<(String, NodeRef)> {
        self.browser.active_tab().document.as_ref().map(|doc| {
            (
                doc.url.clone().unwrap_or_else(|| "about:blank".to_string()),
                doc.root.clone(),
            )
        })
    }

    /// Resolve a node by one of the three ids. Priority (plan
    /// §3): objectId → nodeId → backendNodeId. `objectId` goes
    /// through the JS runtime (`__veyra_refs`); the other two
    /// through the registry.
    /// Resolve one of `nodeId` / `backendNodeId` / `objectId` to
    /// a node (objectId first, per the DOM-domain callers).
    /// `pub(crate)`: the accessibility-tree builder (`ax.rs`)
    /// resolves the same three id forms.
    /// M204 H13: the runtime a DOM objectId resolves in —
    /// an isolated world (`world: Some(key)`, main or frame)
    /// wins over the frame realm, which wins over main.
    pub(crate) fn dom_realm_runtime(
        &mut self,
        frame_id: Option<u64>,
        world: Option<&str>,
    ) -> Result<crate::SharedRuntime, String> {
        if let Some(key) = world {
            let tab_id = self.browser.active_tab().id;
            // Lazy-ensure like the evaluate paths: a world
            // context survives navigation client-side, its
            // runtime does not — `DOM.resolveNode` in that
            // context right after a goto must recreate it.
            if let Some(frame_id) = frame_id {
                self.ensure_frame_world_key(frame_id, Some(key))
                    .map_err(|e| e.message)?;
            } else {
                self.ensure_sandbox_runtime(tab_id, key)
                    .map_err(|e| e.message)?;
            }
            return self
                .js_runtimes
                .get(&tab_id)
                .and_then(|tab| tab.sandbox_runtimes.get(key).cloned())
                .ok_or_else(|| "no such execution context".to_string());
        }
        if let Some(frame_id) = frame_id {
            let (_, runtime, _) = self
                .frame_runtime(frame_id)
                .ok_or_else(|| format!("no frame with id {frame_id}"))?;
            return Ok(runtime);
        }
        self.tab_js()
            .runtime
            .clone()
            .ok_or_else(|| "no JavaScript runtime: no document loaded".to_string())
    }

    pub(crate) fn dom_resolve_target(
        &mut self,
        frame_id: Option<u64>,
        world: Option<&str>,
        node_id: Option<u64>,
        backend_node_id: Option<u64>,
        object_id: Option<JsObjectId>,
    ) -> Result<NodeRef, String> {
        if let Some(id) = object_id {
            // M184: a frame-tagged objectId resolves in the
            // child frame's runtime (refs are per-runtime; the
            // numeric id alone would collide with the top).
            // M204 H13: a world-tagged objectId resolves in
            // that isolated world the same way.
            let runtime = self.dom_realm_runtime(frame_id, world)?;
            return runtime
                .borrow_mut()
                .node_for_object_id(id)
                .map_err(|e| e.message);
        }
        if let Some(id) = node_id {
            return self
                .tab_js()
                .dom_registry
                .node_for_id(id)
                .ok_or_else(|| format!("no node with id {id}"));
        }
        if let Some(id) = backend_node_id {
            return self
                .tab_js()
                .dom_registry
                .node_for_id(id)
                .ok_or_else(|| format!("no node with id {id}"));
        }
        Err("no nodeId, backendNodeId or objectId given".to_string())
    }

    /// The target's geometry, from the computed layout tree:
    /// its own box (when it has one) plus its inline-fragment
    /// rects. Lays out first when dirty, like `layout_metrics()`.
    /// Returns `ERR_NO_LAYOUT` when the tree has neither — i.e.
    /// the element has no layout box (`display:none`, `<head>`
    /// contents, …). Callers check connectedness first, so a
    /// detached node reports `ERR_DETACHED`, not this.
    /// M184: iframe-element ptr -> frame id for the active tab.
    pub(crate) fn frame_by_node(&mut self) -> HashMap<usize, u64> {
        self.tab_js().frames.registry.borrow().by_node.clone()
    }

    /// M184: the frame whose document contains `node`, if any.
    pub(crate) fn frame_of_node(&mut self, node: &NodeRef) -> Option<u64> {
        let mut cur = node.clone();
        let root = loop {
            match composed_parent(&cur) {
                Some(p) => cur = p,
                None => break cur,
            }
        };
        let registry = self.tab_js().frames.registry.clone();
        let reg = registry.borrow();
        reg.frames
            .iter()
            .find(|(_, e)| Rc::ptr_eq(&e.doc_root, &root))
            .map(|(id, _)| *id)
    }

    /// M184: main-viewport offset of the frame containing
    /// `node` (iframe box origin, accumulated up the frame
    /// chain); (0,0) for top-document nodes.
    pub(crate) fn frame_offset_for_node(&mut self, node: &NodeRef) -> (f32, f32) {
        let Some(frame_id) = self.frame_of_node(node) else {
            return (0.0, 0.0);
        };
        let registry = self.tab_js().frames.registry.clone();
        let geometry_map = self.tab_js().geometry_map.clone();
        let mut offset = (0.0f32, 0.0f32);
        let mut cur = Some(frame_id);
        while let Some(id) = cur {
            let (iframe_node, parent) = {
                let reg = registry.borrow();
                match reg.frames.get(&id) {
                    Some(e) => (e.iframe_node.clone(), e.parent),
                    None => break,
                }
            };
            if let Some(rect) = geometry_map
                .borrow()
                .get(&(Rc::as_ptr(&iframe_node) as usize))
            {
                offset.0 += rect.x;
                offset.1 += rect.y;
            }
            cur = parent;
        }
        offset
    }

    /// M184: connected = in the top document OR any child
    /// frame document of the active tab.
    pub(crate) fn is_connected_any(&mut self, node: &NodeRef) -> bool {
        if let Some((_, root)) = self.dom_document() {
            if is_connected(node, &root) {
                return true;
            }
        }
        self.frame_of_node(node).is_some()
    }

    fn dom_geometry(&mut self, node: &NodeRef) -> Result<DomGeometry, String> {
        let (w, h) = (
            self.layout_engine.viewport.width,
            self.layout_engine.viewport.height,
        );
        let _ = self.layout(w, h);
        let (mut own, frags) = match self.layout_tree() {
            Some(tree) => (find_own_box(tree, node), collect_fragments(tree, node)),
            None => (None, Vec::new()),
        };
        // M184: child-frame nodes are not in the top layout
        // tree; their frame-local rect lives in the geometry
        // map (merged by layout_frames).
        if own.is_none() && frags.is_empty() {
            let geometry_map = self.tab_js().geometry_map.clone();
            let rect = geometry_map.borrow().get(&(Rc::as_ptr(node) as usize)).copied();
            if let Some(rect) = rect {
                own = Some((
                    BoxModel {
                        content: rect,
                        padding: EdgeSizes::default(),
                        border: EdgeSizes::default(),
                        margin: EdgeSizes::default(),
                    },
                    Display::Block,
                ));
            }
        }
        if own.is_none() && frags.is_empty() {
            return Err(ERR_NO_LAYOUT.to_string());
        }
        // M88: the tree is page coordinates; CDP quads are
        // viewport coordinates — translate by the node's
        // cumulative ancestor scroll offset and the document
        // offset. Shifting the content rect shifts the
        // border/padding/margin boxes with it (all derive
        // from `content`). No runtime → no scrolls exist.
        let (ax, ay, doc) = match self
            .js_runtimes
            .get(&self.browser.active_tab().id)
            .and_then(|tab| tab.runtime_ref())
        {
            Some(rt) => {
                let maps = rt.scroll_maps();
                let ptr = Rc::as_ptr(node) as usize;
                let adjust = maps
                    .adjust
                    .borrow()
                    .get(&ptr)
                    .copied()
                    .unwrap_or((0.0, 0.0));
                (adjust.0, adjust.1, maps.doc_offset.get())
            }
            None => (0.0, 0.0, (0.0, 0.0)),
        };
        // M184: CDP quads are main-viewport coordinates, so a
        // child-frame rect gains its iframe offset chain.
        let (fox, foy) = self.frame_offset_for_node(node);
        let dx = ax + doc.0 - fox;
        let dy = ay + doc.1 - foy;
        let own = own.map(|(mut b, display)| {
            b.content = LayoutRect::new(
                b.content.x - dx,
                b.content.y - dy,
                b.content.width,
                b.content.height,
            );
            (b, display)
        });
        let frags = frags
            .into_iter()
            .map(|r| LayoutRect::new(r.x - dx, r.y - dy, r.width, r.height))
            .collect();
        Ok(DomGeometry { own, frags })
    }

    /// `DOM.getDocument`: the document node, `depth` levels deep
    /// (default 1 at the server; -1 = the whole subtree).
    pub fn dom_get_document(&mut self, depth: i32) -> Result<Value, String> {
        let Some((doc_url, root)) = self.dom_document() else {
            return Err("no document loaded".to_string());
        };
        let frames = self.frame_by_node();
        Ok(node_json(&mut self.tab_js().dom_registry, &frames, &doc_url, &root, depth))
    }

    /// `DOM.requestNode`: the nodeId for the object, plus the
    /// `DOM.setChildNodes` payloads for the ancestor path
    /// (root → … → parent), each `(parent_id, children_json)`,
    /// for the server to emit as events.
    pub fn dom_request_node(
        &mut self,
        frame_id: Option<u64>,
        world: Option<&str>,
        object_id: JsObjectId,
    ) -> Result<(u64, Vec<(u64, Value)>), String> {
        // M190: a frame-tagged objectId resolves in the child
        // frame's runtime — refs are per-runtime, and the bare
        // numeric id would collide with the top realm's.
        let node = self.dom_resolve_target(frame_id, world, None, None, Some(object_id))?;
        let node_id = self.tab_js().dom_registry.id_for(&node);
        let mut chain: Vec<NodeRef> = Vec::new();
        let mut cur = node.clone();
        loop {
            let parent = cur
                .borrow()
                .parent
                .as_ref()
                .and_then(|w| w.upgrade());
            match parent {
                Some(p) => {
                    chain.push(p.clone());
                    cur = p;
                }
                None => break,
            }
        }
        chain.reverse();
        let doc_url = self
            .dom_document()
            .map(|(url, _)| url)
            .unwrap_or_else(|| "about:blank".to_string());
        let frames = self.frame_by_node();
        let mut events = Vec::new();
        for ancestor in &chain {
            let parent_id = self.tab_js().dom_registry.id_for(ancestor);
            let children: Vec<Value> = ancestor
                .borrow()
                .children
                .iter()
                .map(|c| node_json(&mut self.tab_js().dom_registry, &frames, &doc_url, c, 0))
                .collect();
            events.push((parent_id, Value::Array(children)));
        }
        Ok((node_id, events))
    }

    /// `DOM.getFrameOwner` (M184): the iframe element owning
    /// `frame_id`, as `(nodeId, backendNodeId)` — Playwright's
    /// click point translation asks for it to offset child
    /// quads by the frame owner's box.
    pub fn dom_get_frame_owner(&mut self, frame_id: u64) -> Result<(u64, u64), String> {
        let registry = self.tab_js().frames.registry.clone();
        let node = {
            let reg = registry.borrow();
            reg.frames
                .get(&frame_id)
                .map(|entry| entry.iframe_node.clone())
                .ok_or_else(|| format!("no frame with id {frame_id}"))?
        };
        let id = self.tab_js().dom_registry.id_for(&node);
        Ok((id, id))
    }

    /// `DOM.describeNode`: the node, without children unless
    /// `depth` is given (plan §3 — no children by default).
    pub fn dom_describe_node(
        &mut self,
        frame_id: Option<u64>,
        world: Option<&str>,
        node_id: Option<u64>,
        backend_node_id: Option<u64>,
        object_id: Option<JsObjectId>,
        depth: Option<i32>,
    ) -> Result<Value, String> {
        let node = self.dom_resolve_target(frame_id, world, node_id, backend_node_id, object_id)?;
        let doc_url = self
            .dom_document()
            .map(|(url, _)| url)
            .unwrap_or_else(|| "about:blank".to_string());
        let frames = self.frame_by_node();
        let mut value = node_json(
            &mut self.tab_js().dom_registry,
            &frames,
            &doc_url,
            &node,
            depth.unwrap_or(0),
        );
        // M214: owner frame id on every described node
        // (Playwright _getOwnerFrame reads node.frameId;
        // iframe elements keep their child frameId from
        // node_json). Main document = tab id string.
        if let Some(obj) = value.as_object_mut() {
            if !obj.contains_key("frameId") {
                let owner = self
                    .frame_of_node(&node)
                    .unwrap_or_else(|| self.browser.active_tab().id);
                obj.insert("frameId".to_string(), json!(owner.to_string()));
            }
        }
        Ok(value)
    }

    /// `DOM.resolveNode`: wrap the node in the JS runtime and
    /// return a FRESH `__veyra_refs` id (M34 — one fresh id per
    /// resolve, like Chrome; NOT the id `Runtime.evaluate`
    /// would return for the same node). Each id is released
    /// independently: releasing one handle never kills another
    /// handle to the same node. (M38: `objectId` is threaded
    /// through — the M37 bug was that the server arm discarded
    /// it and the engine hardcoded `None`.)
    ///
    /// M190: the node is wrapped in its OWNER realm and the
    /// owning frame is reported back so the server can tag the
    /// objectId `f<frame>:<id>`. Playwright's `frameElement()`
    /// resolves the nested owner element (`#leaf`, living in
    /// the mid document) with the parent frame's
    /// `executionContextId`; wrapping it in the top runtime
    /// made the subsequent utility evaluate fail
    /// (`error:notconnected`, nested frameLocator click
    /// timeout). The owner frame wins over a caller-supplied
    /// `frame_id` when they disagree; a top-document (or
    /// detached) node keeps the caller's frame, else the top
    /// runtime exactly as before.
    pub fn dom_resolve_node(
        &mut self,
        frame_id: Option<u64>,
        world: Option<&str>,
        node_id: Option<u64>,
        backend_node_id: Option<u64>,
        object_id: Option<JsObjectId>,
    ) -> Result<(JsObjectId, Option<u64>), String> {
        let node = self.dom_resolve_target(frame_id, world, node_id, backend_node_id, object_id)?;
        // M204 H13: an explicit isolated world wraps the node
        // in THAT realm — the caller will evaluate there, so
        // the handle must live there (the resolveNode
        // executionContextId contract).
        if world.is_some() {
            let runtime = self.dom_realm_runtime(frame_id, world)?;
            let id = runtime
                .borrow_mut()
                .object_id_for_node(&node)
                .map_err(|e| e.message)?;
            return Ok((id, frame_id));
        }
        let owner = self.frame_of_node(&node).or(frame_id);
        if let Some(frame_id) = owner {
            let (_, runtime, _) = self
                .frame_runtime(frame_id)
                .ok_or_else(|| format!("no frame with id {frame_id}"))?;
            let id = runtime
                .borrow_mut()
                .object_id_for_node(&node)
                .map_err(|e| e.message)?;
            return Ok((id, Some(frame_id)));
        }
        let mut rt = self
            .tab_js()
            .runtime_mut()
            .ok_or_else(|| "no JavaScript runtime: no document loaded".to_string())?;
        let id = rt.object_id_for_node(&node).map_err(|e| e.message)?;
        Ok((id, None))
    }

    /// `DOM.getContentQuads`: one quad per line fragment for an
    /// inline element, else the single content-box quad.
    pub fn dom_get_content_quads(
        &mut self,
        frame_id: Option<u64>,
        world: Option<&str>,
        node_id: Option<u64>,
        backend_node_id: Option<u64>,
        object_id: Option<JsObjectId>,
    ) -> Result<Vec<[f64; 8]>, String> {
        let node = self.dom_resolve_target(frame_id, world, node_id, backend_node_id, object_id)?;
        if !self.is_connected_any(&node) {
            return Err(ERR_DETACHED.to_string());
        }
        let geom = self.dom_geometry(&node)?;
        Ok(geom.content_quads())
    }

    /// `DOM.getBoxModel`: content/padding/border/margin quads
    /// plus the border-box `width`/`height`. For a pure inline
    /// element (no single box — its own box is the union of its
    /// fragments) the first fragment's rect stands in for the
    /// border box and padding/border/margin collapse onto it —
    /// a documented approximation (Veyra's fragments carry no
    /// per-fragment padding/border).
    pub fn dom_get_box_model(
        &mut self,
        frame_id: Option<u64>,
        world: Option<&str>,
        node_id: Option<u64>,
        backend_node_id: Option<u64>,
        object_id: Option<JsObjectId>,
    ) -> Result<Value, String> {
        let node = self.dom_resolve_target(frame_id, world, node_id, backend_node_id, object_id)?;
        if !self.is_connected_any(&node) {
            return Err(ERR_DETACHED.to_string());
        }
        let geom = self.dom_geometry(&node)?;
        let (content, padding, border, margin, width, height) = if geom.is_inline() {
            let first = geom.frags.into_iter().next().expect("inline has fragments");
            (
                first,
                first,
                first,
                first,
                first.width as f64,
                first.height as f64,
            )
        } else {
            let b = geom.own.expect("geometry present").0;
            let border_r = b.border_box();
            (
                b.content,
                b.padding_box(),
                border_r,
                b.margin_box(),
                border_r.width as f64,
                border_r.height as f64,
            )
        };
        Ok(json!({
            "content": rect_to_quad(content),
            "padding": rect_to_quad(padding),
            "border": rect_to_quad(border),
            "margin": rect_to_quad(margin),
            "width": width,
            "height": height,
        }))
    }

    /// `DOM.scrollIntoViewIfNeeded`: REAL (M88 — was an M27
    /// honest no-op). Scrolls every scrollable ancestor
    /// (nearest first, the document last) so the node's border
    /// box lands inside its scrollport, using the same shared
    /// math as JS `scrollIntoView` with `block`/`inline`
    /// `"nearest"` (minimal scroll — the CDP semantic). The
    /// geometry check still runs first so the two error strings
    /// stay exact: a node with no layout box errors
    /// `ERR_NO_LAYOUT`, a detached node `ERR_DETACHED`.
    pub fn dom_scroll_into_view(
        &mut self,
        frame_id: Option<u64>,
        world: Option<&str>,
        node_id: Option<u64>,
        backend_node_id: Option<u64>,
        object_id: Option<JsObjectId>,
    ) -> Result<(), String> {
        let node = self.dom_resolve_target(frame_id, world, node_id, backend_node_id, object_id)?;
        if !self.is_connected_any(&node) {
            return Err(ERR_DETACHED.to_string());
        }
        let geom = self.dom_geometry(&node)?;
        let (x, y, w, h) = if geom.is_inline() {
            let f = geom
                .frags
                .into_iter()
                .next()
                .expect("inline has fragments");
            (f.x, f.y, f.width, f.height)
        } else {
            let b = geom.own.expect("geometry present").0.border_box();
            (b.x, b.y, b.width, b.height)
        };
        // No runtime → no scroll state exists (and nothing
        // could have scrolled): the node is already in view.
        let Some(maps) = self
            .js_runtimes
            .get(&self.browser.active_tab().id)
            .and_then(|tab| tab.runtime_ref())
            .map(|rt| rt.scroll_maps())
        else {
            return Ok(());
        };
        let (vw, vh) = (
            self.layout_engine.viewport.width,
            self.layout_engine.viewport.height,
        );
        let root = { let mut cur = node.clone(); loop { match composed_parent(&cur) { Some(par) => cur = par, None => break cur } } };
        let ancestors = scroll_into_view_ancestors(&maps, &root, &node, (vw, vh));
        let siv: Vec<SivAncestor> = ancestors.iter().map(|(_, a)| *a).collect();
        for (i, nx, ny) in
            scroll_into_view_offsets((x, y, w, h), &siv, Align::Nearest, Align::Nearest)
        {
            let (anc_node, _) = &ancestors[i];
            self.apply_scroll(anc_node, nx, ny);
        }
        Ok(())
    }

    /// Shared core of CDP `DOM.setFileInputFiles` and BiDi
    /// `input.setFiles` (M195): set the selection on `node`
    /// in its OWNER realm (M190 — a child-frame input's
    /// listeners live in the child runtime; the selection
    /// state itself is tab-shared) and fire input+change
    /// there. `frame_hint` is the caller's frame (tagged
    /// objectId); the node's own frame wins when known.
    fn set_files_on_node(
        &mut self,
        node: &NodeRef,
        frame_hint: Option<u64>,
        files: Vec<SelectedFile>,
    ) -> Result<(), String> {
        let empty = files.is_empty();
        let owner = self.frame_of_node(node).or(frame_hint);
        if let Some(frame_id) = owner {
            let (_, runtime, _) = self
                .frame_runtime(frame_id)
                .ok_or_else(|| format!("no frame with id {frame_id}"))?;
            runtime.borrow_mut().set_input_files(node, files)?;
        } else {
            let mut rt = self
                .tab_js()
                .runtime_mut()
                .ok_or_else(|| "no JavaScript runtime: no document loaded".to_string())?;
            rt.set_input_files(node, files)?;
        }
        // M229: replay the same events into sandbox (utility)
        // realms — automation registers its wait listener
        // there (Playwright directory upload waits on an
        // `input` promise from the utility world), while the
        // selection dispatch above ran in the document realm
        // only. Isolated dispatch: main listeners already ran
        // and must not run again through the merged walk.
        let sandboxes: Vec<_> = self
            .tab_js()
            .sandbox_runtimes
            .values()
            .cloned()
            .collect();
        for sandbox in sandboxes {
            let mut rt = sandbox.borrow_mut();
            if empty {
                rt.dispatch_event_isolated(node, "cancel", true, false);
            } else {
                rt.dispatch_event_isolated(node, "input", true, false);
                rt.dispatch_event_isolated(node, "change", true, false);
            }
        }
        Ok(())
    }

    /// CDP `DOM.setFileInputFiles` (M195): resolve the node
    /// by objectId / nodeId / backendNodeId (the M27 priority)
    /// and set its selected files. The server reads the paths
    /// from disk; a non-file-input node errors honestly.
    pub fn dom_set_file_input_files(
        &mut self,
        frame_id: Option<u64>,
        world: Option<&str>,
        node_id: Option<u64>,
        backend_node_id: Option<u64>,
        object_id: Option<JsObjectId>,
        files: Vec<SelectedFile>,
    ) -> Result<(), String> {
        let node = self.dom_resolve_target(frame_id, world, node_id, backend_node_id, object_id)?;
        self.set_files_on_node(&node, frame_id, files)
    }

    /// BiDi `input.setFiles` (M195): resolve the element by
    /// sharedId and set its selected files. The error carries
    /// the BiDi code: an unknown/stale sharedId is
    /// `no such element`; a node that is not a file input is
    /// `invalid argument` (W3C §7.9.3.3).
    pub fn bidi_set_files(
        &mut self,
        shared_id: &str,
        files: Vec<SelectedFile>,
    ) -> Result<(), (&'static str, String)> {
        let node = self
            .tab_js()
            .bidi_node_store
            .resolve(shared_id)
            .ok_or_else(|| {
                (
                    "no such element",
                    format!("no element with sharedId {shared_id}"),
                )
            })?;
        self.set_files_on_node(&node, None, files)
            .map_err(|message| ("invalid argument", message))
    }

    // --- Runtime prerequisites (found by the M27 Gate 1
    // baseline; see `docs/DOM_EVALUATION.md` §2) ---

    /// True when the `__veyra_refs` object `id` is a DOM node
    /// wrapper. Stale ids are not nodes.
    pub fn object_is_node(&mut self, id: JsObjectId) -> bool {
        self.object_is_node_in_realm(None, id)
    }

    /// M204 H13: `object_is_node` in an isolated world.
    pub fn object_is_node_in_realm(&mut self, world: Option<&str>, id: JsObjectId) -> bool {
        match self.dom_realm_runtime(None, world) {
            Ok(runtime) => runtime.borrow_mut().is_node_object(id),
            Err(_) => false,
        }
    }

    /// `Runtime.getProperties`: the object's own (or inherited,
    /// when `own_only` is false) properties as `(name, value,
    /// is_node)` triples.
    pub fn object_properties(
        &mut self,
        id: JsObjectId,
        own_only: bool,
    ) -> Result<Vec<ObjectProperty>, String> {
        self.object_properties_in_realm(None, id, own_only)
    }

    /// M204 H13: `object_properties` in an isolated world.
    pub fn object_properties_in_realm(
        &mut self,
        world: Option<&str>,
        id: JsObjectId,
        own_only: bool,
    ) -> Result<Vec<ObjectProperty>, String> {
        let runtime = self.dom_realm_runtime(None, world)?;
        let out = runtime
            .borrow_mut()
            .object_properties(id, own_only)
            .map_err(|e| e.message);
        out
    }

    /// `Runtime.releaseObject`: drop the `__veyra_refs` entry.
    /// Unknown ids are a no-op success.
    pub fn release_object(&mut self, id: JsObjectId) {
        self.release_object_in_realm(None, id);
    }

    /// M204 H13: `release_object` in an isolated world.
    pub fn release_object_in_realm(&mut self, world: Option<&str>, id: JsObjectId) {
        if let Ok(runtime) = self.dom_realm_runtime(None, world) {
            runtime.borrow_mut().release_object(id);
        }
    }
}
