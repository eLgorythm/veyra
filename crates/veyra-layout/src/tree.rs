//! The layout tree: an owned snapshot built from the DOM +
//! computed styles. Geometry is NOT stored in DOM nodes; the tree is
//! rebuilt when dirty (see `LayoutEngine`).

use std::rc::Rc;

use veyra_dom::NodeRef;
use veyra_style::ComputedStyle;

use crate::geometry::{BoxModel, LayoutPoint, LayoutRect, LayoutSize};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Display {
    Block,
    Inline,
    InlineBlock,
    Flex,
    InlineFlex,
    Grid,
    InlineGrid,
    FlowRoot,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Position {
    Static,
    Relative,
    Absolute,
    Fixed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Overflow {
    Visible,
    Hidden,
    Scroll,
    Auto,
}

/// One fragment of inline content on one line.
#[derive(Debug, Clone)]
pub struct InlineFragment {
    /// Element the fragment belongs to (None for anonymous text).
    pub node: Option<NodeRef>,
    /// Source text run shared with the layout tree (M13: no
    /// per-fragment `String` clone). The fragment's slice is
    /// `text_start..text_end` within it — use `text()`.
    pub text: Rc<str>,
    pub text_start: u32,
    pub text_end: u32,
    /// Absolute page coordinates.
    pub rect: LayoutRect,
    /// Absolute y of the alphabetic baseline.
    pub baseline: f32,
}

impl InlineFragment {
    /// This fragment's text: the `text_start..text_end` slice of
    /// the shared run.
    pub fn text(&self) -> &str {
        &self.text[self.text_start as usize..self.text_end as usize]
    }
}

#[derive(Debug, Clone)]
pub struct LineBox {
    pub rect: LayoutRect,
    pub baseline: f32,
    pub fragments: Vec<InlineFragment>,
}

/// One box in the layout tree.
#[derive(Debug, Clone)]
pub struct LayoutNode {
    /// DOM node this box was built from (None for anonymous boxes).
    pub node: Option<NodeRef>,
    pub is_anonymous: bool,
    pub display: Display,
    pub position: Position,
    pub z_index: Option<i32>,
    /// Computed style, shared with the StyleMap via `Rc` (M11) —
    /// never deep-cloned at build time.
    pub style: std::rc::Rc<ComputedStyle>,
    /// Content rect is in absolute page coordinates.
    pub box_model: BoxModel,
    /// Scrollable overflow size (content size incl. overflowing
    /// descendants), relative to the content-box origin; at least the
    /// content size.
    pub overflow_size: LayoutSize,
    /// Clip rect (padding box) when overflow clips; None = visible.
    pub clip: Option<LayoutRect>,
    /// True when this box establishes a new block formatting context
    /// (flow-root, flex container, …): margins do not collapse
    /// through it.
    pub creates_bfc: bool,
    pub children: Vec<LayoutNode>,
    /// Non-empty only for inline formatting contexts.
    pub lines: Vec<LineBox>,
    /// Some(_) only for text-run leaf nodes (display Inline).
    /// Shared with the inline atoms via `Rc` (M13) — never
    /// deep-cloned at collect time.
    pub text: Option<Rc<str>>,
    /// Intrinsic size (width, height) of a decoded `<img>` —
    /// `None` when no image is loaded for this node. Set at tree
    /// build time from the engine's image cache; used as the
    /// fallback size when neither CSS nor width/height attributes
    /// constrain the box (M8).
    pub intrinsic_size: Option<(u32, u32)>,
    /// Absolute y of the baseline, 0 when not applicable.
    pub baseline: f32,
    /// Stored `position: relative` offset (resolved during layout,
    /// applied in a final pass so siblings are not affected and
    /// fixed-position descendants do not move with the ancestor).
    pub relative_offset: LayoutPoint,
    /// M275 incremental-layout fingerprint of this subtree
    /// (see `incremental::annotate`); `(0, 0)` when the tree
    /// was built without annotation (full-layout oracle path).
    pub reuse_fp: (u64, u64),
    /// Layout-node count of this subtree (M275).
    pub reuse_nodes: u32,
    /// True when this subtree must never be transplanted
    /// (out-of-flow descendant with an external containing
    /// block — M275).
    pub reuse_blocked: bool,
}

impl LayoutNode {
    pub fn new(node: Option<NodeRef>, display: Display, style: std::rc::Rc<ComputedStyle>) -> Self {
        let is_anonymous = node.is_none();
        LayoutNode {
            node,
            is_anonymous,
            display,
            position: Position::Static,
            z_index: None,
            style,
            box_model: BoxModel::default(),
            overflow_size: LayoutSize::zero(),
            clip: None,
            creates_bfc: false,
            children: Vec::new(),
            lines: Vec::new(),
            text: None,
            intrinsic_size: None,
            baseline: 0.0,
            relative_offset: LayoutPoint::new(0.0, 0.0),
            reuse_fp: (0, 0),
            reuse_nodes: 0,
            reuse_blocked: false,
        }
    }

    /// Find the layout node built from `node` (ptr_eq, depth-first).
    pub fn find_by_node(&self, node: &NodeRef) -> Option<&LayoutNode> {
        if let Some(n) = &self.node {
            if std::rc::Rc::ptr_eq(n, node) {
                return Some(self);
            }
        }
        for child in &self.children {
            if let Some(found) = child.find_by_node(node) {
                return Some(found);
            }
        }
        // Inline fragments also carry the element node.
        for line in &self.lines {
            for frag in &line.fragments {
                if let Some(n) = &frag.node {
                    if std::rc::Rc::ptr_eq(n, node) {
                        return Some(self);
                    }
                }
            }
        }
        None
    }

    pub fn border_box(&self) -> LayoutRect {
        self.box_model.border_box()
    }
    pub fn margin_box(&self) -> LayoutRect {
        self.box_model.margin_box()
    }

    /// Shift this node's own boxes (not its children).
    fn shift_self(&mut self, dx: f32, dy: f32) {
        self.box_model.content.x += dx;
        self.box_model.content.y += dy;
        if let Some(clip) = &mut self.clip {
            clip.x += dx;
            clip.y += dy;
        }
        self.baseline += dy;
        for line in &mut self.lines {
            line.rect.x += dx;
            line.rect.y += dy;
            line.baseline += dy;
            for frag in &mut line.fragments {
                frag.rect.x += dx;
                frag.rect.y += dy;
                frag.baseline += dy;
            }
        }
    }

    /// Shift this node and its whole subtree by (dx, dy). Used for
    /// `position: relative` offsets and for placing atomic boxes.
    pub fn shift_subtree(&mut self, dx: f32, dy: f32) {
        self.shift_self(dx, dy);
        for child in &mut self.children {
            child.shift_subtree(dx, dy);
        }
    }

    /// Like `shift_subtree`, but fixed-position subtrees do not move:
    /// their containing block is the viewport, not the ancestor.
    pub fn shift_subtree_except_fixed(&mut self, dx: f32, dy: f32) {
        self.shift_self(dx, dy);
        for child in &mut self.children {
            if child.position == Position::Fixed {
                continue;
            }
            child.shift_subtree_except_fixed(dx, dy);
        }
    }

    /// Union of this node's border box and all descendants' border
    /// boxes / overflow areas, as an absolute rect.
    pub fn subtree_union(&self) -> LayoutRect {
        let mut u = self.border_box();
        for child in &self.children {
            u = u.union(child.subtree_union());
        }
        for line in &self.lines {
            for frag in &line.fragments {
                u = u.union(frag.rect);
            }
        }
        // Overflow size extends the union past the border box.
        if self.overflow_size.width > self.box_model.content.width
            || self.overflow_size.height > self.box_model.content.height
        {
            let extra = LayoutRect::new(
                self.box_model.content.x,
                self.box_model.content.y,
                self.overflow_size.width,
                self.overflow_size.height,
            );
            u = u.union(extra);
        }
        u
    }
}

#[derive(Debug, Default)]
pub struct LayoutTree {
    pub root: Option<LayoutNode>,
    pub viewport: LayoutSize,
}

impl LayoutTree {
    pub fn find_by_node(&self, node: &NodeRef) -> Option<&LayoutNode> {
        self.root.as_ref()?.find_by_node(node)
    }

    /// Number of layout nodes in the tree (elements + text runs +
    /// anonymous boxes).
    pub fn element_count(&self) -> usize {
        fn count(n: &LayoutNode) -> usize {
            1 + n.children.iter().map(count).sum::<usize>()
        }
        self.root.as_ref().map(count).unwrap_or(0)
    }
}
