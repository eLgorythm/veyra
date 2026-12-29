//! CSS Anchor Positioning Tier 1 layout resolution (M266).
//!
//! Runs as a post-layout pass over the finished tree (after
//! relative shifts): the anchor element's border box is only
//! known once normal layout is done, and the anchored
//! (absolutely positioned / fixed) element was provisionally
//! laid out with its `anchor()` / `anchor-size()` values
//! unresolved (they resolve to `None` = auto in the normal
//! pass) and `position-area` ignored. This pass finds every
//! anchored element, resolves its insets / size / area
//! against the anchor's final border box, re-lays out its
//! subtree at the resolved content size, and shifts it to
//! the resolved position. Paint and hit-testing read the
//! same tree, so they follow for free.
//!
//! Tier 1 scope: `anchor-name` registry (last acceptable
//! element in tree order wins a duplicate name; an anchor
//! may not be the positioned element or its descendant),
//! `position-anchor` (named / auto-implicit / none),
//! implicit popover anchor via the `popovertarget` invoker,
//! `anchor()` in inset properties (incl. inside `calc()`,
//! percentage sides, inside/outside, fallback),
//! `anchor-size()` in sizing properties (incl. `calc()`),
//! and `position-area` with the spec default alignment.
//! Parked: `position-try-fallbacks`, `anchor-scope`, scroll
//! compensation, anchor visibility, `showPopover({source})`
//! implicit anchor, logical writing modes other than
//! horizontal-tb LTR.

use veyra_css::anchor::{
    contains_anchor_fn, parse_anchor_fn, parse_anchor_name, parse_anchor_size_fn,
    parse_position_anchor, parse_position_area, substitute_anchor_fns, AnchorSide, AreaSpan,
    PositionAnchor,
};
use veyra_css::{CssValue, LengthUnit};
use veyra_style::PropertyId;

use crate::geometry::{LayoutPoint, LayoutRect};
use crate::layout::{
    apply_relative_shifts, compute_overflow, layout_node, node_at_path_mut, Cb, LayoutConstraints,
    LayoutContext,
};
use crate::lengths::{resolve_font_size, resolve_font_weight, resolve_length, style_keyword};
use crate::tree::{LayoutNode, Position};

/// Style properties that may carry anchor functions Tier 1.
const ANCHOR_PROPS: [PropertyId; 10] = [
    PropertyId::Top,
    PropertyId::Right,
    PropertyId::Bottom,
    PropertyId::Left,
    PropertyId::Width,
    PropertyId::Height,
    PropertyId::MinWidth,
    PropertyId::MaxWidth,
    PropertyId::MinHeight,
    PropertyId::MaxHeight,
];

fn is_anchored(node: &LayoutNode) -> bool {
    if !matches!(node.position, Position::Absolute | Position::Fixed) {
        return false;
    }
    if let Some(v) = node.style.get(PropertyId::PositionArea) {
        if matches!(parse_position_area(v), Some(Some(_))) {
            return true;
        }
    }
    ANCHOR_PROPS.iter().any(|p| {
        node.style
            .get(p.clone())
            .is_some_and(|v| contains_anchor_fn(v, "anchor") || contains_anchor_fn(v, "anchor-size"))
    })
}

struct Registry {
    /// (name, path) in tree order.
    named: Vec<(String, Vec<usize>)>,
    /// popover element id -> invoker path (first invoker).
    invokers: Vec<(String, Vec<usize>)>,
    /// Anchored element paths in tree order.
    targets: Vec<Vec<usize>>,
}

fn collect(node: &LayoutNode, path: &mut Vec<usize>, reg: &mut Registry) {
    if let Some(v) = node.style.get(PropertyId::AnchorName) {
        if let Some(names) = parse_anchor_name(v) {
            for name in names {
                reg.named.push((name, path.clone()));
            }
        }
    }
    if let Some(dom) = &node.node {
        let borrowed = dom.borrow();
        if let Some(id) = borrowed.get_attribute("popovertarget") {
            if !id.is_empty() && !reg.invokers.iter().any(|(i, _)| i == id) {
                reg.invokers.push((id.to_string(), path.clone()));
            }
        }
    }
    if is_anchored(node) {
        reg.targets.push(path.clone());
    }
    for (i, child) in node.children.iter().enumerate() {
        path.push(i);
        collect(child, path, reg);
        path.pop();
    }
}

fn node_at_path<'a>(node: &'a LayoutNode, path: &[usize]) -> Option<&'a LayoutNode> {
    let mut cur = node;
    for &i in path {
        cur = cur.children.get(i)?;
    }
    Some(cur)
}

/// Fresh per-target context: containing block (nearest
/// positioned ancestor's padding box, viewport for fixed /
/// no positioned ancestor) and the parent font chain,
/// recomputed at resolution time because an earlier anchored
/// ancestor may have moved.
fn target_context(
    root: &LayoutNode,
    path: &[usize],
    ctx: &LayoutContext,
) -> (LayoutRect, f32, u16) {
    let viewport = LayoutRect::new(0.0, 0.0, ctx.viewport.width, ctx.viewport.height);
    let mut cb = viewport;
    let mut font = 16.0f32;
    let mut weight = 400u16;
    let mut cur = root;
    // Root's own font feeds its children.
    let root_font = resolve_font_size(&root.style, 16.0, ctx.root_font_size);
    let root_weight = resolve_font_weight(&root.style, 400);
    if path.is_empty() {
        return (cb, font, weight);
    }
    font = root_font;
    weight = root_weight;
    for (depth, &i) in path.iter().enumerate() {
        if cur.position != Position::Static {
            cb = cur.box_model.padding_box();
        }
        let Some(child) = cur.children.get(i) else {
            break;
        };
        if depth + 1 < path.len() {
            font = resolve_font_size(&child.style, font, ctx.root_font_size);
            weight = resolve_font_weight(&child.style, weight);
        }
        cur = child;
    }
    if cur.position == Position::Fixed {
        cb = viewport;
    }
    (cb, font, weight)
}

struct Resolver<'a> {
    root: &'a LayoutNode,
    reg: &'a Registry,
    target_path: &'a [usize],
    default_anchor: Option<Vec<usize>>,
    cb: LayoutRect,
    font_size: f32,
    root_font_size: f32,
    viewport: crate::geometry::LayoutSize,
}

impl Resolver<'_> {
    fn anchor_rect(&self, name: Option<&str>) -> Option<LayoutRect> {
        let path = match name {
            Some(n) => self
                .reg
                .named
                .iter()
                .rev()
                .find(|(candidate, p)| {
                    candidate == n
                        && p.as_slice() != self.target_path
                        && !p.starts_with(self.target_path)
                })
                .map(|(_, p)| p.clone())?,
            None => self.default_anchor.clone()?,
        };
        node_at_path(self.root, &path).map(|n| n.border_box())
    }

    /// Resolve one style property to px with anchor functions
    /// substituted. `None` = auto / unresolvable / invalid
    /// axis. `vertical` picks the axis for percentage sides
    /// and the empty `anchor-size()` dimension.
    fn resolve_prop(&self, node: &LayoutNode, prop: PropertyId, vertical: bool) -> Option<f32> {
        let value = node.style.get(prop.clone())?;
        if matches!(value, CssValue::Keyword(k) if k == "auto" || k == "none") {
            return None;
        }
        let pct_base = if vertical { self.cb.height } else { self.cb.width };
        let substituted = substitute_anchor_fns(value, &mut |f| {
            self.resolve_anchor_fn(f, &prop, vertical, pct_base)
                .map(|px| CssValue::Length(px as f64, LengthUnit::Px))
        });
        if contains_anchor_fn(&substituted, "anchor")
            || contains_anchor_fn(&substituted, "anchor-size")
        {
            return None;
        }
        resolve_length(
            &substituted,
            self.font_size,
            self.root_font_size,
            self.viewport,
            Some(pct_base),
        )
    }

    fn resolve_anchor_fn(
        &self,
        f: &CssValue,
        prop: &PropertyId,
        vertical: bool,
        pct_base: f32,
    ) -> Option<f32> {
        if let Some(anchor) = parse_anchor_fn(f) {
            let Some(rect) = self.anchor_rect(anchor.name.as_deref()) else {
                return anchor.fallback.as_ref().and_then(|fb| {
                    self.resolve_fallback(fb, prop, vertical, pct_base)
                });
            };
            let coord = side_coordinate(anchor.side, rect, prop, vertical)?;
            return Some(match prop {
                PropertyId::Top => coord - self.cb.y,
                PropertyId::Bottom => self.cb.bottom() - coord,
                PropertyId::Left => coord - self.cb.x,
                PropertyId::Right => self.cb.right() - coord,
                _ => return None,
            });
        }
        if let Some(size) = parse_anchor_size_fn(f) {
            let Some(rect) = self.anchor_rect(size.name.as_deref()) else {
                return size.fallback.as_ref().and_then(|fb| {
                    self.resolve_fallback(fb, prop, vertical, pct_base)
                });
            };
            return Some(match size.dimension.as_str() {
                "width" | "inline" | "self-inline" => rect.width,
                "height" | "block" | "self-block" => rect.height,
                "" => {
                    if vertical {
                        rect.height
                    } else {
                        rect.width
                    }
                }
                _ => return None,
            });
        }
        None
    }

    fn resolve_fallback(
        &self,
        fb: &CssValue,
        prop: &PropertyId,
        vertical: bool,
        pct_base: f32,
    ) -> Option<f32> {
        let substituted = substitute_anchor_fns(fb, &mut |f| {
            self.resolve_anchor_fn(f, prop, vertical, pct_base)
                .map(|px| CssValue::Length(px as f64, LengthUnit::Px))
        });
        resolve_length(
            &substituted,
            self.font_size,
            self.root_font_size,
            self.viewport,
            Some(pct_base),
        )
    }
}

/// The anchor-box coordinate an `<anchor-side>` names, in
/// page coordinates. `None` on an axis mismatch (invalid at
/// computed-value time → the inset behaves as auto).
fn side_coordinate(
    side: AnchorSide,
    rect: LayoutRect,
    prop: &PropertyId,
    vertical: bool,
) -> Option<f32> {
    use AnchorSide as S;
    if vertical {
        Some(match side {
            S::Top | S::Start | S::SelfStart => rect.y,
            S::Bottom | S::End | S::SelfEnd => rect.bottom(),
            S::Inside => {
                if *prop == PropertyId::Top {
                    rect.y
                } else {
                    rect.bottom()
                }
            }
            S::Outside => {
                if *prop == PropertyId::Top {
                    rect.bottom()
                } else {
                    rect.y
                }
            }
            S::Percent(p) => rect.y + (p as f32) * rect.height / 100.0,
            S::Left | S::Right => return None,
        })
    } else {
        Some(match side {
            S::Left | S::Start | S::SelfStart => rect.x,
            S::Right | S::End | S::SelfEnd => rect.right(),
            S::Inside => {
                if *prop == PropertyId::Left {
                    rect.x
                } else {
                    rect.right()
                }
            }
            S::Outside => {
                if *prop == PropertyId::Left {
                    rect.right()
                } else {
                    rect.x
                }
            }
            S::Percent(p) => rect.x + (p as f32) * rect.width / 100.0,
            S::Top | S::Bottom => return None,
        })
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Align {
    Start,
    Center,
    End,
    Stretch,
}

/// Default alignment for a `position-area` axis span when
/// align-self / justify-self is `normal`/`auto`: toward the
/// anchor track, centered when the span is the anchor track
/// or covers everything.
fn default_align(span: AreaSpan) -> Align {
    match span {
        AreaSpan::BEFORE | AreaSpan::SPAN_BEFORE => Align::End,
        AreaSpan::AFTER | AreaSpan::SPAN_AFTER => Align::Start,
        _ => Align::Center,
    }
}

fn explicit_align(keyword: Option<&str>, span: AreaSpan) -> Align {
    match keyword {
        Some("start") | Some("self-start") | Some("flex-start") => Align::Start,
        Some("end") | Some("self-end") | Some("flex-end") => Align::End,
        Some("center") => Align::Center,
        Some("stretch") => Align::Stretch,
        _ => default_align(span),
    }
}

fn align_offset(align: Align, area_start: f32, area_size: f32, bb_size: f32, m_start: f32, m_end: f32) -> f32 {
    match align {
        Align::Start | Align::Stretch => area_start + m_start,
        Align::End => area_start + area_size - m_end - bb_size,
        Align::Center => area_start + (area_size - bb_size + m_start - m_end) / 2.0,
    }
}

/// The M266 post-layout pass. No-op (one tree walk) when the
/// document uses no anchor positioning.
pub fn resolve_anchor_positioning(root: &mut LayoutNode, ctx: &LayoutContext) {
    let mut reg = Registry {
        named: Vec::new(),
        invokers: Vec::new(),
        targets: Vec::new(),
    };
    collect(root, &mut Vec::new(), &mut reg);
    if reg.targets.is_empty() {
        return;
    }
    for target_path in &reg.targets {
        resolve_one(root, &reg, target_path, ctx);
    }
    recompute_overflow(root);
}

fn recompute_overflow(node: &mut LayoutNode) {
    for child in &mut node.children {
        recompute_overflow(child);
    }
    compute_overflow(node);
}

fn resolve_one(
    root: &mut LayoutNode,
    reg: &Registry,
    target_path: &[usize],
    ctx: &LayoutContext,
) {
    let (cb, parent_font, parent_weight) = target_context(root, target_path, ctx);
    let Some(node) = node_at_path(root, target_path) else {
        return;
    };
    let style = node.style.clone();
    let orig_bb = node.border_box();
    let margin = node.box_model.margin;
    let pad_border_h = node.box_model.padding.horizontal() + node.box_model.border.horizontal();
    let pad_border_v = node.box_model.padding.vertical() + node.box_model.border.vertical();
    let font_size = resolve_font_size(&style, parent_font, ctx.root_font_size);

    // Default anchor: named via position-anchor, else the
    // implicit popover invoker.
    let default_anchor: Option<Vec<usize>> = match style
        .get(PropertyId::PositionAnchor)
        .and_then(parse_position_anchor)
    {
        Some(PositionAnchor::Named(name)) => reg
            .named
            .iter()
            .rev()
            .find(|(n, p)| n == &name && p.as_slice() != target_path && !p.starts_with(target_path))
            .map(|(_, p)| p.clone()),
        Some(PositionAnchor::None) => None,
        _ => {
            // Implicit anchor: an open popover's invoker.
            let popover_id = node.node.as_ref().and_then(|dom| {
                let b = dom.borrow();
                if b.popover_open && b.get_attribute("popover").is_some() {
                    b.get_attribute("id").map(str::to_string)
                } else {
                    None
                }
            });
            popover_id.and_then(|id| {
                reg.invokers
                    .iter()
                    .find(|(i, _)| *i == id)
                    .map(|(_, p)| p.clone())
            })
        }
    };

    let resolver = Resolver {
        root,
        reg,
        target_path,
        default_anchor: default_anchor.clone(),
        cb,
        font_size,
        root_font_size: ctx.root_font_size,
        viewport: ctx.viewport,
    };
    let top = resolver.resolve_prop(node, PropertyId::Top, true);
    let bottom = resolver.resolve_prop(node, PropertyId::Bottom, true);
    let left = resolver.resolve_prop(node, PropertyId::Left, false);
    let right = resolver.resolve_prop(node, PropertyId::Right, false);
    let border_box_sizing = style_keyword(&style, PropertyId::BoxSizing) == Some("border-box");
    let size_prop = |prop: PropertyId, vertical: bool, pad_border: f32| {
        resolver
            .resolve_prop(node, prop, vertical)
            .map(|v| if border_box_sizing { v - pad_border } else { v })
    };
    let definite_w = size_prop(PropertyId::Width, false, pad_border_h);
    let definite_h = size_prop(PropertyId::Height, true, pad_border_v);
    let min_w = size_prop(PropertyId::MinWidth, false, pad_border_h).unwrap_or(0.0).max(0.0);
    let max_w = size_prop(PropertyId::MaxWidth, false, pad_border_h);
    let min_h = size_prop(PropertyId::MinHeight, true, pad_border_v).unwrap_or(0.0).max(0.0);
    let max_h = size_prop(PropertyId::MaxHeight, true, pad_border_v);

    // position-area rect against the default anchor.
    let area = style
        .get(PropertyId::PositionArea)
        .and_then(parse_position_area)
        .flatten()
        .and_then(|pa| {
            let anchor = resolver.anchor_rect(None)?;
            let cols = [cb.x, anchor.x, anchor.right(), cb.right()];
            let rows = [cb.y, anchor.y, anchor.bottom(), cb.bottom()];
            let x = cols[pa.col.start as usize];
            let y = rows[pa.row.start as usize];
            Some((
                pa,
                LayoutRect::new(
                    x,
                    y,
                    (cols[pa.col.end as usize] - x).max(0.0),
                    (rows[pa.row.end as usize] - y).max(0.0),
                ),
            ))
        });

    let (align_v, align_h) = match &area {
        Some((pa, _)) => (
            explicit_align(style_keyword(&style, PropertyId::AlignSelf), pa.row),
            explicit_align(style_keyword(&style, PropertyId::JustifySelf), pa.col),
        ),
        None => (Align::Start, Align::Start),
    };

    // Content width.
    let avail_w = match &area {
        Some((_, a)) => (a.width - margin.left - margin.right - pad_border_h).max(0.0),
        None => {
            let l = left.unwrap_or(0.0);
            let r = right.unwrap_or(0.0);
            (cb.width - l - r - margin.left - margin.right - pad_border_h).max(0.0)
        }
    };
    let mut content_w = match definite_w {
        Some(w) => w.max(0.0),
        None => {
            if align_h == Align::Stretch && area.is_some() {
                avail_w
            } else if area.is_none() && left.is_some() && right.is_some() {
                avail_w
            } else {
                (orig_bb.width - pad_border_h).max(0.0).min(avail_w.max(0.0))
            }
        }
    };
    content_w = content_w.max(min_w);
    if let Some(max) = max_w {
        content_w = content_w.min(max.max(min_w));
    }

    // Content height: definite / stretch, else auto (the
    // re-layout computes it; min/max clamps re-run below).
    let avail_h = match &area {
        Some((_, a)) => (a.height - margin.top - margin.bottom - pad_border_v).max(0.0),
        None => {
            let t = top.unwrap_or(0.0);
            let b = bottom.unwrap_or(0.0);
            (cb.height - t - b - margin.top - margin.bottom - pad_border_v).max(0.0)
        }
    };
    let mut content_h: Option<f32> = match definite_h {
        Some(h) => Some(h.max(0.0)),
        None => {
            if align_v == Align::Stretch && area.is_some() {
                Some(avail_h)
            } else if area.is_none() && top.is_some() && bottom.is_some() {
                Some(avail_h)
            } else {
                None
            }
        }
    };
    if let Some(h) = content_h {
        let mut h = h.max(min_h);
        if let Some(max) = max_h {
            h = h.min(max.max(min_h));
        }
        content_h = Some(h);
    }

    // Re-lay out the subtree at the resolved size, then shift
    // it to the resolved position. One extra pass when an
    // auto height violates an anchor-size min/max clamp.
    for _ in 0..2 {
        let Some(target) = node_at_path_mut(root, target_path) else {
            return;
        };
        let abs_cb = Cb {
            content: cb,
            positioned_padding: cb,
        };
        let constraints = LayoutConstraints {
            available_width: cb.width,
            available_height: Some(cb.height),
        };
        layout_node(
            target,
            ctx,
            &abs_cb,
            &constraints,
            parent_font,
            parent_weight,
            Some(content_w),
            content_h,
            Some(LayoutPoint::new(0.0, 0.0)),
            None,
        );
        apply_relative_shifts(target);
        let measured_h = (target.border_box().height - pad_border_v).max(0.0);
        if content_h.is_none() && (measured_h < min_h || max_h.is_some_and(|m| measured_h > m)) {
            let mut h = measured_h.max(min_h);
            if let Some(max) = max_h {
                h = h.min(max.max(min_h));
            }
            content_h = Some(h);
            continue;
        }
        break;
    }

    let Some(target) = node_at_path_mut(root, target_path) else {
        return;
    };
    let bb = target.border_box();
    let desired_x = match &area {
        Some((_, a)) => align_offset(align_h, a.x, a.width, bb.width, margin.left, margin.right),
        None => match (left, right) {
            (Some(l), _) => cb.x + l + margin.left,
            (None, Some(r)) => cb.right() - r - margin.right - bb.width,
            (None, None) => orig_bb.x,
        },
    };
    let desired_y = match &area {
        Some((_, a)) => align_offset(align_v, a.y, a.height, bb.height, margin.top, margin.bottom),
        None => match (top, bottom) {
            (Some(t), _) => cb.y + t + margin.top,
            (None, Some(b)) => cb.bottom() - b - margin.bottom - bb.height,
            (None, None) => orig_bb.y,
        },
    };
    target.shift_subtree_except_fixed(desired_x - bb.x, desired_y - bb.y);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::layout_document;
    use crate::text::FixedMeasurer;
    use crate::geometry::LayoutSize;
    use veyra_dom::traversal::get_elements_by_tag_name;
    use veyra_dom::Document;
    use veyra_style::StyleEngine;

    fn layout(html: &str) -> (Document, crate::tree::LayoutTree) {
        let doc = veyra_html::parse_document(html).document;
        let mut engine = StyleEngine::new();
        let styles = engine.compute(&doc);
        let tree = layout_document(&doc, &styles, LayoutSize::new(800.0, 600.0), &FixedMeasurer(0.5));
        (doc, tree)
    }

    fn rect_of(doc: &Document, tree: &crate::tree::LayoutTree, id: &str) -> LayoutRect {
        let el = get_elements_by_tag_name(&doc.root, "*")
            .into_iter()
            .find(|n| n.borrow().get_attribute("id") == Some(id))
            .unwrap_or_else(|| panic!("no #{id}"));
        tree.find_by_node(&el).unwrap().border_box()
    }

    #[test]
    fn anchor_inset_and_size() {
        let (doc, tree) = layout(
            "<body style='margin:0'>\
             <div id='btn' style='anchor-name:--btn;width:100px;height:40px;margin:50px 0 0 60px'></div>\
             <div id='tip' style='position:absolute;position-anchor:--btn;top:anchor(bottom);left:anchor(left);width:anchor-size(width);height:20px'></div>\
             </body>",
        );
        let btn = rect_of(&doc, &tree, "btn");
        let tip = rect_of(&doc, &tree, "tip");
        assert_eq!((btn.x, btn.y), (60.0, 50.0));
        assert_eq!((tip.x, tip.y, tip.width, tip.height), (60.0, 90.0, 100.0, 20.0));
    }

    #[test]
    fn position_area_bottom_centered() {
        let (doc, tree) = layout(
            "<body style='margin:0'>\
             <div id='btn' style='anchor-name:--btn;width:100px;height:40px;margin:50px 0 0 60px'></div>\
             <div id='tip' style='position:absolute;position-anchor:--btn;position-area:bottom;width:60px;height:20px;margin:0'></div>\
             </body>",
        );
        let tip = rect_of(&doc, &tree, "tip");
        // Below the anchor, horizontally centered on it.
        assert_eq!((tip.x, tip.y), (80.0, 90.0));
    }

    #[test]
    fn fallback_and_calc() {
        let (doc, tree) = layout(
            "<body style='margin:0'>\
             <div id='a' style='position:absolute;top:anchor(--missing bottom, 30px);left:10px;width:10px;height:10px'></div>\
             <div id='btn' style='anchor-name:--btn;width:50px;height:10px;margin:100px 0 0 0'></div>\
             <div id='b' style='position:absolute;top:calc(anchor(--btn bottom) + 8px);left:0;width:10px;height:10px'></div>\
             </body>",
        );
        assert_eq!(rect_of(&doc, &tree, "a").y, 30.0);
        assert_eq!(rect_of(&doc, &tree, "b").y, 118.0);
    }
}
