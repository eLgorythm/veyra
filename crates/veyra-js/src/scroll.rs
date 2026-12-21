//! Scrolling state + pure scroll math (M88).
//!
//! Design (eval §1):
//! - Per-tab scroll state lives in `ScrollMaps`: plain `f32` data in
//!   `Rc<RefCell<...>>` cells shared between the Engine (populates it
//!   at layout refresh, drains it after JS) and the bindings (read and
//!   write it synchronously inside a script, so `el.scrollTop = 100;
//!   el.scrollTop` reads 100 in the same script). No JS values, no
//!   statics, no `OnceLock` (M41/M42 isolation).
//! - `ScrollInfo` per laid-out node: current offset, max offset,
//!   overflow (content) size, and the clip (scrollport) rect in page
//!   coordinates — everything the bindings need without a layout
//!   tree. The Engine fills it from the layout tree at refresh
//!   (`refresh_scroll_info`, `veyra-engine-api/src/dom.rs`); the
//!   offsets are PRESERVED across refreshes, clamped to the new max
//!   (the compositor re-applies them after a layer rebuild, so a
//!   scroll survives a layout rebuild).
//! - `adjust`: node pointer → cumulative ancestor CONTAINER scroll
//!   offset. The document offset is NOT folded in: readers
//!   (`getBoundingClientRect`, `elementFromPoint`, CDP
//!   `dom_geometry`) subtract both `adjust[ptr]` and the document
//!   offset, so a document scroll costs O(1) instead of O(nodes).
//! - `apply_scroll` / `apply_document_scroll` are the single
//!   writers: clamp, store, update `adjust` for the scrolled
//!   subtree, record the node in `dirty` for the Engine's
//!   after-JS compositor sync. The `ScrollHook` closure and the
//!   Engine both call them — there is one clamp, one walk.
//! - `scroll_into_view_offsets` is the pure, shared math for
//!   `Element.scrollIntoView` (bindings) and CDP
//!   `DOM.scrollIntoViewIfNeeded` (Engine): both build the same
//!   ancestor list and apply the returned offsets, so the two
//!   drivers cannot drift apart.
//!
//! `scroll` events (M210): `apply_scroll` /
//! `apply_document_scroll` queue a coalesced event target in
//! `ScrollMaps::events` whenever an offset actually changes;
//! the runtime tick drains and dispatches them (element
//! scroll does not bubble; document scroll bubbles to window).
//!
//! What is NOT here: the compositor side (scroll layers,
//! document-scroll rastering — `veyra-compositor`) and the
//! CDP/BiDi drivers.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use veyra_dom::{parent_node, traversal, NodeRef};

/// Scroll state for one laid-out node (M88): everything the JS
/// surface needs, in plain numbers. `offset_*` is the live scroll
/// offset (updated synchronously by the bindings); `max_*` is the
/// clamp bound (content − scrollport, floored at 0, and 0 for a
/// node that is not a scroll container); `content_*` is the
/// overflow size (`scrollHeight` / `scrollWidth`); `clip_*` is the
/// scrollport rect (the node's `clip`, i.e. its padding box) in
/// page coordinates — `scrollIntoView` math needs it, and the
/// bindings have no layout tree to ask.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScrollInfo {
    pub offset_x: f32,
    pub offset_y: f32,
    pub max_x: f32,
    pub max_y: f32,
    pub content_w: f32,
    pub content_h: f32,
    pub clip_x: f32,
    pub clip_y: f32,
    pub clip_w: f32,
    pub clip_h: f32,
    /// True when the node clips descendants (M216:
    /// `overflow: hidden|scroll|auto` gave it a layout clip),
    /// even when its content fits and it cannot scroll.
    /// IntersectionObserver ancestor clipping reads this.
    pub clips: bool,
}

impl ScrollInfo {
    pub fn new(
        max_x: f32,
        max_y: f32,
        content_w: f32,
        content_h: f32,
        clip: (f32, f32, f32, f32),
    ) -> Self {
        ScrollInfo {
            offset_x: 0.0,
            offset_y: 0.0,
            max_x,
            max_y,
            content_w,
            content_h,
            clip_x: clip.0,
            clip_y: clip.1,
            clip_w: clip.2,
            clip_h: clip.3,
            clips: false,
        }
    }

    /// True when this node can actually scroll on either axis.
    pub fn scrollable(&self) -> bool {
        self.max_x > 0.0 || self.max_y > 0.0
    }
}

/// The per-tab scroll maps (M88). One instance lives in
/// `HostState`; the Engine clones the `Rc`s into its hook
/// closures at runtime setup, so the hooks never borrow
/// `HostState` itself (a hook runs while a binding already
/// holds a `HostState` borrow — borrowing again would panic).
#[derive(Debug, Clone)]
pub struct ScrollMaps {
    /// Node pointer → `ScrollInfo`. Filled by the Engine at
    /// layout refresh; read/written by the bindings.
    pub info: Rc<RefCell<HashMap<usize, ScrollInfo>>>,
    /// Node pointer → cumulative ancestor container scroll
    /// offset (document offset NOT included — readers add it).
    /// Filled by the Engine at layout refresh; maintained
    /// incrementally by `apply_scroll`.
    pub adjust: Rc<RefCell<HashMap<usize, (f32, f32)>>>,
    /// The document scroll offset (window scroll). Read by
    /// `window.scrollX/scrollY` and `Page.getLayoutMetrics`.
    pub doc_offset: Rc<Cell<(f32, f32)>>,
    /// The document scroll clamp bound (content − viewport,
    /// floored at 0). Set by the Engine at layout refresh.
    pub doc_max: Rc<Cell<(f32, f32)>>,
    /// Nodes scrolled since the last drain (the Engine's
    /// after-JS compositor sync). Entries are `NodeRef`s, not
    /// pointers: the drain reads the CURRENT offset from
    /// `info` per node, so a double scroll before the drain
    /// still applies once, with the latest value.
    pub dirty: Rc<RefCell<Vec<NodeRef>>>,
    /// True when the document offset changed since the last
    /// drain.
    pub doc_dirty: Rc<Cell<bool>>,
    /// Queued `scroll` event targets (M210), coalesced per
    /// target until the tick dispatch drains them.
    pub events: Rc<RefCell<Vec<ScrollEventTarget>>>,
    /// Targets owed a `scrollend` (M216) with the instant it
    /// may fire: set/refreshed when a `scroll` event is
    /// dispatched, fired on the first tick at/after the
    /// deadline with no newer scroll (coalesced like
    /// `events`).
    pub scrollend_pending: Rc<RefCell<Vec<(ScrollEventTarget, std::time::Instant)>>>,
}

/// One queued `scroll` event (M210).
#[derive(Debug, Clone)]
pub enum ScrollEventTarget {
    Node(NodeRef),
    Document,
}

fn queue_scroll_event(maps: &ScrollMaps, target: ScrollEventTarget) {
    let mut events = maps.events.borrow_mut();
    let dup = events.iter().any(|e| match (e, &target) {
        (ScrollEventTarget::Document, ScrollEventTarget::Document) => true,
        (ScrollEventTarget::Node(a), ScrollEventTarget::Node(b)) => Rc::ptr_eq(a, b),
        _ => false,
    });
    if !dup {
        events.push(target);
    }
}

impl Default for ScrollMaps {
    fn default() -> Self {
        ScrollMaps {
            info: Rc::new(RefCell::new(HashMap::new())),
            adjust: Rc::new(RefCell::new(HashMap::new())),
            doc_offset: Rc::new(Cell::new((0.0, 0.0))),
            doc_max: Rc::new(Cell::new((0.0, 0.0))),
            dirty: Rc::new(RefCell::new(Vec::new())),
            doc_dirty: Rc::new(Cell::new(false)),
            events: Rc::new(RefCell::new(Vec::new())),
            scrollend_pending: Rc::new(RefCell::new(Vec::new())),
        }
    }
}

/// What the Engine's after-JS drain takes out of the maps.
#[derive(Debug, Default)]
pub struct ScrollUpdates {
    /// `(node, current x, current y)` per scrolled container.
    pub nodes: Vec<(NodeRef, f32, f32)>,
    /// The current document offset, when it changed.
    pub document: Option<(f32, f32)>,
}

impl ScrollMaps {
    /// Drain the dirty flags (M88): the Engine calls this in
    /// `after_js_for` (active tab only — the compositor is
    /// single-document) and applies the result to the
    /// compositor. Nodes whose `info` entry vanished since the
    /// scroll (layout rebuild dropped them) are skipped.
    pub fn take_updates(&self) -> ScrollUpdates {
        let dirty = std::mem::take(&mut *self.dirty.borrow_mut());
        let info = self.info.borrow();
        let nodes = dirty
            .into_iter()
            .filter_map(|node| {
                let ptr = Rc::as_ptr(&node) as usize;
                info.get(&ptr)
                    .map(|e| (node, e.offset_x, e.offset_y))
            })
            .collect();
        let document = if self.doc_dirty.take() {
            Some(self.doc_offset.get())
        } else {
            None
        };
        ScrollUpdates { nodes, document }
    }
}

/// True when `node` is the document element (`<html>`): its
/// parent is the document root. Scrolling it scrolls the
/// DOCUMENT, not a container — the one place the two scroll
/// mechanisms meet.
pub fn is_document_element(node: &NodeRef, document_root: &NodeRef) -> bool {
    match parent_node(node) {
        Some(parent) => Rc::ptr_eq(&parent, document_root),
        None => false,
    }
}

/// Scroll one node to `(x, y)` (M88) — the single writer used
/// by the `ScrollHook` and by the Engine. Clamps to the node's
/// max, updates `adjust` for the node's DOM subtree (the node's
/// own rect does not move; every descendant's does), and
/// records the node for the Engine's compositor sync.
/// Returns `false` when the node cannot scroll (no `info`
/// entry — never laid out / detached — or a non-scrollable
/// node); `true` when the scroll applied (or was already at
/// the target). A document-element node is routed to
/// `apply_document_scroll`.
pub fn apply_scroll(
    maps: &ScrollMaps,
    document_root: &NodeRef,
    node: &NodeRef,
    x: f32,
    y: f32,
) -> bool {
    if is_document_element(node, document_root) {
        return apply_document_scroll(maps, x, y);
    }
    // A non-finite value (NaN / ±Inf from a JS `ToNumber`)
    // never reaches the maps: it would poison every rect
    // computation downstream. Chrome ignores non-finite
    // scroll values; Veyra treats them as 0 (documented).
    let x = if x.is_finite() { x } else { 0.0 };
    let y = if y.is_finite() { y } else { 0.0 };
    let ptr = Rc::as_ptr(node) as usize;
    let (dx, dy, changed) = {
        let mut info = maps.info.borrow_mut();
        let Some(entry) = info.get_mut(&ptr) else {
            return false;
        };
        if !entry.scrollable() {
            return false;
        };
        let nx = x.clamp(0.0, entry.max_x);
        let ny = y.clamp(0.0, entry.max_y);
        let dx = nx - entry.offset_x;
        let dy = ny - entry.offset_y;
        entry.offset_x = nx;
        entry.offset_y = ny;
        (dx, dy, dx != 0.0 || dy != 0.0)
    };
    if !changed {
        return true;
    }
    // Every descendant's viewport rect moves by −(dx, dy):
    // their cumulative ancestor offset grows by (dx, dy).
    // Only entries that exist are touched (a node created
    // after the last layout refresh has no geometry either,
    // so its rect is unreachable until the next refresh
    // recomputes `adjust` wholesale).
    {
        let mut adjust = maps.adjust.borrow_mut();
        for desc in traversal::descendants(node) {
            let dptr = Rc::as_ptr(&desc) as usize;
            if let Some(a) = adjust.get_mut(&dptr) {
                a.0 += dx;
                a.1 += dy;
            }
        }
    }
    maps.dirty.borrow_mut().push(node.clone());
    queue_scroll_event(maps, ScrollEventTarget::Node(node.clone()));
    true
}

/// Scroll the document to `(x, y)` (M88): clamp to
/// `doc_max`, store, flag for the compositor sync. Always
/// returns `true` — scrolling a short document is a
/// successful no-op (offset stays 0), like Chrome.
pub fn apply_document_scroll(maps: &ScrollMaps, x: f32, y: f32) -> bool {
    let x = if x.is_finite() { x } else { 0.0 };
    let y = if y.is_finite() { y } else { 0.0 };
    let (mx, my) = maps.doc_max.get();
    let nx = x.clamp(0.0, mx);
    let ny = y.clamp(0.0, my);
    if maps.doc_offset.get() == (nx, ny) {
        return true;
    }
    maps.doc_offset.set((nx, ny));
    maps.doc_dirty.set(true);
    queue_scroll_event(maps, ScrollEventTarget::Document);
    true
}

/// Build the scrollable-ancestor list for `scrollIntoView`
/// (M88), shared by the JS binding and CDP
/// `DOM.scrollIntoViewIfNeeded`: walk the DOM parent chain
/// from `node` (nearest first); each scrollable ancestor
/// contributes its scrollport (clip in viewport coordinates —
/// page clip minus its own `adjust` minus the document
/// offset) and its scroll state; the walk ends at the
/// document element, which contributes the document as the
/// outermost pseudo-ancestor (clip = the viewport rect).
/// Ancestors that cannot scroll are skipped (they need no
/// movement); the target itself is never an ancestor.
pub fn scroll_into_view_ancestors(
    maps: &ScrollMaps,
    document_root: &NodeRef,
    node: &NodeRef,
    viewport: (f32, f32),
) -> Vec<(NodeRef, SivAncestor)> {
    let mut out = Vec::new();
    let (doc_x, doc_y) = maps.doc_offset.get();
    let (doc_mx, doc_my) = maps.doc_max.get();
    let info = maps.info.borrow();
    let adjust = maps.adjust.borrow();
    let mut cur = parent_node(node);
    while let Some(anc) = cur {
        if is_document_element(&anc, document_root) {
            out.push((
                anc.clone(),
                SivAncestor {
                    clip: (0.0, 0.0, viewport.0, viewport.1),
                    offset: (doc_x, doc_y),
                    max: (doc_mx, doc_my),
                },
            ));
            break;
        }
        let ptr = Rc::as_ptr(&anc) as usize;
        if let Some(e) = info.get(&ptr) {
            if e.scrollable() {
                let (ax, ay) = adjust.get(&ptr).copied().unwrap_or((0.0, 0.0));
                out.push((
                    anc.clone(),
                    SivAncestor {
                        clip: (
                            e.clip_x - ax - doc_x,
                            e.clip_y - ay - doc_y,
                            e.clip_w,
                            e.clip_h,
                        ),
                        offset: (e.offset_x, e.offset_y),
                        max: (e.max_x, e.max_y),
                    },
                ));
            }
        }
        cur = parent_node(&anc);
    }
    out
}

// ----------------------------------------------------------------
// `scrollIntoView` math (pure, shared by the JS binding and CDP)
// ----------------------------------------------------------------

/// One `scrollIntoView` alignment keyword (CSSOM View).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Start,
    Center,
    End,
    Nearest,
}

/// Parse an alignment keyword; anything else (including the
/// empty string) falls back to `default` — Veyra's bindings
/// are lenient rather than throwing WebIDL `TypeError`s for
/// a bad enum value (documented).
pub fn parse_align(value: &str, default: Align) -> Align {
    match value {
        "start" => Align::Start,
        "center" => Align::Center,
        "end" => Align::End,
        "nearest" => Align::Nearest,
        _ => default,
    }
}

/// One scrollable ancestor for `scroll_into_view_offsets`:
/// its scrollport (clip) rect and scroll state, all in
/// VIEWPORT coordinates (the caller subtracts `adjust` +
/// the document offset from the page-space clip first).
#[derive(Debug, Clone, Copy)]
pub struct SivAncestor {
    /// Scrollport rect `(x, y, w, h)`, viewport coordinates.
    pub clip: (f32, f32, f32, f32),
    /// Current scroll offset `(x, y)`.
    pub offset: (f32, f32),
    /// Clamp bound `(max_x, max_y)`.
    pub max: (f32, f32),
}

/// Compute the `scrollIntoView` scrolls (M88, CSSOM View "scroll
/// an element into view"): for each scrollable ancestor,
/// nearest-first, the offset that brings the target's rect
/// inside the ancestor's scrollport per `block` (y axis) and
/// `inline` (x axis). Returns `(ancestor index, new_x, new_y)`
/// for every ancestor that actually moves, in application
/// order. The target rect is simulated forward: after an
/// ancestor scrolls by `d`, the target's viewport rect shifts
/// by `−d` for the next (outer) ancestor — an ancestor's own
/// rect never moves when a descendant scrolls, so only the
/// target rect is tracked. Callers apply the returned offsets
/// (via the `ScrollHook` for nodes, the document hook for the
/// document pseudo-ancestor) and re-read rects afterwards.
///
/// `target`: the target's border box `(x, y, w, h)`, viewport
/// coordinates. `ancestors`: nearest-first; the document is
/// the last entry, with `clip` = the viewport rect.
pub fn scroll_into_view_offsets(
    target: (f32, f32, f32, f32),
    ancestors: &[SivAncestor],
    block: Align,
    inline: Align,
) -> Vec<(usize, f32, f32)> {
    let mut out = Vec::new();
    // Mutable target rect, shifted as ancestors scroll.
    let (mut tx, mut ty, tw, th) = target;
    for (i, a) in ancestors.iter().enumerate() {
        let (cx, cy, cw, ch) = a.clip;
        let (ox, oy) = a.offset;
        let (mx, my) = a.max;
        let dy = align_delta(ty, ty + th, cy, cy + ch, block);
        let dx = align_delta(tx, tx + tw, cx, cx + cw, inline);
        let nx = (ox + dx).clamp(0.0, mx);
        let ny = (oy + dy).clamp(0.0, my);
        let applied_dx = nx - ox;
        let applied_dy = ny - oy;
        if applied_dx != 0.0 || applied_dy != 0.0 {
            out.push((i, nx, ny));
            tx -= applied_dx;
            ty -= applied_dy;
        }
    }
    out
}

/// The scroll delta that aligns `[t0, t1]` inside `[c0, c1]`
/// per `align`. `nearest`: scroll only when the target sticks
/// out — top edge first (an overflowing target aligns its top,
/// per the CSSOM View nearest rule).
fn align_delta(t0: f32, t1: f32, c0: f32, c1: f32, align: Align) -> f32 {
    match align {
        Align::Start => t0 - c0,
        Align::End => t1 - c1,
        Align::Center => (t0 + t1) / 2.0 - (c0 + c1) / 2.0,
        Align::Nearest => {
            if t0 < c0 {
                t0 - c0
            } else if t1 > c1 {
                t1 - c1
            } else {
                0.0
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use veyra_dom::Node;

    /// A document root with `<html><body><div id="c"><span>`
    /// (parent links wired, like the parser leaves them).
    fn dom_fixture() -> (NodeRef, NodeRef, NodeRef, NodeRef) {
        let doc = Node::document();
        let html = Node::element("html");
        let body = Node::element("body");
        let cont = Node::element("div");
        let span = Node::element("span");
        for (parent, child) in [
            (&doc, &html),
            (&html, &body),
            (&body, &cont),
            (&cont, &span),
        ] {
            parent.borrow_mut().children.push(child.clone());
            child.borrow_mut().parent = Some(Rc::downgrade(parent));
        }
        (doc, html, cont, span)
    }

    fn maps_with_container(cont_ptr: usize) -> ScrollMaps {
        let maps = ScrollMaps::default();
        maps.info.borrow_mut().insert(
            cont_ptr,
            ScrollInfo::new(400.0, 400.0, 600.0, 600.0, (0.0, 0.0, 200.0, 200.0)),
        );
        maps
    }

    #[test]
    fn apply_scroll_clamps_and_updates_adjust() {
        let (doc, _html, cont, span) = dom_fixture();
        let cptr = Rc::as_ptr(&cont) as usize;
        let sptr = Rc::as_ptr(&span) as usize;
        let maps = maps_with_container(cptr);
        // The refresh would have seeded these; seed by hand.
        maps.adjust.borrow_mut().insert(cptr, (0.0, 0.0));
        maps.adjust.borrow_mut().insert(sptr, (0.0, 0.0));
        assert!(apply_scroll(&maps, &doc, &cont, 0.0, 100.0));
        let info = maps.info.borrow();
        assert_eq!((info[&cptr].offset_x, info[&cptr].offset_y), (0.0, 100.0));
        drop(info);
        // The container's own rect does not move; the
        // descendant's cumulative offset grows by the delta.
        assert_eq!(maps.adjust.borrow()[&cptr], (0.0, 0.0));
        assert_eq!(maps.adjust.borrow()[&sptr], (0.0, 100.0));
        // Clamp: 9999 → max 400; the adjust grows by the
        // remaining delta only (400 − 100 = 300).
        assert!(apply_scroll(&maps, &doc, &cont, 0.0, 9999.0));
        assert_eq!(maps.info.borrow()[&cptr].offset_y, 400.0);
        assert_eq!(maps.adjust.borrow()[&sptr], (0.0, 400.0));
        // A second scroll to the same offset is a no-op: no
        // new dirty entry, no adjust change.
        let dirty_before = maps.dirty.borrow().len();
        assert!(apply_scroll(&maps, &doc, &cont, 0.0, 400.0));
        assert_eq!(maps.dirty.borrow().len(), dirty_before);
    }

    #[test]
    fn apply_scroll_refuses_non_scrollable_and_unknown() {
        let (doc, _html, cont, _span) = dom_fixture();
        let maps = ScrollMaps::default();
        // No info entry at all (never laid out).
        assert!(!apply_scroll(&maps, &doc, &cont, 0.0, 50.0));
        // An entry with max 0 on both axes is not scrollable.
        let cptr = Rc::as_ptr(&cont) as usize;
        maps.info.borrow_mut().insert(
            cptr,
            ScrollInfo::new(0.0, 0.0, 200.0, 200.0, (0.0, 0.0, 200.0, 200.0)),
        );
        assert!(!apply_scroll(&maps, &doc, &cont, 0.0, 50.0));
    }

    #[test]
    fn document_scroll_clamps_and_flags_dirty() {
        let maps = ScrollMaps::default();
        maps.doc_max.set((0.0, 1400.0));
        assert!(apply_document_scroll(&maps, 0.0, 500.0));
        assert_eq!(maps.doc_offset.get(), (0.0, 500.0));
        assert!(maps.doc_dirty.get());
        // Clamp to the max; a short document never scrolls.
        assert!(apply_document_scroll(&maps, 0.0, 99999.0));
        assert_eq!(maps.doc_offset.get(), (0.0, 1400.0));
        let updates = maps.take_updates();
        assert_eq!(updates.document, Some((0.0, 1400.0)));
        assert!(updates.nodes.is_empty());
        // The drain clears the flag.
        assert!(!maps.doc_dirty.get());
        assert_eq!(maps.take_updates().document, None);
    }

    #[test]
    fn document_element_routes_to_document_scroll() {
        let (doc, html, _cont, _span) = dom_fixture();
        let maps = ScrollMaps::default();
        maps.doc_max.set((0.0, 1400.0));
        assert!(is_document_element(&html, &doc));
        assert!(apply_scroll(&maps, &doc, &html, 0.0, 300.0));
        assert_eq!(maps.doc_offset.get(), (0.0, 300.0));
        assert!(maps.dirty.borrow().is_empty());
    }

    #[test]
    fn siv_start_end_center_nearest() {
        // Target rect (viewport coords), container scrollport
        // at (0,0,200,200) with max 400 — the M88 gate fixture.
        let target = (0.0, 500.0, 200.0, 100.0);
        let anc = [SivAncestor {
            clip: (0.0, 0.0, 200.0, 200.0),
            offset: (0.0, 0.0),
            max: (400.0, 400.0),
        }];
        // start: target top → clip top (500 → 0 needs +500,
        // clamped to max 400).
        assert_eq!(
            scroll_into_view_offsets(target, &anc, Align::Start, Align::Start),
            vec![(0, 0.0, 400.0)]
        );
        // end: target bottom (600) → clip bottom (200).
        assert_eq!(
            scroll_into_view_offsets(target, &anc, Align::End, Align::End),
            vec![(0, 0.0, 400.0)]
        );
        // center: target center 550 → clip center 100.
        assert_eq!(
            scroll_into_view_offsets(target, &anc, Align::Center, Align::Center),
            vec![(0, 0.0, 400.0)]
        );
        // A small target below the fold, inside max range:
        // start scrolls exactly to its top.
        let small = (0.0, 250.0, 200.0, 50.0);
        assert_eq!(
            scroll_into_view_offsets(small, &anc, Align::Start, Align::Start),
            vec![(0, 0.0, 250.0)]
        );
        // center: target center 275 → clip center 100 → +175.
        assert_eq!(
            scroll_into_view_offsets(small, &anc, Align::Center, Align::Center),
            vec![(0, 0.0, 175.0)]
        );
        // nearest: already visible → no scroll.
        let visible = (0.0, 50.0, 200.0, 50.0);
        assert!(scroll_into_view_offsets(visible, &anc, Align::Nearest, Align::Nearest)
            .is_empty());
        // nearest, below the fold: scrolls the minimum (bottom
        // edge to the clip bottom: 300 − 200 = 100).
        let below = (0.0, 250.0, 200.0, 50.0);
        assert_eq!(
            scroll_into_view_offsets(below, &anc, Align::Nearest, Align::Nearest),
            vec![(0, 0.0, 100.0)]
        );
    }

    #[test]
    fn siv_nested_ancestors_shift_the_target_rect() {
        // Inner container (offset 0, max 400) inside an outer
        // container whose scrollport is at y 100..300 in
        // viewport coords; the target sits at y 500. The inner
        // scroll (start: +500, clamped to max 400) moves the
        // target to y 100 — inside the outer scrollport — so
        // the outer ancestor does not move.
        let target = (0.0, 500.0, 200.0, 100.0);
        let ancs = [
            SivAncestor {
                clip: (0.0, 0.0, 200.0, 200.0),
                offset: (0.0, 0.0),
                max: (400.0, 400.0),
            },
            SivAncestor {
                clip: (0.0, 100.0, 200.0, 200.0),
                offset: (0.0, 0.0),
                max: (400.0, 400.0),
            },
        ];
        assert_eq!(
            scroll_into_view_offsets(target, &ancs, Align::Start, Align::Start),
            vec![(0, 0.0, 400.0)]
        );
    }

    #[test]
    fn parse_align_defaults() {
        assert_eq!(parse_align("center", Align::Start), Align::Center);
        assert_eq!(parse_align("bogus", Align::Nearest), Align::Nearest);
        assert_eq!(parse_align("", Align::Start), Align::Start);
    }
}
