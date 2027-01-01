//! Layerization: split a flat [`DisplayList`] into a layer tree.
//!
//! Layers come from the display list's own group markers
//! (`Push/PopOpacity`, `Push/PopTransform`, `Push/PopClip`) and from
//! the layout tree's scroll containers. A layer's items are a slice
//! of the display list in page coordinates; its raster lives in
//! layer-local coordinates (origin = layer bounds origin) and is
//! produced by the compositor, not by the backend.
//!
//! Documented simplifications (M5):
//!
//! - Layer bounds are the union of the layer's own items' paint
//!   rects, clamped to the viewport and expanded by 1 px
//!   (anti-aliasing bleed). **Scroll layers are the exception:
//!   their bounds are NOT clamped to the viewport**, or scrolling
//!   would show blank past the first viewport of content (their
//!   raster covers the whole scrollable content). M203 A200-H34:
//!   every layer's bounds are still capped to
//!   `veyra_paint::MAX_PIXMAP_DIM`/`MAX_PIXMAP_PIXELS`, so 100k²
//!   scroll content degrades to a capped raster (blank past the
//!   cap) instead of OOM. Layer-tree depth is likewise capped
//!   ([`MAX_LAYER_DEPTH`], A200-H33): groups nested deeper merge
//!   into their ancestor layer.
//! - A layer with no items and no children is dropped. A layer with
//!   no items but with children is kept (its bounds are the union
//!   of its children's bounds) and never rasterized — its raster
//!   stays `None` and the backend skips it.
//! - Opacity is applied per layer at blit time (effective opacity
//!   = product of ancestor opacities). That is NOT the same as
//!   group isolation: when two children of an opacity layer overlap,
//!   each is blitted with the group opacity separately instead of
//!   being rendered into one group buffer first. For non-overlapping
//!   children the result is identical.

use veyra_dom::NodeRef;
use veyra_layout::{LayoutNode, LayoutPoint, LayoutRect, LayoutSize, LayoutTree};
use veyra_paint::{capped_pixmap_size, DisplayItem, DisplayList, Pixmap, Transform};

pub type LayerId = u64;

/// M203 A200-H33: maximum layer-tree depth. Thousands of nested
/// opacity/transform/clip groups would otherwise build a tree
/// whose rasterize/blit/drop recursion — and retained
/// full-viewport rasters — are unbounded. Groups past the cap
/// merge into the ancestor layer (their opacity/transform/clip
/// is not applied separately).
pub const MAX_LAYER_DEPTH: usize = 32;

/// Scroll state of one scrollable layer.
#[derive(Debug, Clone, PartialEq)]
pub struct ScrollState {
    /// Current scroll offset, clamped to [0, max].
    pub offset: LayoutPoint,
    /// scrollable_size − viewport_size, floored at 0.
    pub max_offset: LayoutPoint,
    /// The clip (visible) size.
    pub viewport_size: LayoutSize,
    /// `overflow_size` of the container.
    pub content_size: LayoutSize,
}

impl ScrollState {
    pub fn new(content_size: LayoutSize, viewport_size: LayoutSize) -> Self {
        ScrollState {
            offset: LayoutPoint::new(0.0, 0.0),
            max_offset: LayoutPoint::new(
                (content_size.width - viewport_size.width).max(0.0),
                (content_size.height - viewport_size.height).max(0.0),
            ),
            viewport_size,
            content_size,
        }
    }

    /// Set the offset, clamped to [0, max_offset] on each axis.
    pub fn set_offset(&mut self, x: f32, y: f32) {
        self.offset = LayoutPoint::new(
            x.clamp(0.0, self.max_offset.x),
            y.clamp(0.0, self.max_offset.y),
        );
    }
}

/// One layer of the composited scene.
#[derive(Debug)]
pub struct Layer {
    pub id: LayerId,
    /// Debug label, e.g. "root", "opacity:0.5", "scroll:div".
    pub name: String,
    /// `Some(_)` only for scroll layers (the container element).
    pub node: Option<NodeRef>,
    /// In compositor (page) coordinates.
    pub bounds: LayoutRect,
    /// This layer's slice of the display list (page coordinates).
    pub items: Vec<DisplayItem>,
    /// `veyra_paint::Transform`, identity unless a transform group.
    pub transform: Transform,
    /// 1.0 unless an opacity group.
    pub opacity: f32,
    /// Clip rect for this layer's content (page coordinates).
    pub clip: Option<LayoutRect>,
    pub scroll: Option<ScrollState>,
    /// Document scroll offset (M88): set ONLY on the root
    /// layer, by `Compositor::set_document_scroll`. The root
    /// has no clip, so it never gets a `ScrollState`; the
    /// offset lives here so the backend can shift the root's
    /// CHILDREN at blit time (their rasters are page-
    /// coordinate). The root's OWN raster is pre-shifted at
    /// rasterize time instead, so it gets no extra transform.
    /// (0, 0) for every non-root layer.
    pub doc_offset: LayoutPoint,
    /// Nested layers, in paint order.
    pub children: Vec<Layer>,
    /// Cached raster, layer-local coordinates.
    pub raster: Option<Pixmap>,
    pub raster_dirty: bool,
    /// M272: page-coordinate damage rects for a partial
    /// re-raster of the retained `raster`. Empty while
    /// `raster_dirty` means the whole layer re-rasters.
    pub damage_rects: Vec<LayoutRect>,
    /// M209: index in `items` where items added after the
    /// last child layer was attached begin — they must flush
    /// into a segment child to keep display-list order (see
    /// `flush_segment`). `None` = no segment pending.
    pub segment_from: Option<usize>,
}

impl Layer {
    fn new(id: LayerId, name: String) -> Self {
        Layer {
            id,
            name,
            node: None,
            bounds: LayoutRect::new(0.0, 0.0, 0.0, 0.0),
            items: Vec::new(),
            transform: Transform::identity(),
            opacity: 1.0,
            clip: None,
            scroll: None,
            doc_offset: LayoutPoint::new(0.0, 0.0),
            children: Vec::new(),
            raster: None,
            raster_dirty: true,
            damage_rects: Vec::new(),
            segment_from: None,
        }
    }

    pub fn find(&self, id: LayerId) -> Option<&Layer> {
        if self.id == id {
            return Some(self);
        }
        self.children.iter().find_map(|c| c.find(id))
    }

    pub fn find_mut(&mut self, id: LayerId) -> Option<&mut Layer> {
        if self.id == id {
            return Some(self);
        }
        self.children.iter_mut().find_map(|c| c.find_mut(id))
    }

    pub fn find_scroll_by_node(&self, node: &NodeRef) -> Option<&Layer> {
        if self.scroll.is_some() {
            if let Some(n) = &self.node {
                if std::rc::Rc::ptr_eq(n, node) {
                    return Some(self);
                }
            }
        }
        self.children
            .iter()
            .find_map(|c| c.find_scroll_by_node(node))
    }

    /// Like `find_scroll_by_node`, but matched by the
    /// container node's pointer (M88 — the
    /// `ensure_compositor` re-apply path has only pointers,
    /// not nodes).
    pub fn find_scroll_by_ptr(&self, ptr: usize) -> Option<&Layer> {
        if self.scroll.is_some() {
            if let Some(n) = &self.node {
                if std::rc::Rc::as_ptr(n) as usize == ptr {
                    return Some(self);
                }
            }
        }
        self.children
            .iter()
            .find_map(|c| c.find_scroll_by_ptr(ptr))
    }

    pub fn scrollable_layers(&self) -> Vec<&Layer> {
        let mut out = Vec::new();
        if self.scroll.is_some() {
            out.push(self);
        }
        for c in &self.children {
            out.extend(c.scrollable_layers());
        }
        out
    }

    /// Total layers in this subtree, including self.
    pub fn count(&self) -> usize {
        1 + self.children.iter().map(Layer::count).sum::<usize>()
    }

    /// Mark this layer and all descendants raster-dirty.
    pub fn mark_subtree_dirty(&mut self) {
        self.raster_dirty = true;
        self.damage_rects.clear();
        for c in &mut self.children {
            c.mark_subtree_dirty();
        }
    }
}

/// A scroll container found in the layout tree: a node whose
/// `clip` is set and whose `overflow_size` exceeds its content size.
struct ScrollContainer {
    clip: LayoutRect,
    node: NodeRef,
    overflow_size: LayoutSize,
}

fn collect_scroll_containers(node: &LayoutNode, out: &mut Vec<ScrollContainer>) {
    if let (Some(clip), Some(n)) = (node.clip, node.node.clone()) {
        let content = node.box_model.content;
        if node.overflow_size.width > content.width + 0.01
            || node.overflow_size.height > content.height + 0.01
        {
            out.push(ScrollContainer {
                clip,
                node: n,
                overflow_size: node.overflow_size,
            });
        }
    }
    for child in &node.children {
        collect_scroll_containers(child, out);
    }
}

fn rects_match(a: LayoutRect, b: LayoutRect) -> bool {
    (a.x - b.x).abs() <= 0.01
        && (a.y - b.y).abs() <= 0.01
        && (a.width - b.width).abs() <= 0.01
        && (a.height - b.height).abs() <= 0.01
}

/// Split a display list into layers. See the module docs for the
/// rules. The result is a `Vec` whose first (and normally only)
/// element is the root layer; it is empty when the display list
/// produced no layers at all.
///
/// M88: non-scroll layers are clamped to the VISIBLE window —
/// the viewport shifted by `doc_offset` — so a layer below the
/// fold gets its full bounds (and a real raster) once it scrolls
/// into view. The ROOT keeps the unshifted viewport clamp: its
/// raster stays viewport-sized and is re-rendered windowed by
/// −`doc_offset` at rasterize time (shifting the root's clamp
/// would double-shift its raster — its rasterize translation
/// already adds `doc_offset` to `bounds.origin`). A document
/// scroll therefore rebuilds the layers with the new window
/// (the engine marks `compositor_dirty`); a container scroll
/// never does.
pub fn build_layers(list: &DisplayList, tree: &LayoutTree, doc_offset: LayoutPoint) -> Vec<Layer> {
    let viewport = LayoutRect::new(0.0, 0.0, list.size.width, list.size.height);
    let window = LayoutRect::new(
        doc_offset.x,
        doc_offset.y,
        list.size.width,
        list.size.height,
    );
    let mut containers: Vec<ScrollContainer> = Vec::new();
    if let Some(root) = &tree.root {
        collect_scroll_containers(root, &mut containers);
    }
    let mut used_container = vec![false; containers.len()];
    let mut next_id: LayerId = 0;
    macro_rules! new_id {
        () => {{
            let id = next_id;
            next_id += 1;
            id
        }};
    }

    // The stack always holds the root layer at the bottom.
    let mut stack: Vec<Layer> = vec![Layer::new(new_id!(), "root".to_string())];
    // One frame per open group: whether it created a layer or
    // was ignored (identity transform, or past MAX_LAYER_DEPTH).
    // A Pop must close exactly its own group — an ignored
    // group's Pop must not close a real layer, and a real
    // group's Pop must not be eaten by an ignored ancestor.
    // (The identity case previously let PopTransform close the
    // parent layer early.)
    let mut frames: Vec<bool> = Vec::new(); // true = layer pushed

    for item in &list.items {
        match item {
            DisplayItem::PushOpacity { opacity } => {
                if stack.len() - 1 >= MAX_LAYER_DEPTH {
                    frames.push(false);
                    continue;
                }
                let mut layer = Layer::new(new_id!(), format!("opacity:{opacity}"));
                layer.opacity = (*opacity).clamp(0.0, 1.0);
                stack.push(layer);
                frames.push(true);
            }
            DisplayItem::PushTransform { transform } => {
                if transform.is_identity() || stack.len() - 1 >= MAX_LAYER_DEPTH {
                    // Identity transforms do NOT create a layer;
                    // the markers are dropped and items stay put.
                    frames.push(false);
                    continue;
                }
                let mut layer = Layer::new(new_id!(), "transform".to_string());
                layer.transform = *transform;
                stack.push(layer);
                frames.push(true);
            }
            DisplayItem::PushClip { rect } => {
                if stack.len() - 1 >= MAX_LAYER_DEPTH {
                    frames.push(false);
                    continue;
                }
                // First unused scroll container whose clip matches.
                let matched = containers
                    .iter()
                    .enumerate()
                    .find(|(i, c)| !used_container[*i] && rects_match(c.clip, *rect));
                let layer = if let Some((i, c)) = matched {
                    used_container[i] = true;
                    let tag = c
                        .node
                        .borrow()
                        .tag_name()
                        .unwrap_or("?")
                        .to_string();
                    let mut layer = Layer::new(new_id!(), format!("scroll:{tag}"));
                    layer.node = Some(c.node.clone());
                    layer.clip = Some(c.clip);
                    layer.scroll = Some(ScrollState::new(
                        c.overflow_size,
                        LayoutSize::new(c.clip.width, c.clip.height),
                    ));
                    layer
                } else {
                    let mut layer = Layer::new(new_id!(), "clip".to_string());
                    layer.clip = Some(*rect);
                    layer
                };
                stack.push(layer);
                frames.push(true);
            }
            DisplayItem::PopOpacity | DisplayItem::PopTransform | DisplayItem::PopClip => {
                if frames.pop() == Some(true) && stack.len() > 1 {
                    let layer = stack.pop().unwrap();
                    close_layer(layer, &mut stack, window, &mut next_id);
                }
                // Unbalanced Pop (empty stack below root): ignored.
            }
            other => {
                let top = stack.last_mut().unwrap();
                if !top.children.is_empty() && top.segment_from.is_none() {
                    top.segment_from = Some(top.items.len());
                }
                top.items.push(other.clone());
            }
        }
    }
    // Unclosed groups at end of list: close them innermost-first.
    while stack.len() > 1 {
        let layer = stack.pop().unwrap();
        close_layer(layer, &mut stack, window, &mut next_id);
    }
    let mut root = stack.pop().unwrap();
    // M209 A200-M31: trailing root items after the last group
    // must paint AFTER that group, not in the root raster
    // underneath it — flush them as a final segment.
    flush_segment(&mut root, window, &mut next_id);
    finish_bounds(&mut root, viewport, false);
    if root.items.is_empty() && root.children.is_empty() {
        Vec::new()
    } else {
        vec![root]
    }
}

/// Compute a layer's bounds from its own items (union of paint
/// rects), falling back to the union of its children's bounds when
/// it has no items. Non-scroll layers are clamped to the viewport;
/// scroll layers are not (see module docs). Bounds are expanded by
/// 1 px on every side for anti-aliasing bleed.
fn finish_bounds(layer: &mut Layer, viewport: LayoutRect, is_scroll: bool) {
    let mut bounds: Option<LayoutRect> = None;
    for item in &layer.items {
        if let Some(r) = item.paint_rect() {
            bounds = Some(match bounds {
                None => r,
                Some(b) => b.union(r),
            });
        }
    }
    if bounds.is_none() {
        for child in &layer.children {
            bounds = Some(match bounds {
                None => child.bounds,
                Some(b) => b.union(child.bounds),
            });
        }
    }
    let mut b = bounds.unwrap_or(LayoutRect::new(0.0, 0.0, 0.0, 0.0));
    if !is_scroll {
        // Clamp to the viewport (intersection; empty stays empty).
        let x = b.x.max(viewport.x);
        let y = b.y.max(viewport.y);
        let right = b.right().min(viewport.right());
        let bottom = b.bottom().min(viewport.bottom());
        b = LayoutRect::new(x, y, (right - x).max(0.0), (bottom - y).max(0.0));
    }
    // H34: cap the raster size this layer can demand (scroll
    // layers reach here unclamped). Origin is kept, so the
    // retained raster still blits at the right place; content
    // past the cap is blank.
    let (cap_w, cap_h) = capped_pixmap_size(
        (b.width + 2.0).ceil().max(0.0) as u32,
        (b.height + 2.0).ceil().max(0.0) as u32,
    );
    layer.bounds = LayoutRect::new(
        b.x - 1.0,
        b.y - 1.0,
        (b.width + 2.0).min(cap_w as f32),
        (b.height + 2.0).min(cap_h as f32),
    );
}

/// M209 A200-M31: move a layer's accumulated items into a
/// segment child layer, preserving display-list order relative
/// to group children. Without this, items painted after a
/// group in the display list land in the parent raster and
/// blit UNDER the group layer. No-op when the layer has no
/// children yet (its items are simply its raster) or no items.
fn flush_segment(layer: &mut Layer, viewport: LayoutRect, next_id: &mut LayerId) {
    let Some(from) = layer.segment_from.take() else {
        return;
    };
    if from >= layer.items.len() {
        return;
    }
    let mut segment = Layer::new(*next_id, "segment".to_string());
    *next_id += 1;
    segment.items = layer.items.drain(from..).collect();
    let is_scroll = layer.scroll.is_some();
    finish_bounds(&mut segment, viewport, is_scroll);
    layer.children.push(segment);
}

/// Close a popped layer: finalize its bounds, drop it when empty
/// (no items, no children), otherwise attach it to its new parent.
fn close_layer(mut layer: Layer, stack: &mut Vec<Layer>, viewport: LayoutRect, next_id: &mut LayerId) {
    // Trailing items inside this layer paint after its groups.
    flush_segment(&mut layer, viewport, next_id);
    let is_scroll = layer.scroll.is_some();
    finish_bounds(&mut layer, viewport, is_scroll);
    if layer.items.is_empty() && layer.children.is_empty() {
        return;
    }
    // Parent items accumulated before this group paint before it.
    let parent = stack.last_mut().unwrap();
    flush_segment(parent, viewport, next_id);
    parent.children.push(layer);
}

#[cfg(test)]
mod tests {
    use super::*;
    use veyra_layout::LayoutSize;
    use veyra_paint::{CornerRadii, PaintColor};

    fn bg(x: f32, y: f32, w: f32, h: f32) -> DisplayItem {
        DisplayItem::Background {
            rect: LayoutRect::new(x, y, w, h),
            color: PaintColor::new(255, 0, 0, 255),
            radii: CornerRadii::ZERO,
        }
    }

    fn empty_tree() -> LayoutTree {
        LayoutTree { root: None, viewport: LayoutSize::new(800.0, 600.0) }
    }

    fn list(items: Vec<DisplayItem>) -> DisplayList {
        DisplayList { items, size: LayoutSize::new(800.0, 600.0) }
    }

    #[test]
    fn scroll_state_clamps() {
        let mut s = ScrollState::new(
            LayoutSize::new(100.0, 500.0),
            LayoutSize::new(100.0, 200.0),
        );
        assert_eq!(s.max_offset, LayoutPoint::new(0.0, 300.0));
        s.set_offset(50.0, 9999.0);
        assert_eq!(s.offset, LayoutPoint::new(0.0, 300.0));
        s.set_offset(-5.0, -10.0);
        assert_eq!(s.offset, LayoutPoint::new(0.0, 0.0));
        // Content smaller than the viewport: no scrolling.
        let s2 = ScrollState::new(LayoutSize::new(50.0, 50.0), LayoutSize::new(100.0, 100.0));
        assert_eq!(s2.max_offset, LayoutPoint::new(0.0, 0.0));
    }

    #[test]
    fn opacity_group_becomes_layer() {
        let layers = build_layers(
            &list(vec![
                bg(0.0, 0.0, 800.0, 600.0),
                DisplayItem::PushOpacity { opacity: 0.5 },
                bg(10.0, 10.0, 100.0, 50.0),
                DisplayItem::PopOpacity,
            ]),
            &empty_tree(),
            LayoutPoint::new(0.0, 0.0),
        );
        assert_eq!(layers.len(), 1);
        let root = &layers[0];
        assert_eq!(root.name, "root");
        assert_eq!(root.items.len(), 1);
        assert_eq!(root.children.len(), 1);
        let child = &root.children[0];
        assert_eq!(child.opacity, 0.5);
        assert_eq!(child.name, "opacity:0.5");
        assert_eq!(child.items.len(), 1);
        // Bounds = item union expanded by 1 px.
        assert_eq!(child.bounds, LayoutRect::new(9.0, 9.0, 102.0, 52.0));
        assert!(root.find(child.id).is_some());
    }

    #[test]
    fn m209_items_after_group_flush_as_segment() {
        let layers = build_layers(
            &list(vec![
                bg(0.0, 0.0, 10.0, 10.0),
                DisplayItem::PushOpacity { opacity: 0.5 },
                bg(0.0, 0.0, 10.0, 10.0),
                DisplayItem::PopOpacity,
                bg(20.0, 20.0, 10.0, 10.0),
            ]),
            &empty_tree(),
            LayoutPoint::new(0.0, 0.0),
        );
        let root = &layers[0];
        // Order: root raster (before), opacity child, segment (after).
        assert_eq!(root.items.len(), 1);
        assert_eq!(root.children.len(), 2);
        assert_eq!(root.children[0].name, "opacity:0.5");
        assert_eq!(root.children[1].name, "segment");
        assert_eq!(root.children[1].items.len(), 1);
    }

    #[test]
    fn identity_transform_creates_no_layer() {
        let layers = build_layers(
            &list(vec![
                DisplayItem::PushTransform { transform: Transform::identity() },
                bg(0.0, 0.0, 10.0, 10.0),
                DisplayItem::PopTransform,
            ]),
            &empty_tree(),
            LayoutPoint::new(0.0, 0.0),
        );
        assert_eq!(layers.len(), 1);
        assert_eq!(layers[0].children.len(), 0);
        assert_eq!(layers[0].items.len(), 1);
    }

    #[test]
    fn transform_group_becomes_layer() {
        let t = Transform::translate(10.0, 20.0);
        let layers = build_layers(
            &list(vec![
                DisplayItem::PushTransform { transform: t },
                bg(0.0, 0.0, 50.0, 50.0),
                DisplayItem::PopTransform,
            ]),
            &empty_tree(),
            LayoutPoint::new(0.0, 0.0),
        );
        assert_eq!(layers[0].children.len(), 1);
        assert_eq!(layers[0].children[0].transform, t);
    }

    #[test]
    fn nested_groups_keep_paint_order() {
        let layers = build_layers(
            &list(vec![
                DisplayItem::PushOpacity { opacity: 0.5 },
                bg(0.0, 0.0, 10.0, 10.0),
                DisplayItem::PushTransform { transform: Transform::scale(2.0, 2.0) },
                bg(20.0, 20.0, 10.0, 10.0),
                DisplayItem::PopTransform,
                DisplayItem::PopOpacity,
            ]),
            &empty_tree(),
            LayoutPoint::new(0.0, 0.0),
        );
        let root = &layers[0];
        assert_eq!(root.children.len(), 1);
        let op = &root.children[0];
        assert_eq!(op.children.len(), 1);
        assert_eq!(op.children[0].transform, Transform::scale(2.0, 2.0));
        // The opacity layer has one own item and one child.
        assert_eq!(op.items.len(), 1);
    }

    #[test]
    fn empty_groups_are_dropped() {
        let layers = build_layers(
            &list(vec![
                bg(0.0, 0.0, 800.0, 600.0),
                DisplayItem::PushOpacity { opacity: 0.5 },
                DisplayItem::PopOpacity,
                DisplayItem::PushClip { rect: LayoutRect::new(0.0, 0.0, 10.0, 10.0) },
                DisplayItem::PopClip,
            ]),
            &empty_tree(),
            LayoutPoint::new(0.0, 0.0),
        );
        assert_eq!(layers.len(), 1);
        assert!(layers[0].children.is_empty());
        // A wholly empty list yields no layers at all.
        assert!(build_layers(&list(vec![]), &empty_tree(), LayoutPoint::new(0.0, 0.0)).is_empty());
    }

    #[test]
    fn plain_clip_layer_records_clip() {
        let layers = build_layers(
            &list(vec![
                DisplayItem::PushClip { rect: LayoutRect::new(5.0, 5.0, 100.0, 100.0) },
                bg(0.0, 0.0, 200.0, 200.0),
                DisplayItem::PopClip,
            ]),
            &empty_tree(),
            LayoutPoint::new(0.0, 0.0),
        );
        let child = &layers[0].children[0];
        assert_eq!(child.name, "clip");
        assert_eq!(child.clip, Some(LayoutRect::new(5.0, 5.0, 100.0, 100.0)));
        assert!(child.scroll.is_none());
    }

    // M203 A200-H33: thousands of nested groups build a tree
    // at most MAX_LAYER_DEPTH deep; items still land somewhere.
    #[test]
    fn nested_groups_are_depth_capped() {
        let mut items = vec![DisplayItem::PushOpacity { opacity: 0.5 }; 5000];
        items.push(bg(0.0, 0.0, 10.0, 10.0));
        items.extend(vec![DisplayItem::PopOpacity; 5000]);
        let layers = build_layers(&list(items), &empty_tree(), LayoutPoint::new(0.0, 0.0));
        fn depth(layer: &Layer) -> usize {
            1 + layer.children.iter().map(depth).max().unwrap_or(0)
        }
        assert!(depth(&layers[0]) <= MAX_LAYER_DEPTH + 1);
        assert_eq!(layers[0].count(), MAX_LAYER_DEPTH + 1);
    }

    // Identity transform inside an opacity group must not let
    // its Pop close the opacity layer early.
    #[test]
    fn identity_transform_pop_does_not_close_parent() {
        let layers = build_layers(
            &list(vec![
                DisplayItem::PushOpacity { opacity: 0.5 },
                DisplayItem::PushTransform { transform: Transform::identity() },
                bg(0.0, 0.0, 10.0, 10.0),
                DisplayItem::PopTransform,
                bg(20.0, 0.0, 10.0, 10.0),
                DisplayItem::PopOpacity,
            ]),
            &empty_tree(),
            LayoutPoint::new(0.0, 0.0),
        );
        assert_eq!(layers[0].children.len(), 1);
        assert_eq!(layers[0].children[0].items.len(), 2);
        assert!(layers[0].items.is_empty());
    }

    // M203 A200-H34: even with a 100k x 100k viewport/content,
    // layer bounds (hence raster size) stay within the caps.
    #[test]
    fn huge_bounds_are_capped() {
        let big = DisplayList {
            items: vec![bg(0.0, 0.0, 100_000.0, 100_000.0)],
            size: LayoutSize::new(100_000.0, 100_000.0),
        };
        let layers = build_layers(&big, &empty_tree(), LayoutPoint::new(0.0, 0.0));
        let b = layers[0].bounds;
        assert!(b.width <= veyra_paint::MAX_PIXMAP_DIM as f32);
        assert!(b.height <= veyra_paint::MAX_PIXMAP_DIM as f32);
        assert!((b.width as u64) * (b.height as u64) <= veyra_paint::MAX_PIXMAP_PIXELS + 65_536);
    }

    #[test]
    fn bounds_are_clamped_to_viewport() {
        let layers = build_layers(
            &list(vec![bg(700.0, 500.0, 500.0, 500.0)]),
            &empty_tree(),
            LayoutPoint::new(0.0, 0.0),
        );
        // Item 700..1200 x 500..1000, clamped to the 800x600
        // viewport, then expanded by 1 px.
        assert_eq!(layers[0].bounds, LayoutRect::new(699.0, 499.0, 102.0, 102.0));
    }
}
