//! Build the layout tree from the DOM + computed styles.
//!
//! Rules (see M3 plan):
//! - `display:none` subtrees are skipped entirely (the DOM still exists).
//! - `<head>` etc. are skipped by the same rule (UA `display:none`).
//! - Text nodes become inline text-run leaves; their style is the
//!   parent element's computed style.
//! - In a block container, consecutive inline-level children are
//!   wrapped in anonymous block boxes. In a flex container,
//!   consecutive inline-level children are wrapped in anonymous flex
//!   items. `display:contents` children are spliced (their children
//!   are built directly into the parent).
//! - `position` / `z-index` / `display` are read from the computed
//!   style here; geometry is filled in by the layout pass.

use std::collections::HashMap;
use std::rc::Rc;

use veyra_dom::{descendants_inclusive, Document, NodeRef};
use veyra_style::{ComputedStyle, PropertyId, StyleMap};

use crate::lengths::{resolve_font_size, style_keyword};
use crate::probe_stats::{record_sub_count, SubBucket, SubCount, SubTimer};
use crate::tree::{Display, LayoutNode, Position};

pub fn display_from_style(style: &ComputedStyle) -> Display {
    match style_keyword(style, PropertyId::Display) {
        Some("block") => Display::Block,
        Some("inline") => Display::Inline,
        Some("inline-block") => Display::InlineBlock,
        Some("flex") => Display::Flex,
        Some("inline-flex") => Display::InlineFlex,
        Some("grid") => Display::Grid,
        Some("inline-grid") => Display::InlineGrid,
        Some("flow-root") => Display::FlowRoot,
        Some("none") => Display::None,
        // M3 does not implement table/list-item layout: they fall
        // back to block (documented approximation); inline-table
        // falls back to inline-block. Grid is implemented (M9).
        Some("table") | Some("list-item") | Some("table-row")
        | Some("table-cell") => Display::Block,
        Some("inline-table") => Display::InlineBlock,
        // `contents` is handled by the caller (splice); here it is
        // treated as block so a lone lookup never loses the subtree.
        Some("contents") => Display::Block,
        _ => Display::Inline,
    }
}

pub fn is_contents(style: &ComputedStyle) -> bool {
    style_keyword(style, PropertyId::Display) == Some("contents")
}

pub fn position_from_style(style: &ComputedStyle) -> Position {
    match style_keyword(style, PropertyId::Position) {
        Some("relative") => Position::Relative,
        Some("absolute") => Position::Absolute,
        Some("fixed") => Position::Fixed,
        // `sticky` is accepted by validation but not positioned in M3:
        // treat as relative (documented approximation).
        Some("sticky") => Position::Relative,
        _ => Position::Static,
    }
}

pub fn z_index_from_style(style: &ComputedStyle) -> Option<i32> {
    match style.get(PropertyId::ZIndex) {
        Some(veyra_css::CssValue::Number(n)) => Some(*n as i32),
        _ => None,
    }
}

fn is_block_level(display: Display) -> bool {
    // InlineFlex/InlineGrid are inline-level on the outside (atomic
    // inline boxes).
    matches!(display, Display::Block | Display::FlowRoot | Display::Flex | Display::Grid)
}

fn is_inline_level(display: Display) -> bool {
    matches!(display, Display::Inline | Display::InlineBlock | Display::InlineFlex | Display::InlineGrid)
}

/// Pointer index over a `StyleMap`, built once per layout pass.
/// `StyleMap::get` is a linear scan, so a tree build that called it
/// per node would be O(n^2) in the document size; the index makes
/// the build O(n). Values are the map's shared `Rc`s — taking one
/// is a pointer bump, not a style clone (M11).
pub type StyleIndex = HashMap<usize, Rc<ComputedStyle>>;

pub fn style_index(styles: &StyleMap) -> StyleIndex {
    styles
        .entries
        .iter()
        .map(|(n, s)| (Rc::as_ptr(n) as usize, s.clone()))
        .collect()
}

fn style_for(index: &StyleIndex, node: &NodeRef) -> Option<Rc<ComputedStyle>> {
    index.get(&(Rc::as_ptr(node) as usize)).cloned()
}

/// Build the layout tree for a document. Returns `None` when there is
/// no document element.
pub fn build_layout_tree(doc: &Document, styles: &StyleMap) -> Option<LayoutNode> {
    build_layout_tree_with_intrinsic(doc, styles, &HashMap::new())
}

/// Like `build_layout_tree`, but `<img>` elements whose DOM node
/// pointer is a key of `intrinsic` get their decoded size stored on
/// the layout node. The map is keyed by `Rc` pointer (not URL) so
/// this crate never resolves URLs — the engine resolves `src`
/// against the document URL and looks the size up in its image
/// cache.
pub fn build_layout_tree_with_intrinsic(
    doc: &Document,
    styles: &StyleMap,
    intrinsic: &HashMap<usize, (u32, u32)>,
) -> Option<LayoutNode> {
    let html = doc.document_element()?;
    // M18 Fase 1: one timer per pass around the style-index
    // rebuild (1 site — ~0 distortion).
    let index = {
        let _t = SubTimer::new(SubBucket::TreeStyleIndex, false);
        style_index(styles)
    };
    build_element(&html, &index, 16.0, intrinsic)
}

fn build_element(
    node: &NodeRef,
    styles: &StyleIndex,
    parent_font_size: f32,
    intrinsic: &HashMap<usize, (u32, u32)>,
) -> Option<LayoutNode> {
    // M19 Fase 1: the style fetch in `build_element` — one
    // timer per element built (root + children, including
    // the `display:none` early return below). The duplicate
    // get in `collect_raw_children` has its own bucket
    // (`ResidStyleLookupCollect`) so the two sites are
    // directly comparable.
    let style = {
        let _t = SubTimer::new(SubBucket::ResidStyleLookupBuild, false);
        style_for(styles, node).unwrap_or_else(|| Rc::new(ComputedStyle::default()))
    };
    // M19 Fase 1: the four style resolves — one timer per
    // element built. The block ends at the early return for
    // `display:none` (the timer then records the display
    // check only) or after all four resolves.
    let (display, font_size, position, z_index) = {
        let _t = SubTimer::new(SubBucket::ResidStyleResolves, false);
        let display = display_from_style(&style);
        if display == Display::None {
            return None;
        }
        let font_size = resolve_font_size(&style, parent_font_size, 16.0);
        let position = position_from_style(&style);
        let z_index = z_index_from_style(&style);
        (display, font_size, position, z_index)
    };
    // M19 Fase 1: node construction + field sets — one timer
    // per element built. Construction + movement, NOT
    // allocation: `LayoutNode::new` allocates nothing (M18).
    // The `out.push(built)` is COUNTED in
    // `collect_raw_children` (see `ResidNodePush`).
    let mut layout = {
        let _t = SubTimer::new(SubBucket::ResidNodeBuild, false);
        let mut layout = LayoutNode::new(Some(node.clone()), display, style);
        layout.position = position;
        layout.z_index = z_index;
        layout.creates_bfc = matches!(
            display,
            Display::FlowRoot | Display::Flex | Display::InlineFlex | Display::Grid | Display::InlineGrid
        );
        layout
    };
    // M19 Fase 1: COUNT only — one borrow per img check.
    record_sub_count(SubCount::ResidBorrow, 1);
    // M56: an <input type=image> carries its decoded size into
    // the layout node exactly like an <img> (shared
    // `is_image_element` predicate — this was the seventh
    // img-gated site; the M56 plan's §0 table listed six).
    if node.borrow().is_image_element() {
        let ptr = Rc::as_ptr(node) as *const () as usize;
        layout.intrinsic_size = intrinsic.get(&ptr).copied();
    }
    build_children(node, &mut layout, styles, font_size, intrinsic);
    Some(layout)
}

/// Build children of `dom` into `layout`, applying anonymous-box
/// wrapping for the container's formatting context:
/// - flex container: consecutive inline-level children become
///   anonymous flex items;
/// - block container with mixed content: consecutive inline-level
///   children become anonymous block boxes; a block container with
///   only inline children keeps them directly (its inline layout
///   runs on the container itself);
/// - inline container: no wrapping.
fn build_children(
    dom: &NodeRef,
    layout: &mut LayoutNode,
    styles: &StyleIndex,
    font_size: f32,
    intrinsic: &HashMap<usize, (u32, u32)>,
) {
    let mut raw: Vec<LayoutNode> = Vec::new();
    collect_raw_children(dom, layout, styles, font_size, intrinsic, &mut raw);
    // M19 Fase 1: the wrap section — one timer per container
    // (`any`-scan + `wrap_inline_runs` / direct move).
    // Starts after `collect_raw_children` returns, so no
    // sub-timer nests inside it.
    let _wrap_t = SubTimer::new(SubBucket::ResidWrap, false);
    let is_flex = matches!(layout.display, Display::Flex | Display::InlineFlex);
    let is_grid = matches!(layout.display, Display::Grid | Display::InlineGrid);
    if is_flex || is_grid {
        // Flex and grid containers wrap consecutive inline-level
        // children into anonymous items (block boxes, per CSS §9.2
        // anonymous-box rules for both formatting contexts).
        wrap_inline_runs(&mut layout.children, raw, &layout.style, Display::Block);
    } else if is_block_level(layout.display) {
        if raw.iter().any(|c| is_block_level(c.display)) {
            wrap_inline_runs(&mut layout.children, raw, &layout.style, Display::Block);
        } else {
            layout.children = raw;
        }
    } else {
        layout.children = raw;
    }
}

/// Group consecutive inline-level nodes in `raw` into anonymous boxes
/// (display `anon_display`, style = container style) and append the
/// result to `out`. Block-level nodes pass through unchanged.
fn wrap_inline_runs(out: &mut Vec<LayoutNode>, raw: Vec<LayoutNode>, style: &Rc<ComputedStyle>, anon_display: Display) {
    let mut pending: Vec<LayoutNode> = Vec::new();
    let flush = |out: &mut Vec<LayoutNode>, pending: &mut Vec<LayoutNode>| {
        if pending.is_empty() {
            return;
        }
        let items: Vec<LayoutNode> = std::mem::take(pending);
        // Whitespace-only runs between block-level boxes are dropped
        // (CSS2.1 §9.2.2.1; same rule for anonymous flex items):
        // an anonymous box containing only whitespace text would
        // otherwise sit between block boxes and block margin
        // collapsing. A run that also contains real inline content
        // is kept — the space inside it is significant.
        let all_ws = items.iter().all(|n| {
            n.text
                .as_deref()
                .map(|t| t.trim().is_empty())
                .unwrap_or(false)
        });
        if all_ws {
            return;
        }
        let mut anon = LayoutNode::new(None, anon_display, style.clone());
        anon.is_anonymous = true;
        anon.children = items;
        out.push(anon);
    };
    for node in raw {
        if is_inline_level(node.display) {
            pending.push(node);
        } else {
            flush(out, &mut pending);
            out.push(node);
        }
    }
    flush(out, &mut pending);
}

/// Collect the direct layout children of `dom` (elements + text
/// leaves), splicing `display:contents` elements. No anonymous
/// wrapping happens here.
fn collect_raw_children(
    dom: &NodeRef,
    layout: &LayoutNode,
    styles: &StyleIndex,
    font_size: f32,
    intrinsic: &HashMap<usize, (u32, u32)>,
    out: &mut Vec<LayoutNode>,
) {
    // M18 Fase 1: one timer per container around the children
    // `Vec` clone (~3,500 sites on layout-10000 ≈ 0.45 ms
    // distortion — stated).
    // M209 A200-M28: composed children. A shadow host lays
    // out its shadow tree; light children render only where a
    // <slot> assigns them (fallback content when unassigned).
    let children: Vec<NodeRef> = {
        let _t = SubTimer::new(SubBucket::TreeChildrenClone, false);
        let shadow = dom.borrow().shadow_root.clone();
        match shadow {
            Some(sr) => sr.borrow().children.clone(),
            None => dom.borrow().children.clone(),
        }
    };
    let children = expand_slots(children);
    for child in children {
        // M19 Fase 1: COUNT only — one RefCell borrow per
        // child visited (text + element). Unit cost from the
        // micro-benchmark, labelled ESTIMATE.
        record_sub_count(SubCount::ResidBorrow, 1);
        let borrowed = child.borrow();
        if borrowed.is_text() {
            // M18 Fase 1: one timer per text node around the
            // text handling (~2,800 sites on layout-10000
            // ≈ 0.36 ms distortion — stated).
            let _t = SubTimer::new(SubBucket::TreeTextConvert, false);
            let text = match &borrowed.kind {
                veyra_dom::NodeKind::Text(t) => t.clone(),
                _ => String::new(),
            };
            drop(borrowed);
            let mut leaf = LayoutNode::new(None, Display::Inline, layout.style.clone());
            // M13: the one per-text-node copy lands in an `Rc` so
            // the inline atoms can share it (no per-word clone).
            leaf.text = Some(Rc::from(text.as_str()));
            out.push(leaf);
            continue;
        }
        if !borrowed.is_element() {
            continue; // comments, doctype: never boxes
        }
        // M18 Fase 1: COUNT only (no timer — ~8,400 sites
        // would cost ~1.1 ms of probe overhead); the unit
        // cost comes from the micro-benchmark.
        record_sub_count(SubCount::TreeTagLower, 1);
        let tag = borrowed.tag_name().map(|t| t.to_ascii_lowercase());
        drop(borrowed);
        // M19 Fase 1: the duplicate `style_for` (the
        // `display:contents` check) — one timer per element
        // child. Timed separately from the `build_element`
        // site so the duplicate-get hypothesis is directly
        // measurable: if the two buckets agree, the
        // duplicate costs as much as the primary get.
        let contents_style = {
            let _t = SubTimer::new(SubBucket::ResidStyleLookupCollect, false);
            style_for(styles, &child)
        };
        if let Some(s) = contents_style {
            if is_contents(&s) {
                // `display:contents` — splice the element's children.
                collect_raw_children(&child, layout, styles, font_size, intrinsic, out);
                continue;
            }
        }
        let Some(mut built) = build_element(&child, styles, font_size, intrinsic) else {
            continue; // display:none subtree
        };
        if tag.as_deref() == Some("br") {
            built.display = Display::Inline;
        }
        // M19 Fase 1: COUNT only — one node push per element
        // built (the movement part of `ResidNodeBuild`).
        record_sub_count(SubCount::ResidNodePush, 1);
        out.push(built);
    }
}


/// M209: replace each `<slot>` in a shadow tree child list
/// with its assigned light nodes, or its fallback children
/// when nothing is assigned. Nested slots in fallback are
/// flattened by `assigned_nodes(flatten=true)` only when the
/// slot itself is unassigned; assigned content that is itself
/// a slot (re-projection) expands recursively here.
fn expand_slots(children: Vec<NodeRef>) -> Vec<NodeRef> {
    let mut out = Vec::new();
    for child in children {
        let is_slot = child.borrow().tag_name_lower().as_deref() == Some("slot")
            && veyra_dom::shadow_host(&veyra_dom::root_of(&child, false)).is_some();
        if is_slot {
            let assigned = veyra_dom::assigned_nodes(&child, false);
            if assigned.is_empty() {
                out.extend(expand_slots(child.borrow().children.clone()));
            } else {
                out.extend(expand_slots(assigned));
            }
        } else {
            out.push(child);
        }
    }
    out
}

/// All element descendants of the document root, for tests.
#[allow(dead_code)]
pub fn all_elements(doc: &Document) -> Vec<NodeRef> {
    descendants_inclusive(&doc.root)
        .into_iter()
        .filter(|n| n.borrow().is_element())
        .collect()
}
