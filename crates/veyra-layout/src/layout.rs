//! Block layout, positioning, overflow, and the layout engine.
//!
//! Entry point: `layout_document(doc, styles, viewport, measurer)`.
//! Layout consumes a `StyleMap` once per pass and never recomputes
//! styles (the M2 style-compute baseline is 107.53 ms / 204 elements
//! / 800 rules — layout must not multiply that).
//!
//! Margin collapsing (M3 subset, documented): adjacent in-flow
//! siblings collapse (CSS 2.1 §8.3.1 sign rules — negative margins
//! are honoured, M205 A200-H28); parent/first-child and
//! parent/last-child collapse when no border/padding intervenes and
//! the parent is not a flow-root/flex container. Empty blocks and
//! self-collapsing margins are NOT implemented.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use veyra_css::{CssValue, LengthUnit};
use veyra_dom::Document;
use veyra_style::{ComputedStyle, PropertyId, StyleMap};

use crate::build::build_layout_tree_with_intrinsic;
use crate::flex::layout_flex;
use crate::grid::layout_grid;
use crate::geometry::{EdgeSizes, LayoutPoint, LayoutRect, LayoutSize};
use crate::inline::layout_inline;
use crate::lengths::{
    attr_size, border_width, form_control_intrinsic, resolve_font_size, resolve_font_weight,
    resolve_length, resolve_length_or_auto, style_keyword,
};
use crate::text::TextMeasurer;
use crate::tree::{Display, LayoutNode, LayoutTree, Overflow, Position};

/// Constraints for laying out one box: the containing block's content
/// width, and its content height when definite (None = auto, so
/// percentage heights resolve to auto).
#[derive(Debug, Clone, Copy)]
pub struct LayoutConstraints {
    pub available_width: f32,
    pub available_height: Option<f32>,
}

/// Per-pass layout context: viewport, text measurer, root font size.
pub struct LayoutContext<'a> {
    pub viewport: LayoutSize,
    pub measurer: &'a dyn TextMeasurer,
    pub root_font_size: f32,
    /// M275: clean-subtree reuse cache for this pass. `None`
    /// on the full-layout oracle path (`layout_document`).
    pub reuse: Option<&'a RefCell<crate::incremental::ReuseCache>>,
    /// M275: identity probe of `measurer` (reuse key input).
    pub measurer_id: u64,
}

/// Containing block for a box: its content rect (origin + size for
/// in-flow layout and percentage resolution of descendants) and the
/// padding box of the nearest positioned ancestor (or the viewport)
/// for absolutely-positioned descendants.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Cb {
    pub content: LayoutRect,
    pub positioned_padding: LayoutRect,
}

/// An out-of-flow child waiting to be positioned, with the static
/// position it would have had in flow (approximation, see M3 plan).
#[derive(Debug, Clone)]
pub(crate) struct AbsRecord {
    pub path: Vec<usize>,
    pub static_x: f32,
    pub static_y: f32,
}

/// Resolved box edges for a node (margins: vertical resolved,
/// horizontal auto flagged; the caller resolves horizontal auto
/// margins once the width is known).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Edges {
    pub padding: EdgeSizes,
    pub border: EdgeSizes,
    pub margin: EdgeSizes,
    pub margin_left_auto: bool,
    pub margin_right_auto: bool,
}

pub(crate) fn resolve_edges(
    node: &LayoutNode,
    ctx: &LayoutContext,
    cb_width: f32,
    font_size: f32,
) -> Edges {
    let style = &node.style;
    let vp = ctx.viewport;
    let pct = Some(cb_width);
    let root = ctx.root_font_size;
    let side = |prop: PropertyId| {
        style
            .get(prop)
            .and_then(|v| resolve_length(v, font_size, root, vp, pct))
            .unwrap_or(0.0)
            .max(0.0)
    };
    let padding = EdgeSizes {
        top: side(PropertyId::PaddingTop),
        right: side(PropertyId::PaddingRight),
        bottom: side(PropertyId::PaddingBottom),
        left: side(PropertyId::PaddingLeft),
    };
    let bw = border_width(style, font_size, root);
    let border = EdgeSizes::all(bw);
    // Vertical margins: auto → 0. Negative margins are honoured
    // (M205 A200-H28: overlap layouts depend on them); only
    // padding/border clamp at 0.
    let vmargin = |prop: PropertyId| match style.get(prop) {
        Some(CssValue::Keyword(k)) if k == "auto" => 0.0,
        Some(v) => resolve_length(v, font_size, root, vp, pct).unwrap_or(0.0),
        None => 0.0,
    };
    let (ml_auto, ml) = hmargin(style, PropertyId::MarginLeft, font_size, root, vp, pct);
    let (mr_auto, mr) = hmargin(style, PropertyId::MarginRight, font_size, root, vp, pct);
    Edges {
        padding,
        border,
        margin: EdgeSizes {
            top: vmargin(PropertyId::MarginTop),
            right: mr,
            bottom: vmargin(PropertyId::MarginBottom),
            left: ml,
        },
        margin_left_auto: ml_auto,
        margin_right_auto: mr_auto,
    }
}

fn hmargin(
    style: &ComputedStyle,
    prop: PropertyId,
    font_size: f32,
    root: f32,
    vp: LayoutSize,
    pct: Option<f32>,
) -> (bool, f32) {
    match style.get(prop) {
        Some(CssValue::Keyword(k)) if k == "auto" => (true, 0.0),
        Some(v) => (false, resolve_length(v, font_size, root, vp, pct).unwrap_or(0.0)),
        None => (false, 0.0),
    }
}

/// Mutable lookup of a layout node by index path from `node`.
pub(crate) fn node_at_path_mut<'a>(node: &'a mut LayoutNode, path: &[usize]) -> Option<&'a mut LayoutNode> {
    let mut cur = node;
    for &i in path {
        cur = cur.children.get_mut(i)?;
    }
    Some(cur)
}

fn overflow_from_style(style: &ComputedStyle, prop: PropertyId) -> Overflow {
    match style_keyword(style, prop) {
        Some("hidden") | Some("clip") => Overflow::Hidden,
        Some("scroll") => Overflow::Scroll,
        Some("auto") => Overflow::Auto,
        _ => Overflow::Visible,
    }
}

fn is_block_child(display: Display) -> bool {
    matches!(display, Display::Block | Display::FlowRoot | Display::Flex | Display::Grid)
}

/// Lay out one layout node (and its subtree). `constraints` describe
/// the containing block; `override_w`/`override_h` force content
/// sizes (flex items); `forced_xy` forces the content origin
/// (absolute positioning, atomics); `forced_y` forces only the
/// content y (block stacking).
#[allow(clippy::too_many_arguments)]
/// Phase bucket for a `layout_node` frame (M12 Fase A): mirrors
/// the children dispatch inside `layout_node` (flex / grid /
/// block children / inline). Kept as a separate function so the
/// guard at the top of `layout_node` does not duplicate the
/// dispatch conditions inline — the dispatch itself is untouched.
fn phase_for_node(node: &LayoutNode) -> crate::probe_stats::Phase {
    use crate::probe_stats::Phase;
    match node.display {
        Display::Flex | Display::InlineFlex => Phase::Flex,
        Display::Grid | Display::InlineGrid => Phase::Grid,
        _ if node.children.iter().any(|c| is_block_child(c.display)) => Phase::Block,
        _ if node.children.is_empty() => Phase::Block,
        _ => Phase::Inline,
    }
}

/// M275 wrapper: clean-subtree transplant around the full
/// layout algorithm (`layout_node_inner`). Reuse only inside
/// a pass a forced boundary already triggered — headless-lite
/// deferral (M273) is upstream of here and untouched.
#[allow(clippy::too_many_arguments)]
pub(crate) fn layout_node(
    node: &mut LayoutNode,
    ctx: &LayoutContext,
    cb: &Cb,
    constraints: &LayoutConstraints,
    parent_font_size: f32,
    parent_weight: u16,
    override_w: Option<f32>,
    override_h: Option<f32>,
    forced_xy: Option<LayoutPoint>,
    forced_y: Option<f32>,
) {
    let key = if let Some(cache) = ctx.reuse.filter(|_| {
        node.display != Display::None
            && node.text.is_none()
            && crate::incremental::eligible(node)
    }) {
        // Style content identity at entry: layout-time style
        // mutation (margin zeroing) is part of the key, so a
        // mutated entry can only hit an identically mutated
        // cached entry.
        let style_id = cache.borrow_mut().style_identity(&node.style);
        Some(crate::incremental::make_key(
            node.reuse_fp,
            crate::incremental::inputs_hash(
                cb.content.width,
                cb.content.height,
                cb.positioned_padding.width,
                cb.positioned_padding.height,
                constraints.available_width,
                constraints.available_height,
                parent_font_size,
                parent_weight,
                override_w,
                override_h,
                forced_xy.is_some(),
                forced_y.is_some(),
                ctx.viewport.width,
                ctx.viewport.height,
                ctx.root_font_size,
                style_id,
                ctx.measurer_id,
            ),
        ))
    } else {
        None
    };
    if let (Some(key), Some(cache)) = (key, ctx.reuse) {
        if let Some(transplant) = cache.borrow_mut().take(
            key,
            (cb.content.x, cb.content.y),
            forced_xy.map(|p| (p.x, p.y)),
            forced_y,
        ) {
            *node = transplant;
            return;
        }
        cache.borrow_mut().note_miss();
    }
    layout_node_inner(
        node,
        ctx,
        cb,
        constraints,
        parent_font_size,
        parent_weight,
        override_w,
        override_h,
        forced_xy,
        forced_y,
    );
    if let (Some(key), Some(cache)) = (key, ctx.reuse) {
        // Store the pre-relative-shift, pre-anchor subtree;
        // final passes apply exactly once on a transplant,
        // exactly as on this fresh layout.
        cache.borrow_mut().store(
            key,
            node,
            (cb.content.x, cb.content.y),
            forced_xy.map(|p| (p.x, p.y)),
            forced_y,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn layout_node_inner(
    node: &mut LayoutNode,
    ctx: &LayoutContext,
    cb: &Cb,
    constraints: &LayoutConstraints,
    parent_font_size: f32,
    parent_weight: u16,
    override_w: Option<f32>,
    override_h: Option<f32>,
    forced_xy: Option<LayoutPoint>,
    forced_y: Option<f32>,
) {
    if node.display == Display::None {
        return;
    }
    // Text leaves are positioned by the inline layout.
    if node.text.is_some() {
        return;
    }
    // M12 Fase A: one phase guard per `layout_node` frame, keyed
    // by the formatting context this node lays out (mirrors the
    // children dispatch below). Nested child phases are subtracted
    // by the timer stack, so the recorded time is this node's own
    // formatting work — its box resolution plus the dispatch loop
    // overhead, exclusive of the children's phases. (A block
    // container with inline children counts as Inline: its own
    // box work is attributed to the inline context it lays out.)
    let _phase = crate::probe_stats::PhaseTimer::new(phase_for_node(node));
    let font_size = resolve_font_size(&node.style, parent_font_size, ctx.root_font_size);
    let weight = resolve_font_weight(&node.style, parent_weight);
    let avail_w = constraints.available_width;
    let avail_h = constraints.available_height;
    let edges = resolve_edges(node, ctx, cb.content.width, font_size);
    node.box_model.padding = edges.padding;
    node.box_model.border = edges.border;
    node.box_model.margin.top = edges.margin.top;
    node.box_model.margin.bottom = edges.margin.bottom;
    node.box_model.margin.left = edges.margin.left;
    node.box_model.margin.right = edges.margin.right;
    let pad_border_h = edges.padding.horizontal() + edges.border.horizontal();
    let pad_border_v = edges.padding.vertical() + edges.border.vertical();
    let border_box_sizing = style_keyword(&node.style, PropertyId::BoxSizing) == Some("border-box");

    // ---- width ----
    let shrink_to_fit = matches!(
        node.display,
        Display::InlineBlock | Display::InlineFlex | Display::InlineGrid
    ) || matches!(node.position, Position::Absolute | Position::Fixed);
    let width_bb: f32 = {
        let definite = match override_w {
            Some(w) => Some(w + pad_border_h),
            None => resolve_length_or_auto(
                &node.style,
                PropertyId::Width,
                font_size,
                ctx.root_font_size,
                ctx.viewport,
                Some(cb.content.width),
            )
            .map(|w| if border_box_sizing { w } else { w + pad_border_h }),
        };
        // M205 (A200-H27): min/max-width clamp EVERY width —
        // definite, fill and shrink-to-fit alike. Before, an auto
        // width ignored them, so `max-width:600px; margin:auto`
        // (the standard centred column) filled the whole CB.
        let min_bb = resolve_length_or_auto(
            &node.style,
            PropertyId::MinWidth,
            font_size,
            ctx.root_font_size,
            ctx.viewport,
            Some(cb.content.width),
        )
        .map(|m| if border_box_sizing { m } else { m + pad_border_h })
        .unwrap_or(0.0)
        .max(0.0);
        let max_bb = resolve_length_or_auto(
            &node.style,
            PropertyId::MaxWidth,
            font_size,
            ctx.root_font_size,
            ctx.viewport,
            Some(cb.content.width),
        )
        .map(|m| if border_box_sizing { m } else { m + pad_border_h });
        let clamp_w = |w: f32| {
            let mut w = w.max(min_bb);
            if let Some(max) = max_bb {
                // min wins over max when they conflict (CSS 2.1
                // §10.4: max is raised to min).
                w = w.min(max.max(min_bb));
            }
            w.max(pad_border_h)
        };
        match definite {
            Some(w) => clamp_w(w),
            None => {
                let raw = if shrink_to_fit {
                    let (min_c, max_c) =
                        crate::lengths::preferred_widths(node, ctx.measurer, parent_font_size, ctx.root_font_size);
                    let avail_bb = (avail_w - edges.margin.left - edges.margin.right).max(0.0);
                    // Shrink-to-fit: min(max(min-content, available),
                    // max-content). May exceed the available width
                    // when min-content does (the box overflows).
                    min_c.max(avail_bb).min(max_c).max(pad_border_h)
                } else {
                    // Fill available width.
                    (avail_w - edges.margin.left - edges.margin.right).max(pad_border_h)
                };
                clamp_w(raw)
            }
        }
    };
    let content_width = (width_bb - pad_border_h).max(0.0);
    // ---- horizontal auto margins ----
    // Width auto + block fill: auto margins are 0 and the width
    // fills. Definite width (or shrink-to-fit): auto margins absorb
    // the leftover — both auto splits it, one auto takes it all.
    // M205 (A200-H27): a fill width clamped by max-width no
    // longer fills — auto margins then absorb the leftover
    // (`max-width + margin: 0 auto` centres). A min-width clamp
    // that widens past the CB leaves no leftover; the auto-margin
    // code below already floors that at 0.
    let width_is_fill = override_w.is_none()
        && !shrink_to_fit
        && resolve_length_or_auto(
            &node.style,
            PropertyId::Width,
            font_size,
            ctx.root_font_size,
            ctx.viewport,
            Some(cb.content.width),
        )
        .is_none()
        && width_bb + edges.margin.left + edges.margin.right >= avail_w - 0.01;
    let mut ml = edges.margin.left;
    let mut mr = edges.margin.right;
    {
        let used = width_bb + ml + mr;
        let leftover = avail_w - used;
        if edges.margin_left_auto && edges.margin_right_auto {
            if width_is_fill {
                ml = 0.0;
                mr = 0.0;
            } else {
                ml = leftover.max(0.0) / 2.0;
                mr = leftover.max(0.0) / 2.0;
            }
        } else if edges.margin_left_auto {
            ml = if width_is_fill { 0.0 } else { leftover.max(0.0) };
        } else if edges.margin_right_auto {
            mr = if width_is_fill { 0.0 } else { leftover.max(0.0) };
        }
        // Over-constrained with no auto margins: margin-right is
        // ignored (LTR) — the box may overflow; that is per spec.
    }
    node.box_model.margin.left = ml;
    node.box_model.margin.right = mr;
    let content_x = forced_xy.map(|p| p.x).unwrap_or(
        cb.content.x + ml + edges.border.left + edges.padding.left,
    );
    let content_y = forced_xy
        .map(|p| p.y)
        .or(forced_y)
        .unwrap_or(cb.content.y);
    node.box_model.content = LayoutRect::new(content_x, content_y, content_width, 0.0);

    // ---- height (definite part) ----
    let definite_h: Option<f32> = match override_h {
        Some(h) => Some(h.max(0.0)),
        None => resolve_length_or_auto(
            &node.style,
            PropertyId::Height,
            font_size,
            ctx.root_font_size,
            ctx.viewport,
            avail_h,
        )
        .map(|h| {
            let bb = if border_box_sizing { h } else { h + pad_border_v };
            let min_bb = resolve_length_or_auto(
                &node.style,
                PropertyId::MinHeight,
                font_size,
                ctx.root_font_size,
                ctx.viewport,
                avail_h,
            )
            .map(|m| if border_box_sizing { m } else { m + pad_border_v })
            .unwrap_or(0.0)
            .max(0.0);
            let max_bb = resolve_length_or_auto(
                &node.style,
                PropertyId::MaxHeight,
                font_size,
                ctx.root_font_size,
                ctx.viewport,
                avail_h,
            )
            .map(|m| if border_box_sizing { m } else { m + pad_border_v });
            let mut v = bb.max(min_bb);
            if let Some(max) = max_bb {
                v = v.min(max);
            }
            (v - pad_border_v).max(0.0)
        }),
    };
    if let Some(h) = definite_h {
        node.box_model.content.height = h;
    }

    // Containing block for children; positioned CB for abs descendants.
    let padding_box = node.box_model.padding_box();
    let child_cb = Cb {
        content: node.box_model.content,
        positioned_padding: if node.position != Position::Static {
            padding_box
        } else {
            cb.positioned_padding
        },
    };
    let child_constraints = LayoutConstraints {
        available_width: content_width,
        available_height: definite_h,
    };

    // ---- children ----
    let (content_height, mut abs) = if is_frameset(node) {
        layout_frameset_children(node, ctx, &child_cb, font_size, weight, content_width, definite_h)
    } else if matches!(node.display, Display::Flex | Display::InlineFlex) {
        let row = matches!(
            style_keyword(&node.style, PropertyId::FlexDirection).unwrap_or("row"),
            "row" | "row-reverse"
        );
        let (main_size, cross_size) = if row {
            (Some(content_width), definite_h)
        } else {
            (definite_h, Some(content_width))
        };
        layout_flex(node, ctx, &child_cb, font_size, weight, main_size, cross_size)
    } else if matches!(node.display, Display::Grid | Display::InlineGrid) {
        layout_grid(node, ctx, &child_cb, font_size, weight, content_width, definite_h)
    } else if node.children.iter().any(|c| is_block_child(c.display)) {
        layout_block_children(node, ctx, &child_cb, &child_constraints, font_size, weight, definite_h)
    } else if node.children.is_empty() {
        (0.0, Vec::new())
    } else {
        layout_inline(node, ctx, &child_cb, font_size, weight)
    };
    // Inline containers without line boxes get their baseline from
    // the first line (set by layout_inline); block containers take
    // the first in-flow child's baseline.
    if node.baseline == 0.0 {
        for child in &node.children {
            if child.baseline > 0.0 {
                node.baseline = child.baseline;
                break;
            }
        }
    }
    let final_height = match definite_h {
        Some(h) => h,
        // Auto height for a replaced <img> with a decoded image and
        // no children: the height attribute wins, else the intrinsic
        // height scaled to the used content width (a CSS-constrained
        // width keeps the aspect ratio); otherwise the content
        // height (0 for an empty box). See `preferred_widths` for
        // the width side of the same rule. M55 adds the form-control
        // side of the same rule (see `intrinsic_replaced_height`).
        None => intrinsic_replaced_height(node, content_width, content_height, font_size, ctx.measurer),
    };
    // M205 (A200-H27): min/max-height clamp an auto height too
    // (definite heights were already clamped above; flex/grid
    // override heights keep their formatting-context sizing).
    // Children were laid out against an indefinite height, so a
    // max-height clamp makes content overflow the box, as in
    // browsers; a min-height clamp just grows the box.
    let final_height = if definite_h.is_none() && override_h.is_none() {
        let min_bb = resolve_length_or_auto(
            &node.style,
            PropertyId::MinHeight,
            font_size,
            ctx.root_font_size,
            ctx.viewport,
            avail_h,
        )
        .map(|m| if border_box_sizing { m } else { m + pad_border_v })
        .unwrap_or(0.0)
        .max(0.0);
        let max_bb = resolve_length_or_auto(
            &node.style,
            PropertyId::MaxHeight,
            font_size,
            ctx.root_font_size,
            ctx.viewport,
            avail_h,
        )
        .map(|m| if border_box_sizing { m } else { m + pad_border_v });
        let mut bb = (final_height + pad_border_v).max(min_bb);
        if let Some(max) = max_bb {
            bb = bb.min(max.max(min_bb));
        }
        (bb - pad_border_v).max(0.0)
    } else {
        final_height
    };
    node.box_model.content.height = final_height;

    // ---- out-of-flow children ----
    if !abs.is_empty() {
        // M205 (A200-H30): child_cb was built before the final
        // height was known, so its positioned padding box carried
        // height 0 for an auto-height positioned ancestor —
        // `bottom: 0` and percentage offsets resolved against a
        // stale CB. Rebuild it from the finished box.
        let abs_cb = Cb {
            content: node.box_model.content,
            positioned_padding: if node.position != Position::Static {
                node.box_model.padding_box()
            } else {
                child_cb.positioned_padding
            },
        };
        layout_abs_list(node, ctx, &abs_cb, &mut abs, font_size, weight);
    }

    // ---- overflow ----
    compute_overflow(node);

    // ---- relative positioning: record the offset; it is applied
    // in a final pass (see `apply_relative_shifts`) so that the
    // in-flow position still drives sibling layout and fixed
    // descendants do not move with the ancestor. ----
    if node.position == Position::Relative {
        node.relative_offset = relative_offset(node, ctx, cb, font_size);
    }
}

/// Resolve `top`/`left` offsets for `position: relative` (top wins
/// over bottom, left wins over right in LTR).
fn relative_offset(
    node: &LayoutNode,
    ctx: &LayoutContext,
    cb: &Cb,
    font_size: f32,
) -> LayoutPoint {
    let top = resolve_length_or_auto(
        &node.style,
        PropertyId::Top,
        font_size,
        ctx.root_font_size,
        ctx.viewport,
        Some(cb.content.height),
    );
    let bottom = resolve_length_or_auto(
        &node.style,
        PropertyId::Bottom,
        font_size,
        ctx.root_font_size,
        ctx.viewport,
        Some(cb.content.height),
    );
    let left = resolve_length_or_auto(
        &node.style,
        PropertyId::Left,
        font_size,
        ctx.root_font_size,
        ctx.viewport,
        Some(cb.content.width),
    );
    let right = resolve_length_or_auto(
        &node.style,
        PropertyId::Right,
        font_size,
        ctx.root_font_size,
        ctx.viewport,
        Some(cb.content.width),
    );
    let dy = top.or_else(|| bottom.map(|b| -b)).unwrap_or(0.0);
    let dx = left.or_else(|| right.map(|r| -r)).unwrap_or(0.0);
    LayoutPoint::new(dx, dy)
}

/// Apply stored `position: relative` offsets top-down, after the
/// whole tree is laid out: a relative shift must not move the
/// in-flow position siblings were laid out against, and must not
/// move fixed-position descendants (viewport containing block).
pub(crate) fn apply_relative_shifts(node: &mut LayoutNode) {
    let (dx, dy) = (node.relative_offset.x, node.relative_offset.y);
    if dx != 0.0 || dy != 0.0 {
        node.shift_subtree_except_fixed(dx, dy);
    }
    for child in &mut node.children {
        apply_relative_shifts(child);
    }
}

/// CSS 2.1 §8.3.1 margin collapsing sign rules (M205 A200-H28):
/// both non-negative → the larger; both negative → the more
/// negative; mixed signs → the sum.
pub(crate) fn collapse_margins(a: f32, b: f32) -> f32 {
    if a >= 0.0 && b >= 0.0 {
        a.max(b)
    } else if a < 0.0 && b < 0.0 {
        a.min(b)
    } else {
        a + b
    }
}

/// Stack in-flow block children top→bottom with margin collapsing.
/// Returns (content height, out-of-flow records).
#[allow(clippy::too_many_arguments)]
/// M182: is this box a `<frameset>` element?
fn is_frameset(node: &LayoutNode) -> bool {
    node.node
        .as_ref()
        .map(|n| n.borrow().tag_eq_ignore_case("frameset"))
        .unwrap_or(false)
}

/// One frameset dimension: px, percent of the total, or a
/// relative (`*`) share.
#[derive(Debug, Clone, Copy)]
enum FrameDim {
    Px(f32),
    Percent(f32),
    Relative(f32),
}

/// Parse a `cols`/`rows` dimension list (M182, WHATWG "list of
/// dimensions"): comma-separated `N` (px), `N%`, `*` / `N*`.
/// Invalid entries become a relative share of 1.
fn parse_frame_dims(spec: Option<&str>) -> Vec<FrameDim> {
    let Some(spec) = spec else {
        return vec![FrameDim::Relative(1.0)];
    };
    let dims: Vec<FrameDim> = spec
        .split(',')
        .map(|part| {
            let part = part.trim();
            if let Some(num) = part.strip_suffix('%') {
                num.trim()
                    .parse::<f32>()
                    .map(|n| FrameDim::Percent(n.max(0.0)))
                    .unwrap_or(FrameDim::Relative(1.0))
            } else if let Some(num) = part.strip_suffix('*') {
                let n = if num.trim().is_empty() {
                    1.0
                } else {
                    num.trim().parse::<f32>().unwrap_or(1.0)
                };
                FrameDim::Relative(n.max(0.0))
            } else {
                part.parse::<f32>()
                    .map(|n| FrameDim::Px(n.max(0.0)))
                    .unwrap_or(FrameDim::Relative(1.0))
            }
        })
        .collect();
    if dims.is_empty() {
        vec![FrameDim::Relative(1.0)]
    } else {
        dims
    }
}

/// Allocate `total` across dimensions (M182): px and percent
/// first, the remainder to relative shares; with no relative
/// share the fixed sizes scale to fill (or shrink to fit).
fn allocate_frame_dims(dims: &[FrameDim], total: f32) -> Vec<f32> {
    let total = total.max(0.0);
    let mut sizes: Vec<f32> = dims
        .iter()
        .map(|d| match d {
            FrameDim::Px(n) => *n,
            FrameDim::Percent(n) => total * n / 100.0,
            FrameDim::Relative(_) => 0.0,
        })
        .collect();
    let fixed: f32 = sizes.iter().sum();
    let rel_total: f32 = dims
        .iter()
        .map(|d| match d {
            FrameDim::Relative(n) => *n,
            _ => 0.0,
        })
        .sum();
    if rel_total > 0.0 {
        let remaining = (total - fixed).max(0.0);
        for (dim, size) in dims.iter().zip(sizes.iter_mut()) {
            if let FrameDim::Relative(n) = dim {
                *size = remaining * n / rel_total;
            }
        }
        if fixed > total && fixed > 0.0 {
            // Over-constrained: shrink the fixed sizes to fit.
            let scale = total / fixed;
            for (dim, size) in dims.iter().zip(sizes.iter_mut()) {
                if !matches!(dim, FrameDim::Relative(_)) {
                    *size *= scale;
                }
            }
        }
    } else if fixed > 0.0 && (fixed - total).abs() > f32::EPSILON {
        let scale = total / fixed;
        for size in sizes.iter_mut() {
            *size *= scale;
        }
    }
    sizes
}

/// Frameset layout (M182): element children fill the
/// cols x rows grid row-major, each forced to its cell box.
/// Height: definite height, else the viewport remainder for a
/// top-level frameset (nested framesets get a definite height
/// from their parent cell). Child content paint is the M179
/// frame-paint deviation (not painted into the box).
fn layout_frameset_children(
    node: &mut LayoutNode,
    ctx: &LayoutContext,
    cb: &Cb,
    font_size: f32,
    weight: u16,
    content_width: f32,
    definite_h: Option<f32>,
) -> (f32, Vec<AbsRecord>) {
    let (cols_spec, rows_spec) = match &node.node {
        Some(dom) => {
            let b = dom.borrow();
            (
                b.get_attribute("cols").map(|s| s.to_string()),
                b.get_attribute("rows").map(|s| s.to_string()),
            )
        }
        None => (None, None),
    };
    let height = definite_h
        .unwrap_or_else(|| (ctx.viewport.height - cb.content.y).max(0.0));
    let col_sizes = allocate_frame_dims(&parse_frame_dims(cols_spec.as_deref()), content_width);
    let row_sizes = allocate_frame_dims(&parse_frame_dims(rows_spec.as_deref()), height);
    let ncols = col_sizes.len().max(1);
    let mut cell = 0usize;
    for child in node.children.iter_mut() {
        if child.text.is_some() || child.display == Display::None {
            continue;
        }
        let col = cell % ncols;
        let row = cell / ncols;
        cell += 1;
        if row >= row_sizes.len() {
            // More children than cells: zero-size box at origin
            // of the grid (spec drops them from view).
            layout_node(
                child,
                ctx,
                cb,
                &LayoutConstraints {
                    available_width: 0.0,
                    available_height: Some(0.0),
                },
                font_size,
                weight,
                Some(0.0),
                Some(0.0),
                Some(LayoutPoint::new(cb.content.x, cb.content.y)),
                None,
            );
            continue;
        }
        let x = cb.content.x + col_sizes[..col].iter().sum::<f32>();
        let y = cb.content.y + row_sizes[..row].iter().sum::<f32>();
        let w = col_sizes[col];
        let h = row_sizes[row];
        layout_node(
            child,
            ctx,
            cb,
            &LayoutConstraints {
                available_width: w,
                available_height: Some(h),
            },
            font_size,
            weight,
            Some(w),
            Some(h),
            Some(LayoutPoint::new(x, y)),
            None,
        );
    }
    (height, Vec::new())
}

fn layout_block_children(
    node: &mut LayoutNode,
    ctx: &LayoutContext,
    cb: &Cb,
    constraints: &LayoutConstraints,
    font_size: f32,
    weight: u16,
    definite_h: Option<f32>,
) -> (f32, Vec<AbsRecord>) {
    let content_x = node.box_model.content.x;
    let content_y = node.box_model.content.y;
    let content_w = node.box_model.content.width;
    let mut abs: Vec<AbsRecord> = Vec::new();

    // In-flow block children (indices).
    let inflow: Vec<usize> = node
        .children
        .iter()
        .enumerate()
        .filter(|(_, c)| {
            !matches!(c.position, Position::Absolute | Position::Fixed) && is_block_child(c.display)
        })
        .map(|(i, _)| i)
        .collect();
    // Out-of-flow children are recorded in document order below,
    // with the static position (cursor) at their point in the flow.
    let mut cursor = content_y;

    // Parent/first-child + parent/last-child margin collapsing (M3
    // subset): no border/padding on the collapsing side, parent is
    // not a new BFC. The child's margin is transferred to the parent
    // by zeroing it in the child's (owned, cloned) style.
    let no_top_barrier = node.box_model.border.top == 0.0 && node.box_model.padding.top == 0.0;
    let no_bottom_barrier = node.box_model.border.bottom == 0.0 && node.box_model.padding.bottom == 0.0;
    let mut first_collapsed = false;
    let mut last_collapsed = false;
    if !node.creates_bfc {
        if let Some(&first) = inflow.first() {
            if no_top_barrier {
                let m = collapsed_top_margin(&node.children[first], ctx, content_w, font_size);
                if m != 0.0 {
                    node.box_model.margin.top = collapse_margins(node.box_model.margin.top, m);
                    set_style_length(&mut node.children[first], PropertyId::MarginTop, 0.0);
                    first_collapsed = true;
                }
            }
        }
        if let Some(&last) = inflow.last() {
            if no_bottom_barrier {
                let m = collapsed_bottom_margin(&node.children[last], ctx, content_w, font_size);
                if m != 0.0 {
                    node.box_model.margin.bottom = collapse_margins(node.box_model.margin.bottom, m);
                    set_style_length(&mut node.children[last], PropertyId::MarginBottom, 0.0);
                    last_collapsed = true;
                }
            }
        }
    }

    let mut prev_border_bottom: Option<f32> = None;
    let mut prev_margin_bottom = 0.0f32;
    let mut last_border_bottom = content_y;
    let mut last_margin_bottom = 0.0f32;
    let mut inflow_pos = 0usize;
    for i in 0..node.children.len() {
        let is_abs = matches!(
            node.children[i].position,
            Position::Absolute | Position::Fixed
        );
        if is_abs {
            abs.push(AbsRecord { path: vec![i], static_x: content_x, static_y: cursor });
            continue;
        }
        if !is_block_child(node.children[i].display) {
            continue;
        }
        let pos = inflow_pos;
        inflow_pos += 1;
        let child_font = resolve_font_size(&node.children[i].style, font_size, ctx.root_font_size);
        let edges = resolve_edges(&node.children[i], ctx, content_w, child_font);
        // The gap above the child is its collapsed top margin (its
        // own margin, collapsed through its first-child chain) —
        // except for the first child when the margin collapsed into
        // this parent instead (gap 0, the margin lives on the parent).
        let margin_top = if pos == 0 && first_collapsed {
            0.0
        } else {
            collapsed_top_margin(&node.children[i], ctx, content_w, font_size)
        };
        let border_top = match prev_border_bottom {
            None => cursor + margin_top,
            Some(prev_bottom) => prev_bottom + collapse_margins(prev_margin_bottom, margin_top),
        };
        let child_content_y = border_top + edges.border.top + edges.padding.top;
        let mut child = std::mem::replace(
            &mut node.children[i],
            LayoutNode::new(None, Display::Inline, Rc::new(ComputedStyle::default())),
        );
        layout_node(
            &mut child,
            ctx,
            cb,
            constraints,
            font_size,
            weight,
            None,
            None,
            None,
            Some(child_content_y),
        );
        prev_border_bottom = Some(child.border_box().bottom());
        prev_margin_bottom = child.box_model.margin.bottom;
        last_border_bottom = child.border_box().bottom();
        last_margin_bottom = if pos + 1 == inflow.len() && last_collapsed {
            0.0
        } else {
            child.box_model.margin.bottom
        };
        node.children[i] = child;
        cursor = last_border_bottom;
    }
    let _ = definite_h;
    let height = if inflow.is_empty() {
        0.0
    } else {
        (last_border_bottom + last_margin_bottom - content_y).max(0.0)
    };
    (height, abs)
}

fn margin_top_of(node: &LayoutNode, ctx: &LayoutContext, cb_width: f32, font_size: f32) -> f32 {
    match node.style.get(PropertyId::MarginTop) {
        Some(CssValue::Keyword(k)) if k == "auto" => 0.0,
        Some(v) => resolve_length(v, font_size, ctx.root_font_size, ctx.viewport, Some(cb_width))
            .unwrap_or(0.0),
        None => 0.0,
    }
}

fn margin_bottom_of(node: &LayoutNode, ctx: &LayoutContext, cb_width: f32, font_size: f32) -> f32 {
    match node.style.get(PropertyId::MarginBottom) {
        Some(CssValue::Keyword(k)) if k == "auto" => 0.0,
        Some(v) => resolve_length(v, font_size, ctx.root_font_size, ctx.viewport, Some(cb_width))
            .unwrap_or(0.0),
        None => 0.0,
    }
}

/// The top margin that collapses OUT of `node` upward: the max of
/// the node's own top margin and, while there is no border/padding
/// barrier and the node is not a new BFC, the first in-flow block
/// child's collapsed top margin. This is what the parent must use
/// when positioning the node, and what collapses into the parent.
/// Percentage margins resolve against `cb_width` (an approximation
/// for deep chains, where each level's containing block differs).
fn collapsed_top_margin(
    node: &LayoutNode,
    ctx: &LayoutContext,
    cb_width: f32,
    parent_font_size: f32,
) -> f32 {
    // M12 Fase A: margin collapsing is its own phase (nested
    // calls are subtracted by the timer stack).
    let _t = crate::probe_stats::PhaseTimer::new(crate::probe_stats::Phase::Margin);
    // M14: resolve (values) vs walk (find + recursion + max).
    // The resolve timer is dropped explicitly before the walk
    // starts; early returns drop it on the way out.
    let _r = crate::probe_stats::PhaseTimer::new(crate::probe_stats::Phase::MarginResolve);
    let font_size = resolve_font_size(&node.style, parent_font_size, ctx.root_font_size);
    let own = margin_top_of(node, ctx, cb_width, font_size);
    if node.creates_bfc {
        return own;
    }
    let edges = resolve_edges(node, ctx, cb_width, font_size);
    if edges.border.top > 0.0 || edges.padding.top > 0.0 {
        return own;
    }
    drop(_r);
    let _w = crate::probe_stats::PhaseTimer::new(crate::probe_stats::Phase::MarginWalk);
    let Some(first) = node.children.iter().find(|c| {
        is_block_child(c.display) && !matches!(c.position, Position::Absolute | Position::Fixed)
    }) else {
        return own;
    };
    collapse_margins(own, collapsed_top_margin(first, ctx, cb_width, font_size))
}

/// Symmetric to `collapsed_top_margin` for the bottom margin.
fn collapsed_bottom_margin(
    node: &LayoutNode,
    ctx: &LayoutContext,
    cb_width: f32,
    parent_font_size: f32,
) -> f32 {
    // M12 Fase A: see `collapsed_top_margin`.
    let _t = crate::probe_stats::PhaseTimer::new(crate::probe_stats::Phase::Margin);
    // M14: resolve (values) vs walk (find + recursion + max).
    let _r = crate::probe_stats::PhaseTimer::new(crate::probe_stats::Phase::MarginResolve);
    let font_size = resolve_font_size(&node.style, parent_font_size, ctx.root_font_size);
    let own = margin_bottom_of(node, ctx, cb_width, font_size);
    if node.creates_bfc {
        return own;
    }
    let edges = resolve_edges(node, ctx, cb_width, font_size);
    if edges.border.bottom > 0.0 || edges.padding.bottom > 0.0 {
        return own;
    }
    drop(_r);
    let _w = crate::probe_stats::PhaseTimer::new(crate::probe_stats::Phase::MarginWalk);
    let Some(last) = node.children.iter().rev().find(|c| {
        is_block_child(c.display) && !matches!(c.position, Position::Absolute | Position::Fixed)
    }) else {
        return own;
    };
    collapse_margins(own, collapsed_bottom_margin(last, ctx, cb_width, font_size))
}

/// Zero a margin in a layout node's owned (cloned) style. Used for
/// margin collapsing — the StyleMap is never touched.
///
/// The style is shared via `Rc` (M11), so the write is
/// copy-on-write: `Rc::make_mut` detaches this node's style from
/// the shared one on first write (one deep clone per mutated node,
/// at most), and later writes on the same node are in place. The
/// detached copy is private to the node, exactly as the old
/// per-node owned clone was — other nodes sharing the original
/// `Rc` (siblings, anonymous boxes, text leaves) never see it.
fn set_style_length(node: &mut LayoutNode, prop: PropertyId, value: f32) {
    std::rc::Rc::make_mut(&mut node.style)
        .values
        .insert(prop, Rc::new(CssValue::Length(value as f64, LengthUnit::Px)));
}

/// Lay out out-of-flow (absolute/fixed) children recorded during the
/// in-flow pass.
fn layout_abs_list(
    node: &mut LayoutNode,
    ctx: &LayoutContext,
    cb: &Cb,
    abs: &mut Vec<AbsRecord>,
    parent_font_size: f32,
    parent_weight: u16,
) {
    for record in abs.iter() {
        let Some(target) = node_at_path_mut(node, &record.path) else {
            continue;
        };
        let is_fixed = target.position == Position::Fixed;
        let positioned = if is_fixed {
            LayoutRect::new(0.0, 0.0, ctx.viewport.width, ctx.viewport.height)
        } else {
            cb.positioned_padding
        };
        let font_size = resolve_font_size(&target.style, parent_font_size, ctx.root_font_size);
        let weight = resolve_font_weight(&target.style, parent_weight);
        let edges = resolve_edges(target, ctx, positioned.width, font_size);
        let pad_border_h = edges.padding.horizontal() + edges.border.horizontal();
        let pad_border_v = edges.padding.vertical() + edges.border.vertical();
        let top = resolve_length_or_auto(&target.style, PropertyId::Top, font_size, ctx.root_font_size, ctx.viewport, Some(positioned.height));
        let bottom = resolve_length_or_auto(&target.style, PropertyId::Bottom, font_size, ctx.root_font_size, ctx.viewport, Some(positioned.height));
        let left = resolve_length_or_auto(&target.style, PropertyId::Left, font_size, ctx.root_font_size, ctx.viewport, Some(positioned.width));
        let right = resolve_length_or_auto(&target.style, PropertyId::Right, font_size, ctx.root_font_size, ctx.viewport, Some(positioned.width));
        let border_box_sizing = style_keyword(&target.style, PropertyId::BoxSizing) == Some("border-box");

        // Width: definite, stretched (left+right), or shrink-to-fit.
        let (content_w, margin_left) = {
            let definite = resolve_length_or_auto(&target.style, PropertyId::Width, font_size, ctx.root_font_size, ctx.viewport, Some(positioned.width))
                .map(|w| if border_box_sizing { w - pad_border_h } else { w });
            let ml = if edges.margin_left_auto { 0.0 } else { edges.margin.left };
            let mr = if edges.margin_right_auto { 0.0 } else { edges.margin.right };
            let w = match definite {
                Some(w) => w.max(0.0),
                None => {
                    if let (Some(l), Some(r)) = (left, right) {
                        (positioned.width - l - r - ml - mr - pad_border_h).max(0.0)
                    } else {
                        let (min_c, max_c) = crate::lengths::preferred_widths(target, ctx.measurer, parent_font_size, ctx.root_font_size);
                        let avail_bb = (positioned.width - ml - mr).max(0.0);
                        (min_c.max(avail_bb).min(max_c) - pad_border_h).max(0.0)
                    }
                }
            };
            // Min/max clamp.
            let min_w = resolve_length_or_auto(&target.style, PropertyId::MinWidth, font_size, ctx.root_font_size, ctx.viewport, Some(positioned.width))
                .map(|m| if border_box_sizing { m - pad_border_h } else { m })
                .unwrap_or(0.0)
                .max(0.0);
            let max_w = resolve_length_or_auto(&target.style, PropertyId::MaxWidth, font_size, ctx.root_font_size, ctx.viewport, Some(positioned.width))
                .map(|m| if border_box_sizing { m - pad_border_h } else { m });
            let mut w = w.max(min_w);
            if let Some(max) = max_w {
                w = w.min(max);
            }
            // M222: CSS2.1 abs auto margins — left+right+width
            // definite: auto margins absorb the slack (both auto
            // split equally: the dialog centering case).
            let w = w.max(0.0);
            let ml = if let (Some(l), Some(r)) = (left, right) {
                let slack = positioned.width - l - r - (w + pad_border_h);
                match (edges.margin_left_auto, edges.margin_right_auto) {
                    (true, true) => slack / 2.0,
                    (true, false) => slack - mr,
                    _ => ml,
                }
            } else {
                ml
            };
            (w, ml)
        };
        // Height: definite, stretched (top+bottom), or auto.
        let content_h: Option<f32> = {
            let definite = resolve_length_or_auto(&target.style, PropertyId::Height, font_size, ctx.root_font_size, ctx.viewport, Some(positioned.height))
                .map(|h| if border_box_sizing { h - pad_border_v } else { h });
            match definite {
                Some(h) => Some(h.max(0.0)),
                None => {
                    if let (Some(t), Some(b)) = (top, bottom) {
                        let mt = edges.margin.top;
                        let mb = edges.margin.bottom;
                        Some((positioned.height - t - b - mt - mb - pad_border_v).max(0.0))
                    } else {
                        None
                    }
                }
            }
        };
        // Position: left wins over right, top wins over bottom (LTR).
        let width_bb = content_w + pad_border_h;
        let margin_box_x = match (left, right) {
            (Some(l), _) => positioned.x + l,
            (None, Some(r)) => positioned.right() - r - width_bb - edges.margin.right,
            (None, None) => {
                // Static position (approximation: the recorded static
                // origin is already a content origin).
                record.static_x - margin_left - edges.border.left - edges.padding.left
            }
        };
        // M205 (A200-H30): bottom-anchored with height:auto — the
        // height is only known after layout, so lay out at a
        // provisional origin (h_bb = 0 below) and shift the
        // finished subtree up by its real border-box height.
        // Before, the box's TOP sat on the CB bottom edge and the
        // content hung below it.
        let bottom_auto_h = top.is_none() && bottom.is_some() && content_h.is_none();
        let margin_box_y = match (top, bottom) {
            (Some(t), _) => positioned.y + t,
            (None, Some(b)) => {
                let h_bb = content_h.map(|h| h + pad_border_v).unwrap_or(0.0);
                positioned.bottom() - b - h_bb - edges.margin.bottom
            }
            (None, None) => record.static_y - edges.margin.top - edges.border.top - edges.padding.top,
        };
        let content_x = margin_box_x + margin_left + edges.border.left + edges.padding.left;
        let content_y = margin_box_y + edges.margin.top + edges.border.top + edges.padding.top;
        // Absolutely-positioned auto margins resolve to 0 (unlike
        // flex items, where they absorb free space): zero them in
        // the node's owned style so layout_node does not centre.
        if edges.margin_left_auto {
            set_style_length(target, PropertyId::MarginLeft, 0.0);
        }
        if edges.margin_right_auto {
            set_style_length(target, PropertyId::MarginRight, 0.0);
        }
        let abs_cb = Cb {
            content: positioned,
            positioned_padding: positioned,
        };
        let abs_constraints = LayoutConstraints {
            available_width: positioned.width,
            available_height: Some(positioned.height),
        };
        layout_node(
            target,
            ctx,
            &abs_cb,
            &abs_constraints,
            parent_font_size,
            weight,
            Some(content_w),
            content_h,
            Some(LayoutPoint::new(content_x, content_y)),
            None,
        );
        // M222: a modal dialog centers vertically in the
        // viewport (Chrome UA behaviour for :modal).
        if target.node.as_ref().is_some_and(|n| n.borrow().dialog_modal) {
            let bb = target.border_box();
            let dy = (ctx.viewport.height - bb.height) / 2.0 - bb.y;
            if dy.abs() > 0.01 {
                target.shift_subtree_except_fixed(0.0, dy);
            }
        }
        if bottom_auto_h {
            // Shift so the margin box's bottom edge lands on
            // CB-bottom - bottom offset. Fixed descendants keep
            // their viewport anchoring.
            let actual_bb_h = target.border_box().height;
            target.shift_subtree_except_fixed(0.0, -actual_bb_h);
        }
    }
}

/// Compute scrollable overflow size and the clip rect.
pub(crate) fn compute_overflow(node: &mut LayoutNode) {
    let content = node.box_model.content;
    let mut union = node.border_box();
    for child in &node.children {
        union = union.union(child.subtree_union());
    }
    for line in &node.lines {
        for frag in &line.fragments {
            union = union.union(frag.rect);
        }
    }
    let overflow_w = (union.right() - content.x).max(content.width);
    let overflow_h = (union.bottom() - content.y).max(content.height);
    node.overflow_size = LayoutSize::new(overflow_w, overflow_h);
    let ox = overflow_from_style(&node.style, PropertyId::OverflowX);
    let oy = overflow_from_style(&node.style, PropertyId::OverflowY);
    // The `overflow` shorthand expands to both axes in the cascade,
    // so checking the longhands is enough.
    node.clip = if matches!(ox, Overflow::Hidden | Overflow::Scroll | Overflow::Auto)
        || matches!(oy, Overflow::Hidden | Overflow::Scroll | Overflow::Auto)
    {
        Some(node.box_model.padding_box())
    } else {
        None
    };
}

/// Auto height for a replaced `<img>` / `<input type=image>`
/// with a decoded image and no children: the height attribute
/// wins, else the intrinsic height scaled to the used content
/// width (so a CSS-constrained width keeps the aspect ratio);
/// otherwise the content height (0 for an empty box, the M4
/// fallback).
/// Auto height for replaced elements and form controls (M55).
/// The form-control check runs FIRST, before the children
/// early-return below: `<select>` and `<textarea>` HAVE children
/// (options / text) and the early return would swallow them, and
/// their height comes from `rows`/`size`, not from the laid-out
/// content. A button WITH text is the exception — it keeps its
/// laid-out content height (the helper returns `None` for it).
fn intrinsic_replaced_height(
    node: &LayoutNode,
    content_width: f32,
    content_height: f32,
    font_size: f32,
    measurer: &dyn TextMeasurer,
) -> f32 {
    if let Some((_, h)) = form_control_intrinsic(node, font_size, measurer) {
        return h;
    }
    if !node.children.is_empty() {
        return content_height;
    }
    let Some(dom) = &node.node else {
        return content_height;
    };
    // M85: <canvas> height mirrors its width: the `height`
    // attribute wins, else the spec default 150 — and under a
    // CSS-constrained width the height preserves the bitmap
    // ratio, exactly like an <img> below.
    if dom.borrow().is_canvas_element() {
        if let Some(h) = attr_size(dom, "height") {
            return h;
        }
        let w = attr_size(dom, "width").unwrap_or(300.0);
        if w > 0.0 {
            return 150.0 * (content_width / w);
        }
        return 150.0;
    }
    // M184: <iframe> height attribute, else spec default 150.
    if dom.borrow().tag_name().is_some_and(|t| t.eq_ignore_ascii_case("iframe")) {
        return attr_size(dom, "height").unwrap_or(150.0);
    }
    if !dom.borrow().is_image_element() {
        return content_height;
    }
    if let Some(h) = attr_size(dom, "height") {
        return h;
    }
    let Some((iw, ih)) = node.intrinsic_size else {
        return content_height;
    };
    if iw > 0 {
        ih as f32 * (content_width / iw as f32)
    } else {
        ih as f32
    }
}

/// Build the layout tree and lay it out at `viewport` size.
pub fn layout_document(
    doc: &Document,
    styles: &StyleMap,
    viewport: LayoutSize,
    measurer: &dyn TextMeasurer,
) -> LayoutTree {
    layout_document_with_intrinsic(doc, styles, viewport, measurer, &HashMap::new())
}

/// Like `layout_document`, but `<img>` elements get their intrinsic
/// size from `intrinsic` (DOM-node-pointer → decoded width/height),
/// resolved by the caller from its image cache.
pub fn layout_document_with_intrinsic(
    doc: &Document,
    styles: &StyleMap,
    viewport: LayoutSize,
    measurer: &dyn TextMeasurer,
    intrinsic: &HashMap<usize, (u32, u32)>,
) -> LayoutTree {
    layout_document_inner(doc, styles, viewport, measurer, intrinsic, None)
}

/// M275: like `layout_document_with_intrinsic`, but clean
/// subtrees from previous passes may be transplanted from
/// `cache` instead of re-laid-out. Geometry is identical to
/// the full-layout oracle (`layout_document`); the cache is
/// an optimization only, keyed on every geometry input.
pub fn layout_document_with_reuse(
    doc: &Document,
    styles: &StyleMap,
    viewport: LayoutSize,
    measurer: &dyn TextMeasurer,
    intrinsic: &HashMap<usize, (u32, u32)>,
    cache: &RefCell<crate::incremental::ReuseCache>,
) -> LayoutTree {
    layout_document_inner(doc, styles, viewport, measurer, intrinsic, Some(cache))
}

fn layout_document_inner(
    doc: &Document,
    styles: &StyleMap,
    viewport: LayoutSize,
    measurer: &dyn TextMeasurer,
    intrinsic: &HashMap<usize, (u32, u32)>,
    reuse: Option<&RefCell<crate::incremental::ReuseCache>>,
) -> LayoutTree {
    let root_font_size = doc
        .document_element()
        .and_then(|html| styles.get(&html))
        .map(|style| resolve_font_size(style, 16.0, 16.0))
        .unwrap_or(16.0);
    let ctx = LayoutContext {
        viewport,
        measurer,
        root_font_size,
        reuse,
        measurer_id: if reuse.is_some() {
            crate::incremental::measurer_id(measurer)
        } else {
            0
        },
    };
    // M12 Fase A: tree build is its own phase (the M11 share
    // comparison), the rest of this function is the document-level
    // pass phase (exclusive of tree build and of child phases).
    let root_opt = {
        let _tree = crate::probe_stats::PhaseTimer::new(crate::probe_stats::Phase::TreeBuild);
        build_layout_tree_with_intrinsic(doc, styles, intrinsic)
    };
    let Some(mut root) = root_opt else {
        return LayoutTree { root: None, viewport };
    };
    if let Some(cache) = reuse {
        // M275: fingerprint the fresh tree once, bottom-up,
        // before any layout mutation of styles.
        crate::incremental::annotate(&mut root, &mut cache.borrow_mut());
    }
    let _pass = crate::probe_stats::PhaseTimer::new(crate::probe_stats::Phase::Layout);
    // The root has no parent to apply its top margin, so its
    // collapsed top margin (html/body/first-child chain) offsets the
    // initial containing block's origin; horizontal margins are
    // already applied by layout_node itself.
    let root_top = collapsed_top_margin(&root, &ctx, viewport.width, 16.0);
    let root_font = resolve_font_size(&root.style, 16.0, root_font_size);
    let root_edges = resolve_edges(&root, &ctx, viewport.width, root_font);
    let cb = Cb {
        content: LayoutRect::new(
            0.0,
            root_top + root_edges.border.top + root_edges.padding.top,
            viewport.width,
            viewport.height,
        ),
        positioned_padding: LayoutRect::new(0.0, 0.0, viewport.width, viewport.height),
    };
    let constraints = LayoutConstraints {
        available_width: viewport.width,
        available_height: Some(viewport.height),
    };
    layout_node(&mut root, &ctx, &cb, &constraints, 16.0, 400, None, None, None, None);
    apply_relative_shifts(&mut root);
    // M266: anchor positioning resolves against final
    // border boxes, so it runs after relative shifts.
    crate::anchor::resolve_anchor_positioning(&mut root, &ctx);
    LayoutTree { root: Some(root), viewport }
}

/// Incremental layout engine: caches the tree and rebuilds only when
/// the document, the style version, the viewport, or the dirty flag
/// changed. Layout itself never recomputes styles.
pub struct LayoutEngine {
    pub viewport: LayoutSize,
    pub dirty: bool,
    /// How many full layouts have run (tests/benchmarks).
    pub layout_count: u64,
    tree: Option<LayoutTree>,
    cached_doc_ptr: usize,
    cached_style_version: u64,
    cached_viewport: LayoutSize,
    /// Decoded `<img>` intrinsic sizes (DOM-node-pointer → w/h),
    /// set by the engine from its image cache. Changing them marks
    /// the engine dirty, so the next layout rebuilds the tree.
    intrinsic_sizes: HashMap<usize, (u32, u32)>,
    /// M275: clean-subtree reuse cache across rebuilds.
    reuse_cache: RefCell<crate::incremental::ReuseCache>,
}

impl LayoutEngine {
    pub fn new(viewport: LayoutSize) -> Self {
        LayoutEngine {
            viewport,
            dirty: true,
            layout_count: 0,
            tree: None,
            cached_doc_ptr: 0,
            cached_style_version: u64::MAX,
            cached_viewport: LayoutSize::zero(),
            intrinsic_sizes: HashMap::new(),
            reuse_cache: RefCell::new(crate::incremental::ReuseCache::new()),
        }
    }

    /// M275: reuse accounting of the most recent rebuild
    /// (hits/misses/reused nodes). Zero before the first
    /// rebuild.
    pub fn reuse_stats(&self) -> crate::incremental::ReuseStats {
        self.reuse_cache.borrow().last
    }

    /// M275: cumulative reuse accounting since the cache was
    /// last cleared (document change).
    pub fn reuse_stats_total(&self) -> crate::incremental::ReuseStats {
        self.reuse_cache.borrow().total
    }

    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    /// Drop the cached layout tree (M47 Phase 2): the tree's boxes
    /// hold `Rc<ComputedStyle>` for the old document, so keeping it
    /// across a style recompute pins the whole old style map alive
    /// through the rebuild peak. The next `layout()` call rebuilds —
    /// the `tree.is_some()` clean check forces it — and bumps
    /// `layout_count`. The engine's `fallback_tree` is a separate
    /// field and is never touched.
    pub fn drop_tree(&mut self) {
        self.tree = None;
        // M275: the reuse cache deliberately SURVIVES
        // drop_tree — the engine drops the tree on every
        // style recompute (M47), which is exactly the
        // mutation path incremental layout serves. Cached
        // clones pin old styles, bounded by the cache's
        // node cap; a document change clears it in
        // `layout()` before the next rebuild.
    }

    /// Replace the decoded `<img>` intrinsic-size map (DOM-node
    /// pointer → width/height). Marks the engine dirty: the sizes
    /// are baked into the layout tree at build time.
    pub fn set_intrinsic_sizes(&mut self, sizes: HashMap<usize, (u32, u32)>) {
        self.intrinsic_sizes = sizes;
        self.dirty = true;
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Returns the cached tree when clean AND the document root
    /// pointer, the style version and the viewport are unchanged;
    /// otherwise rebuilds. `style_version` comes from
    /// `StyleEngine::version`.
    pub fn layout(
        &mut self,
        doc: &Document,
        styles: &StyleMap,
        style_version: u64,
        measurer: &dyn TextMeasurer,
    ) -> &LayoutTree {
        let ptr = Rc::as_ptr(&doc.root) as usize;
        let clean = !self.dirty
            && self.tree.is_some()
            && self.cached_doc_ptr == ptr
            && self.cached_style_version == style_version
            && self.cached_viewport == self.viewport;
        if !clean {
            // M275: a different document root (navigation)
            // invalidates every cached subtree; same-document
            // rebuilds reuse clean subtrees.
            if self.cached_doc_ptr != 0 && self.cached_doc_ptr != ptr {
                self.reuse_cache.borrow_mut().clear();
            }
            self.reuse_cache.borrow_mut().begin_pass();
            let tree = layout_document_with_reuse(
                doc,
                styles,
                self.viewport,
                measurer,
                &self.intrinsic_sizes,
                &self.reuse_cache,
            );
            self.tree = Some(tree);
            self.cached_doc_ptr = ptr;
            self.cached_style_version = style_version;
            self.cached_viewport = self.viewport;
            self.dirty = false;
            self.layout_count += 1;
        }
        self.tree.as_ref().unwrap()
    }

    pub fn tree(&self) -> Option<&LayoutTree> {
        self.tree.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::FixedMeasurer;
    use veyra_dom::traversal::get_elements_by_tag_name;
    use veyra_dom::NodeRef;
    use veyra_style::StyleEngine;

    /// Parse + style + layout at 800x600 with the deterministic
    /// FixedMeasurer(0.5) (8px per char at 16px font).
    fn layout_html(html: &str) -> (Document, LayoutTree) {
        let doc = veyra_html::parse_document(html).document;
        let mut engine = StyleEngine::new();
        let styles = engine.compute(&doc);
        let tree = layout_document(
            &doc,
            &styles,
            LayoutSize::new(800.0, 600.0),
            &FixedMeasurer(0.5),
        );
        (doc, tree)
    }

    fn el(doc: &Document, tag: &str, idx: usize) -> NodeRef {
        get_elements_by_tag_name(&doc.root, tag)[idx].clone()
    }

    fn box_of<'a>(tree: &'a LayoutTree, doc: &Document, tag: &str, idx: usize) -> &'a LayoutNode {
        tree.find_by_node(&el(doc, tag, idx))
            .unwrap_or_else(|| panic!("no layout box for <{tag}> #{idx}"))
    }

    fn approx(a: f32, b: f32) {
        assert!((a - b).abs() < 0.01, "{a} != {b}");
    }

    #[test]
    fn frameset_cols_rows_allocate_cells() {
        // M182: cols px/%/* + nested rows at 800x600.
        let (doc, tree) = layout_html(
            "<frameset cols=\"200,25%,*\">\
             <frame name=\"a\">\
             <frameset rows=\"50%,*\">\
             <frame name=\"b\"><frame name=\"c\"></frameset>\
             <frame name=\"d\"></frameset>",
        );
        let a = box_of(&tree, &doc, "frame", 0);
        approx(a.box_model.content.x, 0.0);
        approx(a.box_model.content.width, 200.0);
        approx(a.box_model.content.height, 600.0);
        let b = box_of(&tree, &doc, "frame", 1);
        approx(b.box_model.content.x, 200.0);
        approx(b.box_model.content.width, 200.0);
        approx(b.box_model.content.height, 300.0);
        let c = box_of(&tree, &doc, "frame", 2);
        approx(c.box_model.content.y, 300.0);
        approx(c.box_model.content.height, 300.0);
        let d = box_of(&tree, &doc, "frame", 3);
        approx(d.box_model.content.x, 400.0);
        approx(d.box_model.content.width, 400.0);
        // Dimension allocation unit checks.
        let sizes = allocate_frame_dims(&parse_frame_dims(Some("2*,*")), 300.0);
        approx(sizes[0], 200.0);
        approx(sizes[1], 100.0);
        let sizes = allocate_frame_dims(&parse_frame_dims(Some("100,100")), 400.0);
        approx(sizes[0], 200.0);
    }

    #[test]
    fn block_nested_widths() {
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"width:400px;height:100px\">\
             <div style=\"width:50%;height:50px\"></div></div></body>",
        );
        let outer = box_of(&tree, &doc, "div", 0);
        approx(outer.box_model.content.x, 0.0);
        approx(outer.box_model.content.y, 0.0);
        approx(outer.box_model.content.width, 400.0);
        approx(outer.box_model.content.height, 100.0);
        let inner = box_of(&tree, &doc, "div", 1);
        approx(inner.box_model.content.width, 200.0);
        approx(inner.box_model.content.height, 50.0);
    }

    #[test]
    fn block_auto_margins_centre() {
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"width:200px;height:10px;\
             margin-left:auto;margin-right:auto\"></div></body>",
        );
        let d = box_of(&tree, &doc, "div", 0);
        approx(d.box_model.content.x, 300.0);
        approx(d.box_model.margin.left, 300.0);
        approx(d.box_model.margin.right, 300.0);
    }

    /// M205 (A200-H27): min/max clamp auto sizes; max-width +
    /// margin:auto centres instead of filling.
    #[test]
    fn m205_min_max_clamp_auto_size() {
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\">\
             <div style=\"max-width:200px;height:10px;margin-left:auto;margin-right:auto\"></div>\
             <div style=\"min-width:900px;height:10px\"></div>\
             <div style=\"min-height:80px\"><div style=\"height:10px\"></div></div>\
             <div style=\"max-height:30px\"><div style=\"height:90px\"></div></div>\
             </body>",
        );
        let centred = box_of(&tree, &doc, "div", 0);
        approx(centred.box_model.content.width, 200.0);
        approx(centred.box_model.content.x, 300.0);
        let wide = box_of(&tree, &doc, "div", 1);
        approx(wide.box_model.content.width, 900.0);
        let tall = box_of(&tree, &doc, "div", 2);
        approx(tall.box_model.content.height, 80.0);
        let capped = box_of(&tree, &doc, "div", 4);
        approx(capped.box_model.content.height, 30.0);
    }

    /// M205 (A200-H28): negative margins overlap; collapsing uses
    /// the CSS sign rules (mixed signs sum).
    #[test]
    fn m205_negative_margins() {
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\">\
             <div style=\"height:50px;margin-bottom:20px\"></div>\
             <div style=\"height:50px;margin-top:-30px\"></div>\
             <div style=\"height:10px;margin-left:-20px;margin-right:-20px\"></div>\
             </body>",
        );
        // Gap = 20 + (-30) = -10 → second box starts at y=40.
        let second = box_of(&tree, &doc, "div", 1);
        approx(second.box_model.content.y, 40.0);
        // Negative side margins widen the fill width past the CB.
        let wide = box_of(&tree, &doc, "div", 2);
        approx(wide.box_model.content.x, -20.0);
        approx(wide.box_model.content.width, 840.0);
        approx(collapse_margins(20.0, 30.0), 30.0);
        approx(collapse_margins(-20.0, -30.0), -30.0);
        approx(collapse_margins(20.0, -30.0), -10.0);
    }

    /// M205 (A200-H30): absolute bottom:0 with height:auto sits
    /// its bottom edge on the CB bottom (content height known
    /// only after layout), and the CB is the positioned parent's
    /// final auto height, not a stale 0.
    #[test]
    fn m205_absolute_bottom_auto_height() {
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\">\
             <div style=\"position:relative;width:400px\">\
             <div style=\"height:120px\"></div>\
             <div style=\"position:absolute;left:0;bottom:0;width:100px\">\
             <div style=\"height:50px\"></div></div>\
             </div></body>",
        );
        let abs = box_of(&tree, &doc, "div", 2);
        approx(abs.box_model.content.height, 50.0);
        approx(abs.box_model.content.y, 70.0);
        approx(abs.border_box().bottom(), 120.0);
    }

    #[test]
    fn block_height_percent_needs_definite_parent() {
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\">\
             <div style=\"height:200px\"><div style=\"height:50%\" id=\"a\"></div></div>\
             <div><div style=\"height:50%\" id=\"b\"></div></div></body>",
        );
        let a = box_of(&tree, &doc, "div", 1);
        approx(a.box_model.content.height, 100.0);
        let b = box_of(&tree, &doc, "div", 3);
        approx(b.box_model.content.height, 0.0);
    }

    #[test]
    fn block_margin_collapsing_siblings_and_parent_first() {
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\">\
             <p style=\"margin:20px 0\">a</p><p style=\"margin:30px 0\">b</p></body>",
        );
        let body = box_of(&tree, &doc, "body", 0);
        // First child's margin collapses into the parent (no
        // border/padding on body, not a flow-root).
        approx(body.box_model.margin.top, 20.0);
        let p1 = box_of(&tree, &doc, "p", 0);
        approx(p1.box_model.content.y, 20.0);
        approx(p1.box_model.content.height, 19.2);
        // Sibling collapse: max(20, 30) = 30.
        let p2 = box_of(&tree, &doc, "p", 1);
        approx(p2.box_model.content.y, 69.2);
    }

    #[test]
    fn block_flow_root_blocks_collapse() {
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:flow-root\">\
             <p style=\"margin:20px 0\">a</p></div></body>",
        );
        let div = box_of(&tree, &doc, "div", 0);
        approx(div.box_model.margin.top, 0.0);
        approx(div.box_model.content.y, 0.0);
        let p = box_of(&tree, &doc, "p", 0);
        approx(p.box_model.content.y, 20.0);
    }

    #[test]
    fn box_sizing_border_vs_content() {
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\">\
             <div style=\"width:100px;height:50px;padding:10px;border:5px solid black;\
             box-sizing:border-box\">x</div>\
             <div style=\"width:100px;padding:10px;border:5px solid black\">y</div></body>",
        );
        let bb = box_of(&tree, &doc, "div", 0);
        approx(bb.box_model.content.width, 70.0);
        approx(bb.box_model.content.height, 20.0);
        approx(bb.border_box().width, 100.0);
        approx(bb.border_box().height, 50.0);
        let cb = box_of(&tree, &doc, "div", 1);
        approx(cb.box_model.content.width, 100.0);
        approx(cb.border_box().width, 130.0);
    }

    #[test]
    fn block_min_max_clamp() {
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\">\
             <div style=\"width:500px;max-width:200px;height:10px\"></div>\
             <div style=\"width:50px;min-width:100px;height:10px\"></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 0).box_model.content.width, 200.0);
        approx(box_of(&tree, &doc, "div", 1).box_model.content.width, 100.0);
    }

    #[test]
    fn inline_wrapping_and_center() {
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"width:100px;text-align:center\">\
             aaaaaaaaaa bbbbbbbbbb</div></body>",
        );
        let d = box_of(&tree, &doc, "div", 0);
        assert_eq!(d.lines.len(), 2);
        approx(d.box_model.content.height, 38.4);
        // 80px line centred in 100px -> 10px offset on both lines.
        approx(d.lines[0].fragments[0].rect.x, 10.0);
        approx(d.lines[0].fragments[0].rect.width, 80.0);
        approx(d.lines[1].fragments[0].rect.x, 10.0);
    }

    #[test]
    fn inline_text_align_right_and_justify() {
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\">\
             <div style=\"width:100px;text-align:right\">aaa bbb</div>\
             <div style=\"width:100px;text-align:justify\">aaa bbb ccc ddd</div></body>",
        );
        let right = box_of(&tree, &doc, "div", 0);
        approx(right.lines[0].fragments[0].rect.x, 44.0);
        let just = box_of(&tree, &doc, "div", 1);
        assert_eq!(just.lines.len(), 2);
        // First line justified: extra 12px over 2 spaces -> +6 each.
        approx(just.lines[0].fragments[1].rect.x, 38.0);
        approx(just.lines[0].fragments[2].rect.x, 76.0);
        // Last line is not justified.
        approx(just.lines[1].fragments[0].rect.x, 0.0);
    }

    #[test]
    fn inline_br_pre_nowrap() {
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\">\
             <div style=\"width:200px\">a<br>b</div>\
             <div style=\"white-space:pre\">a  b\nc</div>\
             <div style=\"width:40px;white-space:nowrap\">aaaaaaaaaa</div></body>",
        );
        assert_eq!(box_of(&tree, &doc, "div", 0).lines.len(), 2);
        let pre = box_of(&tree, &doc, "div", 1);
        assert_eq!(pre.lines.len(), 2);
        approx(pre.box_model.content.height, 38.4);
        let nowrap = box_of(&tree, &doc, "div", 2);
        assert_eq!(nowrap.lines.len(), 1);
        approx(nowrap.overflow_size.width, 80.0);
    }

    #[test]
    fn inline_block_shrink_to_fit() {
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"width:200px\">\
             <span style=\"display:inline-block\">aaaa</span></div></body>",
        );
        approx(box_of(&tree, &doc, "span", 0).box_model.content.width, 32.0);
    }

    #[test]
    fn inline_vertical_align_super() {
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"width:200px\">a\
             <span style=\"vertical-align:super\">b</span></div></body>",
        );
        let d = box_of(&tree, &doc, "div", 0);
        let frags = &d.lines[0].fragments;
        assert_eq!(frags.len(), 2);
        assert!(frags[1].baseline < frags[0].baseline, "super should sit higher");
    }

    #[test]
    fn display_none_subtree_absent() {
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:none\"><p>x</p></div>\
             <p>y</p></body>",
        );
        assert!(tree.find_by_node(&el(&doc, "div", 0)).is_none());
        assert!(tree.find_by_node(&el(&doc, "p", 0)).is_none());
        assert!(tree.find_by_node(&el(&doc, "p", 1)).is_some());
        // html + body + visible p + its text run.
        assert_eq!(tree.element_count(), 4);
    }

    #[test]
    fn position_relative_keeps_space() {
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\">\
             <div style=\"width:100px;height:50px;position:relative;top:10px;left:20px\"></div>\
             <div style=\"height:10px\"></div></body>",
        );
        let rel = box_of(&tree, &doc, "div", 0);
        approx(rel.box_model.content.x, 20.0);
        approx(rel.box_model.content.y, 10.0);
        approx(box_of(&tree, &doc, "div", 1).box_model.content.y, 50.0);
    }

    #[test]
    fn position_absolute_vs_positioned_ancestor() {
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\">\
             <div style=\"position:relative;width:300px;height:200px\">\
             <div style=\"position:absolute;top:10px;left:20px;width:50px;height:30px\"></div>\
             </div></body>",
        );
        let abs = box_of(&tree, &doc, "div", 1);
        approx(abs.box_model.content.x, 20.0);
        approx(abs.box_model.content.y, 10.0);
        approx(abs.box_model.content.width, 50.0);
        approx(abs.box_model.content.height, 30.0);
    }

    #[test]
    fn position_absolute_auto_offsets_use_static_position() {
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\">\
             <div style=\"position:relative;width:300px;height:100px\">\
             <p style=\"margin:0\">text</p>\
             <div style=\"position:absolute;width:50px;height:20px\"></div></div></body>",
        );
        let abs = box_of(&tree, &doc, "div", 1);
        approx(abs.box_model.content.x, 0.0);
        approx(abs.box_model.content.y, 19.2);
    }

    #[test]
    fn position_fixed_uses_viewport() {
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\">\
             <div style=\"position:relative;top:100px;left:100px;width:300px;height:300px\">\
             <div style=\"position:fixed;top:5px;left:6px;width:10px;height:10px\"></div>\
             </div></body>",
        );
        let fixed = box_of(&tree, &doc, "div", 1);
        approx(fixed.box_model.content.x, 6.0);
        approx(fixed.box_model.content.y, 5.0);
    }

    #[test]
    fn overflow_hidden_clips_and_records_size() {
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\">\
             <div style=\"width:100px;height:50px;overflow:hidden\">\
             <div style=\"width:200px;height:100px\"></div></div>\
             <div style=\"width:100px;height:50px\">\
             <div style=\"width:200px;height:100px\"></div></div></body>",
        );
        let hidden = box_of(&tree, &doc, "div", 0);
        assert!(hidden.clip.is_some());
        approx(hidden.clip.unwrap().width, 100.0);
        approx(hidden.overflow_size.width, 200.0);
        approx(hidden.overflow_size.height, 100.0);
        let visible = box_of(&tree, &doc, "div", 2);
        assert!(visible.clip.is_none());
        approx(visible.overflow_size.width, 200.0);
    }

    #[test]
    fn flex_row_grow() {
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:flex;width:300px\">\
             <div style=\"flex-grow:1;height:10px\"></div>\
             <div style=\"flex-grow:2;height:10px\"></div></div></body>",
        );
        let i1 = box_of(&tree, &doc, "div", 1);
        let i2 = box_of(&tree, &doc, "div", 2);
        approx(i1.box_model.content.width, 100.0);
        approx(i1.box_model.content.x, 0.0);
        approx(i2.box_model.content.width, 200.0);
        approx(i2.box_model.content.x, 100.0);
        approx(box_of(&tree, &doc, "div", 0).box_model.content.height, 10.0);
    }

    #[test]
    fn flex_column_gap_and_stretch() {
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\">\
             <div style=\"display:flex;flex-direction:column;gap:10px;width:100px\">\
             <div style=\"height:20px\"></div><div style=\"height:30px\"></div></div>\
             <div style=\"display:flex;width:200px;height:100px\">\
             <div style=\"width:50px\"></div></div></body>",
        );
        let col = box_of(&tree, &doc, "div", 0);
        approx(col.box_model.content.height, 60.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.y, 30.0);
        // align-items: stretch (default) fills the 100px cross size.
        approx(box_of(&tree, &doc, "div", 4).box_model.content.height, 100.0);
    }

    #[test]
    fn flex_justify_center_wrap_and_order() {
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\">\
             <div style=\"display:flex;width:200px;justify-content:center\">\
             <div style=\"width:50px;height:10px\"></div></div>\
             <div style=\"display:flex;width:100px;flex-wrap:wrap\">\
             <div style=\"width:60px;height:10px\"></div>\
             <div style=\"width:60px;height:10px\"></div></div>\
             <div style=\"display:flex\">\
             <div style=\"order:2;width:10px;height:5px\">a</div>\
             <div style=\"order:1;width:20px;height:5px\">b</div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.x, 75.0);
        let wrap = box_of(&tree, &doc, "div", 2);
        approx(wrap.box_model.content.height, 20.0);
        // M9 correction: the wrapped item sits on line 2, whose
        // cross offset is the first line's 10px (CSS Flexbox §9.4:
        // lines stack in the cross direction). M3 placed every
        // wrapped line at cross offset 0 (overlapping the first
        // line); the absolute y was 10 only because the container
        // itself starts at y=10. Now it is 10 (container) + 10
        // (line 1) = 20.
        approx(box_of(&tree, &doc, "div", 4).box_model.content.y, 20.0);
        // order:1 ("b", div 7) comes first.
        approx(box_of(&tree, &doc, "div", 7).box_model.content.x, 0.0);
        approx(box_of(&tree, &doc, "div", 6).box_model.content.x, 20.0);
    }

    #[test]
    fn flex_inline_shrink_to_fit_sums_items() {
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:inline-flex\">\
             <div>aaaa</div><div>bbbbbb</div></div></body>",
        );
        // Row inline-flex shrink-to-fit: 32 + 48 = 80.
        approx(box_of(&tree, &doc, "div", 0).box_model.content.width, 80.0);
    }

    #[test]
    fn layout_engine_caches_and_rebuilds() {
        let doc = veyra_html::parse_document("<body style=\"margin:0\"><div>hi</div></body>").document;
        let mut style_engine = StyleEngine::new();
        let styles = style_engine.compute(&doc);
        let version = style_engine.version;
        let mut engine = LayoutEngine::new(LayoutSize::new(800.0, 600.0));
        engine.layout(&doc, &styles, version, &FixedMeasurer(0.5));
        engine.layout(&doc, &styles, version, &FixedMeasurer(0.5));
        assert_eq!(engine.layout_count, 1);
        engine.mark_dirty();
        engine.layout(&doc, &styles, version, &FixedMeasurer(0.5));
        assert_eq!(engine.layout_count, 2);
        engine.viewport = LayoutSize::new(400.0, 300.0);
        engine.layout(&doc, &styles, version, &FixedMeasurer(0.5));
        assert_eq!(engine.layout_count, 3);
        assert!(engine.tree().is_some());
    }

    #[test]
    fn drop_tree_forces_rebuild() {
        // M47 Phase 2: dropping the tree must force exactly one
        // rebuild on the next layout with identical inputs, and
        // the rebuilt tree must be geometrically identical.
        let doc = veyra_html::parse_document("<body style=\"margin:0\"><div>hi</div></body>").document;
        let mut style_engine = StyleEngine::new();
        let styles = style_engine.compute(&doc);
        let version = style_engine.version;
        let mut engine = LayoutEngine::new(LayoutSize::new(800.0, 600.0));
        engine.layout(&doc, &styles, version, &FixedMeasurer(0.5));
        assert_eq!(engine.layout_count, 1);
        let w_before = box_of(engine.tree().unwrap(), &doc, "div", 0).box_model.content.width;
        engine.drop_tree();
        assert!(engine.tree().is_none());
        engine.layout(&doc, &styles, version, &FixedMeasurer(0.5));
        assert_eq!(engine.layout_count, 2);
        let w_after = box_of(engine.tree().unwrap(), &doc, "div", 0).box_model.content.width;
        approx(w_before, w_after);
        // No change after the rebuild: cached again.
        engine.layout(&doc, &styles, version, &FixedMeasurer(0.5));
        assert_eq!(engine.layout_count, 2);
    }

    /// Layout with an intrinsic-size map: the `<img>` box uses the
    /// decoded size when neither CSS nor attributes constrain it.
    fn layout_img_with_intrinsic(
        html: &str,
        intrinsic: (u32, u32),
    ) -> (Document, LayoutTree) {
        use std::collections::HashMap;
        let doc = veyra_html::parse_document(html).document;
        let mut engine = StyleEngine::new();
        let styles = engine.compute(&doc);
        let img = el(&doc, "img", 0);
        let mut map = HashMap::new();
        map.insert(std::rc::Rc::as_ptr(&img) as *const () as usize, intrinsic);
        let tree = layout_document_with_intrinsic(
            &doc,
            &styles,
            LayoutSize::new(800.0, 600.0),
            &FixedMeasurer(0.5),
            &map,
        );
        (doc, tree)
    }

    #[test]
    fn img_uses_intrinsic_size() {
        let (doc, tree) = layout_img_with_intrinsic(
            "<body style=\"margin:0\"><img src=\"x.png\"></body>",
            (120, 60),
        );
        let b = box_of(&tree, &doc, "img", 0).box_model.content;
        approx(b.width, 120.0);
        approx(b.height, 60.0);
    }

    #[test]
    fn img_css_width_scales_height() {
        let (doc, tree) = layout_img_with_intrinsic(
            "<body style=\"margin:0\"><img src=\"x.png\" style=\"width:60px\"></body>",
            (120, 60),
        );
        let b = box_of(&tree, &doc, "img", 0).box_model.content;
        approx(b.width, 60.0);
        approx(b.height, 30.0);
    }

    #[test]
    fn img_width_attribute_beats_intrinsic() {
        let (doc, tree) = layout_img_with_intrinsic(
            "<body style=\"margin:0\"><img src=\"x.png\" width=\"40\" height=\"10\"></body>",
            (120, 60),
        );
        let b = box_of(&tree, &doc, "img", 0).box_model.content;
        approx(b.width, 40.0);
        approx(b.height, 10.0);
    }

    #[test]
    fn canvas_bare_defaults_to_300x150() {
        // M85: a bare <canvas> is 300×150 (the HTML spec
        // defaults), not 0×0.
        let (doc, tree) = layout_html("<body style=\"margin:0\"><canvas></canvas></body>");
        let b = box_of(&tree, &doc, "canvas", 0).box_model.content;
        approx(b.width, 300.0);
        approx(b.height, 150.0);
    }

    #[test]
    fn canvas_uses_width_height_attributes() {
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><canvas width=\"200\" height=\"50\"></canvas></body>",
        );
        let b = box_of(&tree, &doc, "canvas", 0).box_model.content;
        approx(b.width, 200.0);
        approx(b.height, 50.0);
    }

    #[test]
    fn canvas_css_width_preserves_bitmap_ratio() {
        // M85: a CSS-constrained width scales the height by the
        // bitmap ratio when no `height` attribute pins it,
        // exactly like an <img> (200-wide bitmap, default
        // 150 tall, at 100px wide → 75px tall).
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><canvas width=\"200\" style=\"width:100px\"></canvas></body>",
        );
        let b = box_of(&tree, &doc, "canvas", 0).box_model.content;
        approx(b.width, 100.0);
        approx(b.height, 75.0);
    }

    #[test]
    fn canvas_height_attribute_beats_ratio() {
        // The `height` attribute is a presentational hint — a
        // specified height — so it wins over the ratio even when
        // the width is CSS-constrained (same order as <img>).
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><canvas width=\"200\" height=\"50\" style=\"width:100px\"></canvas></body>",
        );
        let b = box_of(&tree, &doc, "canvas", 0).box_model.content;
        approx(b.width, 100.0);
        approx(b.height, 50.0);
    }

    #[test]
    fn canvas_css_size_beats_attributes() {
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><canvas width=\"200\" height=\"50\" style=\"width:40px;height:30px\"></canvas></body>",
        );
        let b = box_of(&tree, &doc, "canvas", 0).box_model.content;
        approx(b.width, 40.0);
        approx(b.height, 30.0);
    }

    #[test]
    fn img_without_intrinsic_keeps_zero_fallback() {
        let doc = veyra_html::parse_document("<body style=\"margin:0\"><img src=\"x.png\"></body>").document;
        let mut engine = StyleEngine::new();
        let styles = engine.compute(&doc);
        let tree = layout_document(
            &doc,
            &styles,
            LayoutSize::new(800.0, 600.0),
            &FixedMeasurer(0.5),
        );
        let b = box_of(&tree, &doc, "img", 0).box_model.content;
        approx(b.width, 0.0);
        approx(b.height, 0.0);
    }

    /// Layout with an intrinsic-size map for an arbitrary node
    /// (M56): like `layout_img_with_intrinsic`, but the entry is
    /// keyed by the (tag, idx) node's pointer, so an
    /// `<input type=image>` can be fed the same decoded size as
    /// its sibling `<img>`.
    fn layout_node_with_intrinsic(
        html: &str,
        entries: &[(&str, usize, (u32, u32))],
    ) -> (Document, LayoutTree) {
        use std::collections::HashMap;
        let doc = veyra_html::parse_document(html).document;
        let mut engine = StyleEngine::new();
        let styles = engine.compute(&doc);
        let mut map = HashMap::new();
        for (tag, idx, intrinsic) in entries {
            let node = el(&doc, tag, *idx);
            map.insert(
                std::rc::Rc::as_ptr(&node) as *const () as usize,
                *intrinsic,
            );
        }
        let tree = layout_document_with_intrinsic(
            &doc,
            &styles,
            LayoutSize::new(800.0, 600.0),
            &FixedMeasurer(0.5),
            &map,
        );
        (doc, tree)
    }

    #[test]
    fn m56_image_input_uses_intrinsic_size_like_img() {
        // Parity: the same decoded 100x100 for the <img> and the
        // <input type=image> gives both the SAME 100x100 box.
        let (doc, tree) = layout_node_with_intrinsic(
            "<body style=\"margin:0\"><img src=\"x.png\"><input type=\"image\" src=\"x.png\"></body>",
            &[("img", 0, (100, 100)), ("input", 0, (100, 100))],
        );
        let img = box_of(&tree, &doc, "img", 0).box_model.content;
        let inp = box_of(&tree, &doc, "input", 0).box_model.content;
        approx(img.width, 100.0);
        approx(img.height, 100.0);
        approx(inp.width, 100.0);
        approx(inp.height, 100.0);
    }

    #[test]
    fn m56_image_input_width_attr_and_css_width() {
        // width="50" attr: 50 wide, height scaled to keep the
        // 100x100 aspect (50); CSS width wins over both.
        let (doc, tree) = layout_node_with_intrinsic(
            "<body style=\"margin:0\"><input type=\"image\" src=\"x.png\" width=\"50\"><input type=\"image\" src=\"x.png\" style=\"width:80px\"></body>",
            &[("input", 0, (100, 100)), ("input", 1, (100, 100))],
        );
        let a = box_of(&tree, &doc, "input", 0).box_model.content;
        approx(a.width, 50.0);
        approx(a.height, 50.0);
        let b = box_of(&tree, &doc, "input", 1).box_model.content;
        approx(b.width, 80.0);
        approx(b.height, 80.0);
    }

    #[test]
    fn m56_image_input_without_intrinsic_is_zero_like_img() {
        // Broken src: no decoded size -> 0x0, SAME as the sibling
        // img with the same broken src (parity, no invented
        // broken-image size).
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><img src=\"missing.png\"><input type=\"image\" src=\"missing.png\"></body>",
        );
        let img = box_of(&tree, &doc, "img", 0).box_model.content;
        let inp = box_of(&tree, &doc, "input", 0).box_model.content;
        approx(img.width, 0.0);
        approx(img.height, 0.0);
        approx(inp.width, 0.0);
        approx(inp.height, 0.0);
    }

    #[test]
    fn m56_image_input_type_match_is_case_insensitive() {
        // TYPE=IMAGE (upper) is an image element; a type=text
        // input fed the same intrinsic entry must NOT take the
        // img size — it keeps its text-like 20ch x 1 line box
        // (the predicate gates the branch).
        let (doc, tree) = layout_node_with_intrinsic(
            "<body style=\"margin:0\"><input TYPE=\"IMAGE\" src=\"x.png\"><input type=\"text\" src=\"x.png\"></body>",
            &[("input", 0, (100, 100)), ("input", 1, (100, 100))],
        );
        let upper = box_of(&tree, &doc, "input", 0).box_model.content;
        approx(upper.width, 100.0);
        approx(upper.height, 100.0);
        let text = box_of(&tree, &doc, "input", 1).box_model.content;
        approx(text.width, 20.0 * 8.0);
        approx(text.height, 19.2);
    }

    // ---- M9 flexbox hardening corpus ----
    // Every expectation below is hand-computed from CSS Flexbox §9
    // (cited per test). FixedMeasurer(0.5): 8px per char at 16px
    // font, line-height 1.2x = 19.2px, first baseline at 0.8*16 =
    // 12.8px from the content top.

    #[test]
    fn m9_flex_freeze_max_width_mid_distribution() {
        // §9.7: container 300px; A basis 100 grow 1 max 120; B
        // basis 100 grow 1. Free 100 -> one-pass gives A 150 (then
        // clamps to 120, losing 30px); iterative freezing gives A
        // 120, B 180 (120 + 100 + 180 = 300... free after freezing
        // A: 300 - 120 - 100 = 80 -> B = 100 + 80 = 180).
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:flex;width:300px\">\
             <div style=\"flex:1 1 100px;max-width:120px;height:10px\"></div>\
             <div style=\"flex:1 1 100px;height:10px\"></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.width, 120.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.width, 180.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.x, 120.0);
    }

    #[test]
    fn m9_flex_freeze_min_width_while_shrinking() {
        // §9.7: container 200px; A basis 150 shrink 1 min 120; B
        // basis 150 shrink 1. Overflow 100 -> one-pass gives both
        // 100 (then clamps A to 120, total 220 > 200); freezing
        // gives A 120, B 80 (200 - 120 = 80).
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:flex;width:200px\">\
             <div style=\"flex:1 1 150px;min-width:120px;height:10px\"></div>\
             <div style=\"flex:1 1 150px;height:10px\"></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.width, 120.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.width, 80.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.x, 120.0);
    }

    #[test]
    fn m9_flex_zero_basis_item_with_grow() {
        // §9.7: basis 0 grows from 0. Container 300px; A basis 0
        // grow 1; B basis 100 grow 1. Free 200 -> A 100, B 200.
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:flex;width:300px\">\
             <div style=\"flex:1 1 0px;height:10px\"></div>\
             <div style=\"flex:1 1 100px;height:10px\"></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.width, 100.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.width, 200.0);
    }

    #[test]
    fn m9_flex_mixed_grow_shrink_with_clamps() {
        // §9.7: container 400px; A basis 100 grow 1 max 150; B
        // basis 100 grow 3; C basis 100 grow 1 min 90 (min never
        // binds while growing). Free 100, factors 1+3+1=5 -> A
        // 120, B 160, C 120 (no clamp hit).
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:flex;width:400px\">\
             <div style=\"flex:1 1 100px;max-width:150px;height:10px\"></div>\
             <div style=\"flex:3 1 100px;height:10px\"></div>\
             <div style=\"flex:1 1 100px;min-width:90px;height:10px\"></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.width, 120.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.width, 160.0);
        approx(box_of(&tree, &doc, "div", 3).box_model.content.width, 120.0);
    }

    #[test]
    fn m9_flex_grow_factor_sum_below_one() {
        // §9.7 steps 5/6: the total grow factor is 0.5 < 1, so only
        // half the free space is distributed. Container 300px; A
        // basis 100 grow 0.5 -> 100 + 200*0.5 = 200; 100px stays
        // free at the end (justify-content: flex-start).
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:flex;width:300px\">\
             <div style=\"flex-grow:0.5;flex-basis:100px;height:10px\"></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.width, 200.0);
    }

    #[test]
    fn m9_flex_flex_flow_shorthand() {
        // §9.2 (flex-flow): column + wrap. Container 100px wide,
        // 30px tall; each 20px-tall item takes its own column
        // (20+20=40 > 30, so no two items share a column): items
        // at x=0, 40, 80, all at y=0.
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:flex;flex-flow:column wrap;width:100px;height:30px;align-content:flex-start\">\
             <div style=\"width:40px;height:20px\"></div>\
             <div style=\"width:40px;height:20px\"></div>\
             <div style=\"width:40px;height:20px\"></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.x, 0.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.x, 40.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.y, 0.0);
        approx(box_of(&tree, &doc, "div", 3).box_model.content.x, 80.0);
        approx(box_of(&tree, &doc, "div", 3).box_model.content.y, 0.0);
    }

    #[test]
    fn m9_flex_baseline_alignment_real() {
        // §9.4 step 9: 16px text (baseline 12.8px) and 32px text
        // (baseline 25.6px) share the line baseline 25.6px, so the
        // 16px item is shifted down by 12.8px. Both items have a
        // definite height, so the M3 probe-skip bug would have put
        // both at y=0.
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:flex;align-items:baseline;width:300px;height:60px\">\
             <div style=\"font-size:16px;height:20px\">a</div>\
             <div style=\"font-size:32px;height:40px\">b</div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.y, 12.8);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.y, 0.0);
    }

    #[test]
    fn m9_flex_baseline_line_cross_size() {
        // CSS Flexbox §9.4 (calculate the cross size of each flex
        // line): a line with baseline-aligned items is as tall as
        // its baseline plus its largest descent — not the tallest
        // item. Item A: 32px text, height 38.4 (32 * 1.2),
        // baseline 25.6 (32 * 0.8), descent 12.8. Item B: two 16px
        // lines, height 38.4 (2 * 19.2), first baseline 12.8
        // (16 * 0.8), descent 25.6. Line baseline =
        // max(25.6, 12.8) = 25.6; line cross = 25.6 + 25.6 = 51.2.
        // The container's content height is the line cross size,
        // and B sits at y = 25.6 - 12.8 = 12.8 with its bottom at
        // 51.2.
        // Fuzzer regression (layout-fuzz-4c41594f20261106-412): the
        // old code laid the line out at 38.4 (tallest item), so
        // B's bottom at 51.2 overflowed the line and the container.
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:flex;width:300px;align-items:baseline\">\
             <div style=\"font-size:32px\">a</div>\
             <div style=\"font-size:16px\">b<div>c</div></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 0).box_model.content.height, 51.2);
        approx(box_of(&tree, &doc, "div", 1).box_model.content.y, 0.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.y, 12.8);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.height, 38.4);
    }

    #[test]
    fn m9_flex_line_cross_is_outer_size() {
        // CSS Flexbox §9.4 step 8: line cross sizes are OUTER
        // sizes — an item's padding and border count. Item:
        // height 20px, padding 5px top/bottom, border 2px
        // top/bottom -> outer cross 20 + 10 + 4 = 34px, so the
        // container is 34px tall and the item's content starts at
        // y = 2 (border) + 5 (padding) = 7.
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:flex;width:300px\">\
             <div style=\"height:20px;padding:5px;border:2px solid black\">a</div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 0).box_model.content.height, 34.0);
        approx(box_of(&tree, &doc, "div", 1).box_model.content.y, 7.0);
    }

    #[test]
    fn m9_flex_baseline_no_text_item_synthesized() {
        // §9.4 step 9: an item with no baseline gets the
        // synthesized baseline (its bottom margin edge). A is a
        // 20px-tall empty div (synthesized baseline 20); B is 16px
        // text with a definite height of 10px (baseline 12.8).
        // Line baseline = max(20, 12.8) = 20 -> B shifts down
        // 20 - 12.8 = 7.2px; A stays at 0.
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:flex;align-items:baseline;width:300px;height:60px\">\
             <div style=\"height:20px;width:10px\"></div>\
             <div style=\"font-size:16px;height:10px;width:10px\">a</div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.y, 0.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.y, 7.2);
    }

    #[test]
    fn m9_flex_auto_margin_single() {
        // §9.2: `margin-left: auto` absorbs all free space.
        // Container 300px, item 100px -> margin-left 200px, item
        // at x=200.
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:flex;width:300px\">\
             <div style=\"width:100px;height:10px;margin-left:auto\"></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.x, 200.0);
        approx(box_of(&tree, &doc, "div", 1).box_model.margin.left, 200.0);
    }

    #[test]
    fn m9_flex_auto_margins_both_sides_center() {
        // §9.2: two auto margins split the free space equally.
        // Container 300px, item 100px -> 100px each side.
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:flex;width:300px\">\
             <div style=\"width:100px;height:10px;margin-left:auto;margin-right:auto\"></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.x, 100.0);
    }

    #[test]
    fn m9_flex_auto_margin_beats_justify_content() {
        // §9.2: an auto margin absorbs free space before
        // justify-content, so `justify-content: center` is
        // ignored. Container 300px, two 50px items, first with
        // margin-right: auto -> free 200px goes to the margin;
        // item 2 sits at 50 + 200 = 250.
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:flex;width:300px;justify-content:center\">\
             <div style=\"width:50px;height:10px;margin-right:auto\"></div>\
             <div style=\"width:50px;height:10px\"></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.x, 0.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.x, 250.0);
    }

    #[test]
    fn m9_flex_auto_margin_column() {
        // §9.2 on the vertical axis: column container 200px tall,
        // item 50px with margin-top: auto -> item at y=150.
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:flex;flex-direction:column;height:200px;width:100px\">\
             <div style=\"width:50px;height:50px;margin-top:auto\"></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.y, 150.0);
    }

    #[test]
    fn m9_flex_align_content_normal_single_line() {
        // §9.4 step 12: a single line's cross size is the
        // container's definite cross size regardless of
        // align-content. Row container 200x100, align-content:
        // normal (default), one 20px item -> stretch makes it
        // 100px tall (align-items: stretch is the default too).
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:flex;width:200px;height:100px\">\
             <div style=\"width:50px\"></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.height, 100.0);
    }

    #[test]
    fn m9_flex_align_content_normal_multi_line_stretches() {
        // §9.4: `align-content: normal` behaves as stretch for
        // multi-line containers. 200x100 container, two wrapped
        // lines of items with no definite height -> each line
        // grows to 50px and the items stretch to fill it; the
        // second line starts at y=50.
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:flex;width:100px;height:100px;flex-wrap:wrap\">\
             <div style=\"width:60px\"></div>\
             <div style=\"width:60px\"></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.height, 50.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.y, 50.0);
    }

    #[test]
    fn m9_flex_column_stretch_to_container_width() {
        // §9.4 step 12 + §8.3: a column flex with definite width
        // stretches its items to the container width (M3 gave the
        // items their content width instead).
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:flex;flex-direction:column;width:100px\">\
             <div style=\"height:20px\"></div><div style=\"height:30px\"></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.width, 100.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.width, 100.0);
        approx(box_of(&tree, &doc, "div", 0).box_model.content.height, 50.0);
    }

    #[test]
    fn m9_flex_min_width_auto_long_word() {
        // §4.5: `min-width: auto` is the min-content size. A
        // 10-char word is 80px at 8px/char; the item's basis is
        // 20px and it does not grow, so without the floor it would
        // sit at 20px. With the floor it stays at 80px.
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:flex;width:100px\">\
             <div style=\"flex:0 1 20px;height:10px\">aaaaaaaaaa</div>\
             <div style=\"flex:0 0 10px;height:10px\"></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.width, 80.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.x, 80.0);
    }

    #[test]
    fn m9_flex_shrink_below_basis_with_gap() {
        // §9.7 + §9.2 (gap): container 200px, gap 10px, two items
        // basis 120 shrink 1. Overflow 50 (120+120+10-200) ->
        // each shrinks by 25 -> 95px each; item 2 at 95+10=105.
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:flex;width:200px;gap:10px\">\
             <div style=\"flex:1 1 120px;height:10px\"></div>\
             <div style=\"flex:1 1 120px;height:10px\"></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.width, 95.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.x, 105.0);
    }

    #[test]
    fn m9_flex_wrap_line_break_uses_hypothetical() {
        // §9.7 step 3: line breaking uses the hypothetical size
        // (basis clamped by min/max). Items basis 60 min-width
        // 80 -> hypothetical 80 each; container 150px: 80+80 >
        // 150, so the second item wraps. (With the raw basis 60,
        // both would have fit on one line.)
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:flex;width:150px;flex-wrap:wrap\">\
             <div style=\"flex:0 0 60px;min-width:80px;height:10px\"></div>\
             <div style=\"flex:0 0 60px;min-width:80px;height:10px\"></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.y, 0.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.y, 10.0);
    }

    #[test]
    fn m9_flex_two_freezes_in_one_line() {
        // §9.7: container 300px; A basis 100 grow 1 max 110; B
        // basis 100 grow 1 max 130; C basis 100 grow 1. Free 0?
        // No: 300 - 300 = 0 free... use container 360: free 60.
        // Round 1: +20 each -> A 120 > 110 (violation 10), B 120
        // ok, C 120 ok. Freeze A at 110 (smallest violation).
        // Round 2: free = 360 - 110 - 100 - 100 = 50, factors 2
        // -> +25 each -> B 125, C 125. Total 110+125+125 = 360.
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:flex;width:360px\">\
             <div style=\"flex:1 1 100px;max-width:110px;height:10px\"></div>\
             <div style=\"flex:1 1 100px;max-width:130px;height:10px\"></div>\
             <div style=\"flex:1 1 100px;height:10px\"></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.width, 110.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.width, 125.0);
        approx(box_of(&tree, &doc, "div", 3).box_model.content.width, 125.0);
    }

    #[test]
    fn m9_flex_align_self_baseline_overrides() {
        // §8.3: align-self: baseline on one item only. A is
        // 32px text (baseline 25.6), B is 16px text (baseline
        // 12.8) with align-self: baseline -> B shifts to 25.6 -
        // 12.8 = 12.8. (align-items is flex-start here, so only
        // B participates in baseline alignment.)
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:flex;width:300px;height:60px;align-items:flex-start\">\
             <div style=\"font-size:32px;height:40px\">a</div>\
             <div style=\"font-size:16px;height:20px;align-self:baseline\">b</div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.y, 0.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.y, 12.8);
    }

    /// FNV-1a 64 over a string (deterministic across runs; no
    /// dependency on `DefaultHasher`'s keying).
    fn fnv1a(s: &str) -> u64 {
        let mut h = 0xcbf29ce484222325u64;
        for b in s.as_bytes() {
            h ^= *b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        h
    }

    /// Deterministic serialization of a layout tree: display,
    /// position, content/border rects, baseline, line count, text.
    /// Used by the M11 equivalence proof — the hash must not move
    /// when only performance changes.
    fn dump_tree(node: &LayoutNode, depth: usize, out: &mut String) {
        let label = match &node.node {
            Some(n) => {
                let borrowed = n.borrow();
                format!(
                    "<{}>|{}|{}",
                    borrowed.tag_name().unwrap_or("?"),
                    borrowed.get_attribute("id").unwrap_or(""),
                    borrowed.get_attribute("class").unwrap_or("")
                )
            }
            None if node.text.is_some() => format!("(text {:?})", node.text.as_deref().unwrap_or("")),
            None if node.is_anonymous => "(anonymous)".to_string(),
            None => "(?)".to_string(),
        };
        let c = node.box_model.content;
        let b = node.border_box();
        out.push_str(&format!(
            "{depth}|{label}|{:?}|{:?}|c={:?},{:?},{:?},{:?}|b={:?},{:?},{:?},{:?}|bl={:?}|lines={}\n",
            node.display,
            node.position,
            c.x,
            c.y,
            c.width,
            c.height,
            b.x,
            b.y,
            b.width,
            b.height,
            node.baseline,
            node.lines.len()
        ));
        for child in &node.children {
            dump_tree(child, depth + 1, out);
        }
    }

    fn geometry_hash(html: &str) -> u64 {
        let (_doc, tree) = layout_html(html);
        let mut out = String::new();
        if let Some(root) = &tree.root {
            dump_tree(root, 0, &mut out);
        }
        fnv1a(&out)
    }

    fn article_markup(repeat: usize) -> String {
        let mut out = String::from("<!DOCTYPE html><html><head><title>Bench</title></head><body>");
        for i in 0..repeat {
            out.push_str(&format!(
                "<article><h2>Heading {i}</h2><p>Some <b>bold</b> and <a href=\"/x\">linked</a> text with &amp; entities.</p><ul><li>one</li><li>two</li></ul></article>"
            ));
        }
        out.push_str("</body></html>");
        out
    }

    fn gen_flex_items(n: usize) -> String {
        let mut out = String::from(
            "<body style=\"margin:0\"><div style=\"display:flex;flex-wrap:wrap;gap:8px;width:800px\">",
        );
        for i in 0..n {
            out.push_str(&format!(
                "<div style=\"flex:1 1 100px;max-width:150px;height:20px\">item {i}</div>"
            ));
        }
        out.push_str("</div></body>");
        out
    }

    fn gen_grid_10x10() -> String {
        let mut out = String::from(
            "<body style=\"margin:0\"><div style=\"display:grid;grid-template-columns:repeat(10, 1fr);grid-auto-rows:minmax(20px, auto);gap:4px;width:800px\">",
        );
        for i in 0..100 {
            out.push_str(&format!("<div style=\"height:20px\">cell {i}</div>"));
        }
        out.push_str("</div></body>");
        out
    }

    fn gen_flex_in_grid() -> String {
        let mut out = String::from(
            "<body style=\"margin:0\"><div style=\"display:grid;grid-template-columns:repeat(3, 1fr);gap:8px;width:800px\">",
        );
        for c in 0..9 {
            out.push_str("<div style=\"display:flex;gap:4px\">");
            for i in 0..4 {
                out.push_str(&format!("<div style=\"flex:1;height:16px\">c{c}i{i}</div>"));
            }
            out.push_str("</div>");
        }
        out.push_str("</div></body>");
        out
    }

    /// M11 equivalence proof (geometry): the hashes below were
    /// recorded from the pre-M11 code. A performance fix that
    /// changes any geometry is wrong — this test must stay green
    /// with these exact values.
    #[test]
    fn m11_geometry_hashes_unchanged() {
        let cases = [
            ("layout-1000", article_markup(70), 0x4ce347036db9a169u64),
            ("layout-10000", article_markup(700), 0x4b8561e050956a0du64),
            ("layout-block", article_markup(450), 0x8c6fc9f7a14434c7u64),
            ("layout-flex100", gen_flex_items(100), 0xbe223f555cf2551au64),
            ("layout-grid10x10", gen_grid_10x10(), 0xd91d7e71817466e3u64),
            ("layout-flex-in-grid", gen_flex_in_grid(), 0x096f805fbe8b3dbcu64),
        ];
        for (name, html, expected) in cases {
            let hash = geometry_hash(&html);
            eprintln!("m11 geometry hash {name} = {hash:#018x}");
            assert_eq!(hash, expected, "geometry hash moved for {name} — a performance fix changed layout output");
        }
    }

    /// M12 Fase A: the per-phase table is populated, partitions
    /// the pass, and probe layouts stay out of it.
    #[test]
    fn m12_phase_stats_partition_the_pass() {
        use crate::probe_stats::{phase_stats, reset_probe_stats};
        use std::time::Instant;
        // Block + inline + margin + one flex + one grid container.
        let html = "<body style=\"margin:0\"><div style=\"margin:10px\">hello world</div>\
             <div style=\"display:flex\"><div>flex item</div></div>\
             <div style=\"display:grid;grid-template-columns:1fr 1fr\"><div>cell</div><div>cell</div></div></body>";
        let doc = veyra_html::parse_document(html).document;
        let mut engine = StyleEngine::new();
        let styles = engine.compute(&doc);
        reset_probe_stats();
        let started = Instant::now();
        let _tree = layout_document(
            &doc,
            &styles,
            LayoutSize::new(800.0, 600.0),
            &FixedMeasurer(0.5),
        );
        let wall_ms = started.elapsed().as_secs_f64() * 1000.0;
        let stats = phase_stats();
        assert_eq!(stats.tree_build.calls, 1, "one tree build per document");
        assert_eq!(stats.layout.calls, 1, "one document pass per document");
        assert!(stats.block.calls > 0, "block formatting ran");
        assert!(stats.inline.calls > 0, "inline line breaking ran");
        assert!(stats.margin.calls > 0, "margin collapsing ran");
        assert_eq!(stats.flex.calls, 1, "one flex container");
        assert_eq!(stats.grid.calls, 1, "one grid container");
        // Exclusive phases partition the pass: their sum is the
        // pass time (within timer overhead).
        let total = stats.total_millis();
        assert!(total > 0.0, "phases recorded time");
        assert!(
            total <= wall_ms + 5.0,
            "phase sum {total:.2} ms exceeds wall {wall_ms:.2} ms — phases double-count"
        );
    }

    /// M14 Part B: the margin sub-phases partition the Margin
    /// work — resolve fires once per collapsed-margin call and
    /// walk fires whenever the call reaches the walk section.
    /// Asserted on CALL COUNTS (deterministic), not wall time:
    /// a wall-time comparison flaked under parallel test load
    /// (a descheduled thread inflated the exclusive Margin
    /// figure to 56 ms in one run). The ms partition lives in
    /// the bench: `PERFORMANCE_EVALUATION.md` §10
    /// (resolve+walk = 72% of margin-attributed time).
    #[test]
    fn margin_subphases_partition() {
        use crate::probe_stats::{phase_stats, reset_probe_stats};
        // 50 nested blocks with collapsing margins (parent/child
        // + sibling collapse, top and bottom).
        let mut html = String::from("<body style=\"margin:0\">");
        for i in 0..50 {
            html.push_str(&format!(
                "<div style=\"margin:20px 0\"><div style=\"margin:15px 0\">block {i}</div></div>"
            ));
        }
        html.push_str("</body>");
        let doc = veyra_html::parse_document(&html).document;
        let mut engine = StyleEngine::new();
        let styles = engine.compute(&doc);
        reset_probe_stats();
        let _tree = layout_document(
            &doc,
            &styles,
            LayoutSize::new(800.0, 600.0),
            &FixedMeasurer(0.5),
        );
        let stats = phase_stats();
        // Call-count partition (deterministic — no wall-clock
        // involved, so parallel-test load cannot flake it):
        // every `collapsed_*` call creates exactly one Margin
        // timer and exactly one MarginResolve timer (both at
        // the top of the function), and the walk timer is
        // created whenever the call reaches the walk section
        // (no BFC / border / padding early return).
        assert!(stats.margin.calls > 0, "margin collapsing ran");
        assert_eq!(
            stats.margin_resolve.calls, stats.margin.calls,
            "one resolve timer per collapsed-margin call"
        );
        assert!(
            stats.margin_walk.calls > 0,
            "walk sub-phase ran"
        );
        assert!(
            stats.margin_walk.calls <= stats.margin.calls,
            "walk calls cannot exceed margin calls"
        );
        // The WALL-TIME partition (resolve+walk = 72% of the
        // margin-attributed time on layout-10000) is bench
        // evidence, not a unit assertion: `PhaseTimer` measures
        // wall time, and a descheduled thread under parallel
        // test load inflates whichever phase is active.
        // See `PERFORMANCE_EVALUATION.md` §10.
    }

    /// M14 Part B: the inline sub-phases partition the Inline
    /// work — setup fires twice per `layout_inline` call
    /// (setup + tail), atomic / segmentation / line-breaking /
    /// alignment once each, measurement many times.
    /// Asserted on CALL COUNTS (deterministic), not wall time:
    /// a wall-time share flaked across runs (6.2% vs 20.0%
    /// in debug — the inline WORK time varies 4x with machine
    /// load while the per-call timer overhead is stable).
    ///
    /// FINDING (M14, deviation from the plan's "~0"
    /// expectation): the exclusive Inline remainder does NOT
    /// drop to ~0 in wall time. In release it is 6.15 ms/run
    /// on layout-10000 (19.3% of the 31.78 ms/run inline
    /// total) while setup+atomic together are only 1.57
    /// ms/run -- the remainder was never setup/atomic work.
    /// It is the nested-`PhaseTimer` overhead itself: 6 timer
    /// creations/drops per `layout_inline` call (~2.2 us/call
    /// in release), which lands in the enclosing Inline phase
    /// by construction. The release numbers are documented in
    /// `PERFORMANCE_EVALUATION.md` §10.
    #[test]
    fn inline_remainder_near_zero() {
        use crate::probe_stats::{phase_stats, reset_probe_stats};
        let html = article_markup(70);
        let doc = veyra_html::parse_document(&html).document;
        let mut engine = StyleEngine::new();
        let styles = engine.compute(&doc);
        reset_probe_stats();
        let _tree = layout_document(
            &doc,
            &styles,
            LayoutSize::new(800.0, 600.0),
            &FixedMeasurer(0.5),
        );
        let stats = phase_stats();
        assert!(stats.inline.calls > 0, "inline ran");
        assert_eq!(
            stats.inline_setup.calls,
            2 * stats.inline.calls,
            "setup fires twice per layout_inline call (setup + tail)"
        );
        assert_eq!(
            stats.inline_atomic.calls, stats.inline.calls,
            "one atomic timer per layout_inline call"
        );
        assert_eq!(
            stats.inline_segmentation.calls, stats.inline.calls,
            "one segmentation timer per layout_inline call"
        );
        assert_eq!(
            stats.inline_line_breaking.calls, stats.inline.calls,
            "one line-breaking timer per layout_inline call"
        );
        assert_eq!(
            stats.inline_alignment.calls, stats.inline.calls,
            "one alignment timer per layout_inline call"
        );
        assert!(
            stats.inline_measurement.calls > stats.inline.calls,
            "measurement fires many times per call (words + baselines + strut)"
        );
    }

    /// M18 Fase 1: the tree-build sub-buckets partition the
    /// tree-build phase. Asserted on CALL COUNTS (deterministic
    /// for this fixture) and on the wall-time partition
    /// (timed buckets are disjoint sub-regions of the build,
    /// so their sum cannot exceed the phase total).
    ///
    /// The layout runs 7 times after the reset (bench
    /// discipline — M14 lesson: a single debug pass under
    /// parallel test load flakes wall-time assertions, while
    /// 7-pass sums are stable).
    ///
    /// Fixture arithmetic (article_markup(700), no whitespace
    /// text nodes): 5,600 text nodes per pass (8/article: h2
    /// + 5 in `<p>` + 2 in `<li>`), 5,602 containers (html +
    /// body + 8/article), 5,602 elements reached by
    /// `collect_raw_children` (body + head — head is
    /// `display:none`, so its subtree is skipped — + 8/article;
    /// `<html>` itself is built directly, `<title>` is never
    /// visited), 1 style-index rebuild per pass.
    #[test]
    fn m18_tree_build_subcounters_partition() {
        use crate::probe_stats::{phase_stats, reset_probe_stats, sub_stats};
        let html = article_markup(700);
        let doc = veyra_html::parse_document(&html).document;
        let mut engine = StyleEngine::new();
        let styles = engine.compute(&doc);
        reset_probe_stats();
        for _ in 0..7 {
            let _tree = layout_document(
                &doc,
                &styles,
                LayoutSize::new(800.0, 600.0),
                &FixedMeasurer(0.5),
            );
        }
        let phases = phase_stats();
        let sub = sub_stats();
        assert_eq!(sub.tree_style_index.calls, 7, "one style-index rebuild per pass");
        assert_eq!(sub.tree_text_convert.calls, 7 * 5_600, "one text-convert per text node");
        assert_eq!(sub.tree_children_clone.calls, 7 * 5_602, "one children-clone per container");
        assert_eq!(sub.tree_tag_lower, 7 * 5_602, "one tag-lowercase per element visited");
        assert!(sub.tree_style_index.nanos > 0, "style-index timed");
        assert!(sub.tree_text_convert.nanos > 0, "text-convert timed");
        assert!(sub.tree_children_clone.nanos > 0, "children-clone timed");
        assert!(
            sub.tree_timed_millis() <= phases.tree_build.millis(),
            "tree buckets partition the tree-build phase: timed {:.2} <= phase {:.2}",
            sub.tree_timed_millis(),
            phases.tree_build.millis()
        );
    }

    /// M18 Fase 1: the segmentation sub-buckets partition the
    /// segmentation phase. Call counts are deterministic for
    /// this fixture; the wall-time partition is asserted within
    /// a ±20% band, NOT as `sum <= total` — DEVIATION from the
    /// plan's literal assertion: the two timed buckets
    /// over-count the phase by ~5–6% in release (probe
    /// overhead, ~74 ns per sub-timer pair — see
    /// `PERFORMANCE_EVALUATION.md` §14). A wildly
    /// double-counting or broken timer would blow the band.
    /// The layout runs 7 times after the reset (bench
    /// discipline — M14 lesson: a single debug pass under
    /// parallel test load flakes wall-time assertions).
    ///
    /// Fixture arithmetic (article_markup(700)): one
    /// `tokenize_text` per text node (5,600/pass); recursion
    /// timers 6/article/pass — top-level loops for `<h2>`,
    /// `<p>`, `<li>`, `<li>` (4) + recursion loops for `<b>`,
    /// `<a>` (2); placeholder replaces 10/article/pass —
    /// top-level loop iterations (h2:1 + p:5 + li:1 + li:1 = 8)
    /// + recursion iterations (b:1 + a:1 = 2); atoms
    /// 20/article/pass (h2:3 + p:15 + li:1 + li:1);
    /// `is_replaced` calls 2/article/pass (`<b>`, `<a>` — the
    /// only nodes reaching the atomic branch via
    /// `collect_atoms`).
    #[test]
    fn m18_segmentation_subcounters_partition() {
        use crate::probe_stats::{phase_stats, reset_probe_stats, sub_stats};
        let html = article_markup(700);
        let doc = veyra_html::parse_document(&html).document;
        let mut engine = StyleEngine::new();
        let styles = engine.compute(&doc);
        reset_probe_stats();
        for _ in 0..7 {
            let _tree = layout_document(
                &doc,
                &styles,
                LayoutSize::new(800.0, 600.0),
                &FixedMeasurer(0.5),
            );
        }
        let phases = phase_stats();
        let sub = sub_stats();
        assert_eq!(sub.seg_tokenize.calls, 7 * 5_600, "one tokenize per text node");
        assert_eq!(sub.seg_tokenize.calls, sub.tree_text_convert.calls, "tokenize and text-convert count the same text nodes");
        assert_eq!(sub.seg_recursion.calls, 7 * 4_200, "6 recursion timers per article");
        assert_eq!(sub.seg_atom_path_clone, 7 * 14_000, "one path clone per atom built");
        assert_eq!(sub.seg_is_replaced_lower, 7 * 1_400, "one is_replaced call per <b>/<a>");
        assert_eq!(sub.seg_placeholder_replace, 7 * 7_000, "one placeholder replace per loop iteration");
        assert!(sub.seg_tokenize.nanos > 0, "tokenize timed");
        assert!(sub.seg_recursion.nanos > 0, "recursion timed");
        let seg_total = phases.inline_segmentation.millis();
        let seg_timed = sub.seg_timed_millis();
        assert!(
            (seg_timed - seg_total).abs() <= 0.20 * seg_total,
            "seg buckets partition the phase within probe noise: timed {:.2} vs phase {:.2}",
            seg_timed,
            seg_total
        );
    }

    /// M19 Fase 1: the residual sub-buckets partition the
    /// tree-build residual. Call counts are deterministic
    /// for this fixture; the wall-time partition is asserted
    /// within a ±20% band, NOT as `sum <= total` — the M18
    /// seg lesson: sub-timers over-count (probe overhead).
    /// The layout runs 7 times after the reset (bench
    /// discipline — M14 lesson: a single debug pass under
    /// parallel test load flakes wall-time assertions).
    ///
    /// Fixture arithmetic (article_markup(700)): 5,602
    /// element children visited per pass (html's children
    /// head + body, 700 articles, 2,100 h2/p/ul, 1,400
    /// `<b>`/`<a>`, 1,400 `<li>`); 5,600 text nodes; 11,202
    /// loop iterations in `collect_raw_children`.
    /// - `resid_style_lookup_collect`: one per element
    ///   child (5,602).
    /// - `resid_style_lookup_build` and
    ///   `resid_style_resolves`: one per `build_element`
    ///   call (5,603 = root + 5,602 children; the
    ///   `display:none` `<head>` counts — `style_for` and
    ///   the display check run before the early return).
    /// - `resid_node_build` and `resid_wrap`: one per
    ///   built element (5,602 = 5,603 − `<head>`, which
    ///   returns before node construction).
    /// - `resid_borrow`: 11,202 per-child borrows + 5,602
    ///   img-check borrows = 16,804.
    /// - `resid_node_push`: one per element built (5,602;
    ///   text-leaf pushes live inside `TreeTextConvert`).
    #[test]
    fn m19_residual_subcounters_partition() {
        use crate::probe_stats::{phase_stats, reset_probe_stats, sub_stats};
        let html = article_markup(700);
        let doc = veyra_html::parse_document(&html).document;
        let mut engine = StyleEngine::new();
        let styles = engine.compute(&doc);
        reset_probe_stats();
        for _ in 0..7 {
            let _tree = layout_document(
                &doc,
                &styles,
                LayoutSize::new(800.0, 600.0),
                &FixedMeasurer(0.5),
            );
        }
        let phases = phase_stats();
        let sub = sub_stats();
        assert_eq!(
            sub.resid_style_lookup_collect.calls,
            7 * 5_602,
            "one collect-site style lookup per element child"
        );
        assert_eq!(
            sub.resid_style_lookup_build.calls,
            7 * 5_603,
            "one build-site style lookup per build_element call"
        );
        assert_eq!(
            sub.resid_style_resolves.calls,
            7 * 5_603,
            "one resolves timer per build_element call"
        );
        assert_eq!(
            sub.resid_node_build.calls,
            7 * 5_602,
            "one node-build timer per built element"
        );
        assert_eq!(
            sub.resid_wrap.calls, 7 * 5_602,
            "one wrap timer per built element's build_children"
        );
        assert_eq!(
            sub.resid_borrow,
            7 * 16_804,
            "one borrow per child visited + one per img check"
        );
        assert_eq!(
            sub.resid_node_push,
            7 * 5_601,
            "one node push per built element except the root (returned, not pushed)"
        );
        assert!(sub.resid_style_lookup_collect.nanos > 0, "collect lookup timed");
        assert!(sub.resid_style_lookup_build.nanos > 0, "build lookup timed");
        assert!(sub.resid_style_resolves.nanos > 0, "resolves timed");
        assert!(sub.resid_node_build.nanos > 0, "node build timed");
        assert!(sub.resid_wrap.nanos > 0, "wrap timed");
        let tree_total = phases.tree_build.millis();
        let tree_timed = sub.tree_timed_millis() + sub.resid_timed_millis();
        // DEVIATION from the plan's literal "±20% band": the
        // residual buckets do NOT partition the residual by
        // construction (unlike M18 segmentation, whose two
        // buckets cover the phase by design). The
        // residual-of-residual is real measured work —
        // borrows, img checks, the `display:contents`
        // splice, loop overhead — so the correct structural
        // assertion is the M18 tree pattern (parts ≤ whole),
        // plus a positive remainder. See §15.7.
        assert!(
            tree_timed <= tree_total,
            "tree buckets partition tree-build: timed {:.2} <= phase {:.2}",
            tree_timed,
            tree_total
        );
        assert!(
            tree_total - tree_timed > 0.0,
            "residual-of-residual is positive: there is real unbucketed work"
        );
    }

    /// M20 Fase 1: the segmentation sub-counters partition the
    /// phase. Exact counts (7 passes of the 700-article
    /// fixture — per run: 5,600 text runs, 1,400 inline
    /// containers (`<b>` + `<a>` per article), 7,000
    /// `collect_atoms` calls (5,600 text nodes + 1,400 inline
    /// elements), 7,000 placeholder replaces (5,600 top-level
    /// loop iterations + 1,400 recursion iterations), 14,000
    /// atoms built, 1,400 `is_replaced` checks; the fixture
    /// has no atomic atoms, so `seg_atomic_push` is 0).
    /// Partition: the four timed seg buckets sum within a
    /// ±20% band of the segmentation total (M18 seg lesson:
    /// sub-timers over-count, so `sum ≤ total` is the wrong
    /// assertion; the band also absorbs the probe
    /// bookkeeping that lands in the phase total but
    /// outside every bucket, M19 §15.2).
    #[test]
    fn segmentation_subcounters_partition() {
        use crate::probe_stats::{phase_stats, reset_probe_stats, sub_stats};
        let html = article_markup(700);
        let doc = veyra_html::parse_document(&html).document;
        let mut engine = StyleEngine::new();
        let styles = engine.compute(&doc);
        reset_probe_stats();
        for _ in 0..7 {
            let _tree = layout_document(
                &doc,
                &styles,
                LayoutSize::new(800.0, 600.0),
                &FixedMeasurer(0.5),
            );
        }
        let phases = phase_stats();
        let sub = sub_stats();
        assert_eq!(
            sub.seg_char_scan.calls,
            7 * 5_600,
            "one char-scan timer per text run"
        );
        assert_eq!(
            sub.seg_frames.calls,
            7 * 1_400,
            "one frames timer per inline container (<b> + <a> per article)"
        );
        assert_eq!(
            sub.seg_prologue,
            7 * 7_000,
            "one prologue count per collect_atoms call"
        );
        assert_eq!(
            sub.seg_atomic_push, 0,
            "the article fixture has no atomic atoms (no inline-block / replaced / block children in inline contexts)"
        );
        assert_eq!(
            sub.seg_placeholder_replace,
            7 * 7_000,
            "one placeholder replace per loop iteration (top-level + recursion)"
        );
        assert_eq!(
            sub.seg_atom_path_clone,
            7 * 14_000,
            "one atom-path clone per atom built"
        );
        assert_eq!(
            sub.seg_is_replaced_lower,
            7 * 1_400,
            "one is_replaced check per inline element"
        );
        assert!(sub.seg_char_scan.nanos > 0, "char-scan timed");
        assert!(sub.seg_frames.nanos > 0, "frames timed");
        assert!(sub.seg_tokenize.nanos > 0, "tokenize timed");
        assert!(sub.seg_recursion.nanos > 0, "recursion timed");
        let seg_total = phases.inline_segmentation.millis();
        let seg_timed = sub.seg_timed_millis();
        assert!(
            (seg_timed - seg_total).abs() <= 0.20 * seg_total,
            "seg buckets partition segmentation within probe noise: timed {seg_timed:.2} vs phase {seg_total:.2}"
        );
    }

    /// M12 Fase A: probe layouts (grid10x10 runs 100 of them)
    /// must not inflate the phase table — the grid container is
    /// one Grid call, not 101.
    #[test]
    fn m12_probe_layouts_stay_out_of_phases() {
        use crate::probe_stats::{phase_stats, probe_stats, reset_probe_stats};
        // NOTE (M14): the shared gen_grid_10x10 fixture can no
        // longer be used here — its items all have `height:20px`,
        // so the M12 Fase C probe skip answers every item without
        // a probe layout and `probes.layouts` is 0. This test's
        // premise is "the fixture runs probe layouts", so it uses
        // auto-height items (no `height` at all), which must
        // still probe. The old version passed in full-suite runs
        // only because the probe counters are process-wide and
        // other concurrently-running tests incremented them.
        let mut html = String::from(
            "<body style=\"margin:0\"><div style=\"display:grid;grid-template-columns:repeat(10, 1fr);grid-auto-rows:minmax(20px, auto);gap:4px;width:800px\">",
        );
        for i in 0..100 {
            html.push_str(&format!("<div>cell {i}</div>"));
        }
        html.push_str("</div></body>");
        let doc = veyra_html::parse_document(&html).document;
        let mut engine = StyleEngine::new();
        let styles = engine.compute(&doc);
        reset_probe_stats();
        let _tree = layout_document(
            &doc,
            &styles,
            LayoutSize::new(800.0, 600.0),
            &FixedMeasurer(0.5),
        );
        let probes = probe_stats();
        assert!(probes.layouts > 0, "this fixture runs probe layouts");
        let stats = phase_stats();
        assert_eq!(
            stats.grid.calls, 1,
            "one grid container — probe layouts must not add Grid calls"
        );
    }

    // --- M55: intrinsic form-control size -------------------------
    //
    // FixedMeasurer(0.5) at 16px: ch = measure_text("0") = 8px,
    // line-height = 16 * 1.2 = 19.2px. Every number below is a
    // VEYRA number (M55 §0) — derived from Veyra's own measurer,
    // never Chrome's pixels.
    //
    // NOTE (deviation from the plan's §3 gloss): the plan says a
    // select's width is its LONGEST option. It is not — Veyra
    // lays the options out inline on one line, so the
    // preferred (max-content) width is the SUM of the option
    // widths. The Step 0 probe proves it: "one" (3ch = 24) +
    // "longer option text" (18ch = 144) = 168, exactly the
    // probed select width; the longest alone would be 144.
    // The milestone requirement is "select keeps its current
    // behaviour" — so the test pins the sum (168), and the
    // width rule itself is untouched by M55.

    fn form_fixture() -> (Document, LayoutTree) {
        layout_html(
            "<body style=\"margin:0\">\
             <input id=\"inp\">\
             <input id=\"s10\" size=\"10\">\
             <input id=\"s0\" size=\"0\">\
             <input id=\"sabc\" size=\"abc\">\
             <input id=\"cb\" type=\"checkbox\">\
             <input id=\"rb\" type=\"radio\">\
             <input id=\"sub\" type=\"submit\" value=\"Go\">\
             <input id=\"sub2\" type=\"submit\">\
             <input id=\"res\" type=\"reset\">\
             <input id=\"cssw\" style=\"width:100px\">\
             <textarea id=\"ta\"></textarea>\
             <textarea id=\"ta2\" cols=\"10\" rows=\"3\"></textarea>\
             <textarea id=\"ta3\">hello</textarea>\
             <textarea id=\"tah\" style=\"height:50px\"></textarea>\
             <button id=\"b0\"></button>\
             <button id=\"b1\">Btn</button>\
             <select id=\"sel\"><option>one</option><option>longer option text</option></select>\
             <select id=\"sel3\" size=\"3\"><option>one</option><option>longer option text</option></select>\
             <select id=\"selm\" multiple><option>one</option><option>longer option text</option></select>\
             <input id=\"hid\" type=\"hidden\">\
             </body>",
        )
    }

    fn size_of(tree: &LayoutTree, doc: &Document, tag: &str, idx: usize) -> (f32, f32) {
        let b = box_of(tree, doc, tag, idx);
        (
            b.box_model.content.width,
            b.box_model.content.height,
        )
    }

    #[test]
    fn m55_text_input_intrinsic_size() {
        let (doc, tree) = form_fixture();
        // ch = 8px at 16px with FixedMeasurer(0.5).
        let ch = 8.0f32;
        let lh = 19.2f32;
        // Unstyled text input: 20ch x 1 line.
        assert_eq!(size_of(&tree, &doc, "input", 0), (20.0 * ch, lh));
        // size=10: 10ch x 1 line.
        assert_eq!(size_of(&tree, &doc, "input", 1), (10.0 * ch, lh));
        // size=0 / size=abc: invalid -> default 20ch.
        assert_eq!(size_of(&tree, &doc, "input", 2), (20.0 * ch, lh));
        assert_eq!(size_of(&tree, &doc, "input", 3), (20.0 * ch, lh));
        // Checkbox / radio: 13x13.
        assert_eq!(size_of(&tree, &doc, "input", 4), (13.0, 13.0));
        assert_eq!(size_of(&tree, &doc, "input", 5), (13.0, 13.0));
        // Submit with value="Go": label width x 1 line.
        assert_eq!(size_of(&tree, &doc, "input", 6), (2.0 * ch, lh));
        // Submit without value: "Submit" (6ch) x 1 line.
        assert_eq!(size_of(&tree, &doc, "input", 7), (6.0 * ch, lh));
        // Reset without value: "Reset" (5ch) x 1 line.
        assert_eq!(size_of(&tree, &doc, "input", 8), (5.0 * ch, lh));
        // CSS width wins over intrinsic.
        assert_eq!(size_of(&tree, &doc, "input", 9).0, 100.0);
    }

    #[test]
    fn m55_textarea_intrinsic_size() {
        let (doc, tree) = form_fixture();
        let ch = 8.0f32;
        let lh = 19.2f32;
        // Unstyled textarea: 20ch x 2 lines.
        assert_eq!(size_of(&tree, &doc, "textarea", 0), (20.0 * ch, 2.0 * lh));
        // cols=10 rows=3: 10ch x 3 lines.
        assert_eq!(size_of(&tree, &doc, "textarea", 1), (10.0 * ch, 3.0 * lh));
        // Text content does NOT widen it or add rows: still
        // 20ch x 2 lines (the text lays out inside the box).
        assert_eq!(size_of(&tree, &doc, "textarea", 2), (20.0 * ch, 2.0 * lh));
        // CSS height wins over intrinsic (width stays intrinsic).
        let (w, h) = size_of(&tree, &doc, "textarea", 3);
        assert_eq!(w, 20.0 * ch);
        assert_eq!(h, 50.0);
    }

    #[test]
    fn m55_button_and_select_intrinsic_size() {
        let (doc, tree) = form_fixture();
        let ch = 8.0f32;
        let lh = 19.2f32;
        // Empty button: 2ch x 1 line (was a zero box).
        assert_eq!(size_of(&tree, &doc, "button", 0), (2.0 * ch, lh));
        // Button with text: unchanged, sizes to its content.
        assert_eq!(size_of(&tree, &doc, "button", 1), (3.0 * ch, lh));
        // Select: width is the SUM of the option widths
        // (24 + 144 = 168 — see the note above), height 1 line.
        assert_eq!(size_of(&tree, &doc, "select", 0), (168.0, lh));
        // size=3: same width, 3 lines tall.
        assert_eq!(size_of(&tree, &doc, "select", 1), (168.0, 3.0 * lh));
        // multiple (no size): same width, 4 lines tall.
        assert_eq!(size_of(&tree, &doc, "select", 2), (168.0, 4.0 * lh));
    }

    #[test]
    fn m55_hidden_input_has_no_box() {
        let (doc, tree) = form_fixture();
        // The UA sheet hides `input[type=hidden]`: no layout box
        // at all (index 10 is the hidden input in DOM order).
        assert!(
            tree.find_by_node(&el(&doc, "input", 10)).is_none(),
            "hidden input must not have a layout box"
        );
        // ...while its visible siblings do.
        assert!(tree.find_by_node(&el(&doc, "input", 0)).is_some());
    }

    #[test]
    fn m55_ua_sheet_gives_controls_inline_block() {
        // The UA rules behind the sizes above: input/textarea/
        // select are inline-block, hidden inputs are display:none.
        let html =
            "<html><head></head><body><input id=\"i\"><textarea id=\"t\"></textarea>\
             <select id=\"s\"></select><input id=\"h\" type=\"hidden\"></body></html>";
        let doc = veyra_html::parse_document(html).document;
        let mut engine = StyleEngine::new();
        let styles = engine.compute(&doc);
        let display_of = |id: &str| {
            let node = doc
                .get_element_by_id(id)
                .unwrap_or_else(|| panic!("no #{id}"));
            styles
                .get(&node)
                .and_then(|s| s.get(veyra_style::PropertyId::Display))
                .map(|v| v.to_css())
                .unwrap_or_default()
        };
        assert_eq!(display_of("i"), "inline-block");
        assert_eq!(display_of("t"), "inline-block");
        assert_eq!(display_of("s"), "inline-block");
        assert_eq!(display_of("h"), "none");
    }
}
