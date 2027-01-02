//! Inline formatting: line breaking, line boxes, baselines,
//! `vertical-align`, `text-align`, `white-space`.
//!
//! The inline layout runs on a container whose children are all
//! inline-level (text leaves, inline elements, atomic boxes). It
//! flattens the subtree into atoms, breaks greedy lines, then assigns
//! fragment rects and sets the text-leaf / inline-element rects.

use std::rc::Rc;

use veyra_dom::NodeRef;
use veyra_style::{ComputedStyle, PropertyId};

use crate::geometry::{LayoutPoint, LayoutRect};
use crate::layout::{node_at_path_mut, AbsRecord, Cb, LayoutConstraints, LayoutContext};
use crate::lengths::{font_family, resolve_font_size, resolve_font_weight, resolve_line_height, style_keyword};
use crate::probe_stats::{
    record_sub_count, Phase, PhaseTimer, SubBucket, SubCount, SubTimer,
};
use crate::tree::{Display, InlineFragment, LayoutNode, LineBox, Position};

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum VaKind {
    Baseline,
    Sub,
    Super,
    Top,
    Bottom,
    Middle,
}

fn va_from_style(style: &ComputedStyle) -> VaKind {
    match style_keyword(style, PropertyId::VerticalAlign) {
        Some("sub") => VaKind::Sub,
        Some("super") => VaKind::Super,
        Some("top") | Some("text-top") => VaKind::Top,
        Some("bottom") | Some("text-bottom") => VaKind::Bottom,
        Some("middle") => VaKind::Middle,
        _ => VaKind::Baseline,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum AtomKind {
    Word,
    Space,
    /// Atomic inline-level box (inline-block, inline-flex, img, …).
    Atomic,
    /// Block-level child inside inline content: own line, full width.
    AtomicBlock,
    /// Forced break (`<br>` or a preserved newline).
    Break,
}

#[derive(Debug, Clone)]
struct Atom {
    kind: AtomKind,
    /// Innermost element the atom belongs to (for fragments).
    node: Option<NodeRef>,
    /// Path to the text leaf / atomic node, relative to the container.
    leaf_path: Vec<usize>,
    /// Font family for this atom's text (the only style datum the
    /// inline pass needs; cloning a whole ComputedStyle per atom
    /// costs ~12us and dominates inline layout). Shared via `Rc`
    /// (M13) — one allocation per text run, not per atom.
    family: Rc<str>,
    font_size: f32,
    weight: u16,
    line_height: f32,
    va: VaKind,
    /// Source text run shared with the layout tree (M13: no
    /// per-word `String`). This atom's slice is
    /// `text_start..text_end` within it — use `text()`.
    text: Rc<str>,
    text_start: u32,
    text_end: u32,
    /// Border + padding of the inline element, applied to the first /
    /// last fragment of that element (approximation, see M3 plan).
    pad_left: f32,
    pad_right: f32,
    /// Atomic margin-box size (filled by the atomic layout pass).
    width: f32,
    height: f32,
    /// Atomic baseline offset from its border-box top (filled by
    /// the atomic layout pass): the box's own baseline when it
    /// has line boxes (inline-block button), else its bottom
    /// edge (replaced: iframe/img/input). M184.
    baseline_off: f32,
}

impl Atom {
    /// This atom's text: the `text_start..text_end` slice of the
    /// shared run. The layout pass itself never needs the slice
    /// (widths are measured at tokenize time, fragments share the
    /// `Rc` + range); this is the slicing API for tests and for
    /// future consumers, alongside `InlineFragment::text()`.
    #[allow(dead_code)]
    fn text(&self) -> &str {
        &self.text[self.text_start as usize..self.text_end as usize]
    }
}

// The one shared empty text run for Break / Atomic atoms (M13).
// `String::new()` was already free — this must stay free, so the
// empty `Rc` is built once per thread (layout is single-threaded),
// never per atom. A `static OnceLock` cannot hold `Rc<str>` (`Rc`
// is `!Send + !Sync`), hence the thread-local.
// (Plain `//`: `///` on a `thread_local!` is an unused doc comment.)
thread_local! {
    static EMPTY_TEXT: Rc<str> = Rc::from("");
}

fn empty_text() -> Rc<str> {
    EMPTY_TEXT.with(|e| e.clone())
}

/// Insert (or union) a fragment rect by leaf path in the flat frag
/// Vec (M13: replaces the per-line `HashMap`). Same-path fragments
/// are created consecutively — atoms are in document order and
/// lines partition them in order — so the tail is checked first;
/// the linear scan is belt-and-braces. Union semantics are
/// unchanged from the old `entry.or_insert` + `union`, INCLUDING
/// the first-insert self-union: the old code ran
/// `*entry = entry.union(rect)` on every insert, and
/// `rect.union(rect)` is not the identity in f32 — e.g. at y=88.0
/// a 19.2 height becomes 19.199997 (`(y+h)-y != h` after
/// rounding). Pushing the raw rect on first insert moved the M11
/// geometry hash by that ulp; `rect.union(rect)` keeps the output
/// bit-identical. Do not "simplify" this away.
fn frag_insert(frags: &mut Vec<(Vec<usize>, LayoutRect)>, path: Vec<usize>, rect: LayoutRect) {
    if let Some(last) = frags.last_mut() {
        if last.0 == path {
            last.1 = last.1.union(rect);
            return;
        }
    }
    if let Some(entry) = frags.iter_mut().find(|(p, _)| *p == path) {
        entry.1 = entry.1.union(rect);
        return;
    }
    frags.push((path, rect.union(rect)));
}

/// Binary-search lookup on the sorted frag Vec. Fragments are
/// created in document order, which is lexicographic path order
/// (pre-order DFS), so the Vec is sorted — enforced by a
/// `debug_assert!` at the end of fragment placement.
fn frag_lookup(frags: &[(Vec<usize>, LayoutRect)], path: &[usize]) -> Option<LayoutRect> {
    frags
        .binary_search_by(|(p, _)| p.as_slice().cmp(path))
        .ok()
        .map(|i| frags[i].1)
}

struct Frame {
    pad_left: f32,
    pad_right: f32,
    first_atom: Option<usize>,
    last_atom: Option<usize>,
}

struct Collector<'a> {
    ctx: &'a LayoutContext<'a>,
    atoms: Vec<Atom>,
    abs: Vec<AbsRecord>,
    frames: Vec<Frame>,
}

impl<'a> Collector<'a> {
    fn push_atom(&mut self, mut atom: Atom) {
        let idx = self.atoms.len();
        for frame in self.frames.iter_mut() {
            if frame.first_atom.is_none() {
                frame.first_atom = Some(idx);
                atom.pad_left += frame.pad_left;
            }
            frame.last_atom = Some(idx);
        }
        self.atoms.push(atom);
    }

    fn close_frame(&mut self) {
        if let Some(frame) = self.frames.pop() {
            if let Some(last) = frame.last_atom {
                if let Some(atom) = self.atoms.get_mut(last) {
                    atom.pad_right += frame.pad_right;
                }
            }
        }
    }
}

/// Lay out the inline content of `node` (all-inline children).
/// The container's content rect (x/y/width) must already be set by
/// the caller; the height is returned. Returns (content height,
/// out-of-flow records with paths relative to `node`).
pub(crate) fn layout_inline(
    node: &mut LayoutNode,
    ctx: &LayoutContext,
    cb: &Cb,
    parent_font_size: f32,
    parent_weight: u16,
) -> (f32, Vec<AbsRecord>) {
    let content_x = node.box_model.content.x;
    let content_y = node.box_model.content.y;
    let content_width = node.box_model.content.width;
    // Sub-phase: setup (M14) — font size/weight, `text_align`,
    // `Collector::new`. The strut measurement timer nests inside
    // and is subtracted from this phase's exclusive time.
    let _setup = PhaseTimer::new(Phase::InlineSetup);
    let font_size = resolve_font_size(&node.style, parent_font_size, ctx.root_font_size);
    let weight = resolve_font_weight(&node.style, parent_weight);
    // Sub-phase: measurement — `resolve_line_height` calls
    // `measurer.line_height` for `normal` (and as fallback).
    let strut = {
        let _m = PhaseTimer::new(Phase::InlineMeasurement);
        resolve_line_height(&node.style, font_size, ctx.measurer)
    };
    let text_align = style_keyword(&node.style, PropertyId::TextAlign).unwrap_or("start").to_string();

    // --- collect atoms ---
    // Sub-phase: segmentation — text runs become Word/Space/Break
    // atoms. Measurer calls inside `collect_atoms` (word widths,
    // line heights) are timed as InlineMeasurement and subtracted
    // from this phase's exclusive time by the timer stack.
    let mut collector = Collector { ctx, atoms: Vec::new(), abs: Vec::new(), frames: Vec::new() };
    drop(_setup);
    let _seg = PhaseTimer::new(Phase::InlineSegmentation);
    // M18 Fase 1: one timer per inline container around the
    // top-level traversal loop (the `collect_atoms` recursion
    // loop below is timed the same way; nested sub-timers
    // are exclusive, so the two loops never double-count).
    // Measurement inside is subtracted (see `SubTimer`).
    let _rec = SubTimer::new(SubBucket::SegRecursion, true);
    let child_count = node.children.len();
    for i in 0..child_count {
        let mut child = std::mem::replace(
            &mut node.children[i],
            LayoutNode::new(None, Display::Inline, Rc::new(ComputedStyle::default())),
        );
        // M18 Fase 1: COUNT only — one placeholder replace (and
        // one `child_path` clone) per loop iteration.
        record_sub_count(SubCount::SegPlaceholderReplace, 1);
        collect_atoms(&mut child, vec![i], node.node.clone(), &mut collector, font_size, weight);
        node.children[i] = child;
    }
    drop(_rec);
    drop(_seg);

    // --- lay out atomic boxes (at the origin; shifted into place later) ---
    // Sub-phase: atomic (M14) — `layout_node` per Atomic/AtomicBlock
    // atom. Nested phase timers inside `layout_node` are subtracted
    // from this phase's exclusive time by the timer stack.
    let _at = PhaseTimer::new(Phase::InlineAtomic);
    let atomic_cb = Cb {
        content: LayoutRect::new(content_x, content_y, content_width, 0.0),
        positioned_padding: cb.positioned_padding,
    };
    for atom in collector.atoms.iter_mut() {
        if !matches!(atom.kind, AtomKind::Atomic | AtomKind::AtomicBlock) {
            continue;
        }
        let Some(target) = node_at_path_mut(node, &atom.leaf_path) else {
            continue;
        };
        let font_sz = atom.font_size;
        let wt = atom.weight;
        crate::layout::layout_node(
            target, ctx, &atomic_cb, &LayoutConstraints { available_width: content_width, available_height: None }, font_sz, wt, None, None, Some(LayoutPoint::new(0.0, 0.0)), None,
        );
        let mb = target.margin_box();
        atom.width = mb.width;
        atom.height = mb.height;
        atom.baseline_off = if target.baseline > 0.0 {
            (target.baseline - target.box_model.content.y).max(0.0)
        } else {
            target.border_box().height
        };
    }
    drop(_at);

    // --- greedy line breaking ---
    // Sub-phase: line breaking — atoms are grouped into lines.
    let _lb = PhaseTimer::new(Phase::InlineLineBreaking);
    let nowrap = matches!(
        style_keyword(&node.style, PropertyId::WhiteSpace),
        Some("nowrap") | Some("pre")
    );
    let mut lines: Vec<Vec<usize>> = Vec::new();
    let mut cur: Vec<usize> = Vec::new();
    let mut cur_width = 0.0f32;
    let mut trailing_break = false;
    let finalize = |lines: &mut Vec<Vec<usize>>, cur: &mut Vec<usize>, cur_width: &mut f32| {
        // Drop trailing spaces.
        while let Some(&last) = cur.last() {
            if collector.atoms[last].kind == AtomKind::Space {
                *cur_width -= collector.atoms[last].width;
                cur.pop();
            } else {
                break;
            }
        }
        lines.push(std::mem::take(cur));
        *cur_width = 0.0;
    };
    for (idx, atom) in collector.atoms.iter().enumerate() {
        match atom.kind {
            AtomKind::Break => {
                finalize(&mut lines, &mut cur, &mut cur_width);
                trailing_break = true;
            }
            AtomKind::AtomicBlock => {
                finalize(&mut lines, &mut cur, &mut cur_width);
                lines.push(vec![idx]);
                trailing_break = false;
            }
            AtomKind::Space => {
                trailing_break = false;
                if cur.is_empty() {
                    continue; // leading space dropped
                }
                if !nowrap && cur_width + atom.width > content_width && !cur.is_empty() {
                    finalize(&mut lines, &mut cur, &mut cur_width);
                    continue; // space at the new line start is dropped
                }
                cur.push(idx);
                cur_width += atom.width;
            }
            AtomKind::Word | AtomKind::Atomic => {
                trailing_break = false;
                let w = atom.width + atom.pad_left + atom.pad_right;
                if !cur.is_empty() && !nowrap && cur_width + w > content_width {
                    finalize(&mut lines, &mut cur, &mut cur_width);
                }
                cur.push(idx);
                cur_width += w;
            }
        }
    }
    if !cur.is_empty() || trailing_break {
        finalize(&mut lines, &mut cur, &mut cur_width);
    }
    drop(_lb);
    // Whitespace-only content produces no lines at all.
    if lines.iter().all(|l| l.is_empty()) {
        node.lines = Vec::new();
        return (0.0, collector.abs);
    }

    // --- place fragments ---
    // Sub-phase: alignment — line heights, baselines,
    // `text-align` shifts, fragment rects, `assign_rects`.
    // `baseline_offset_for` calls below are timed as
    // InlineMeasurement and subtracted from this phase.
    let _al = PhaseTimer::new(Phase::InlineAlignment);
    // M13: flat Vec of (leaf path, unioned rect) instead of a
    // per-line HashMap. Entries are appended in document order
    // (lexicographic path order) — see `frag_lookup`.
    let mut frags: Vec<(Vec<usize>, LayoutRect)> = Vec::new();
    let mut line_boxes: Vec<LineBox> = Vec::new();
    let mut y = content_y;
    let line_count = lines.len();
    for (li, line) in lines.iter().enumerate() {
        let is_last = li + 1 == line_count;
        // Line height = max(strut, atom line-heights); a block-level
        // atomic on its own line sets the line height to its height.
        let mut line_height = strut;
        for &ai in line {
            let a = &collector.atoms[ai];
            line_height = line_height.max(a.line_height);
            if matches!(a.kind, AtomKind::Atomic | AtomKind::AtomicBlock) {
                // M184: a tall atomic (iframe/img/inline-block)
                // grows the line box; before, only AtomicBlock
                // did, so a 200px iframe sat at y=-179.
                line_height = line_height.max(a.height);
            }
        }
        let line_top = y;
        let line_bottom = y + line_height;
        // Line baseline = top + max baseline offset of the atoms.
        let mut max_bo = 0.0f32;
        for &ai in line {
            let a = &collector.atoms[ai];
            let bo = {
                let _m = PhaseTimer::new(Phase::InlineMeasurement);
                ctx.measurer.baseline_offset_for(a.font_size, &a.family, a.weight)
            };
            // M184: an atomic's ascent is its baseline offset
            // (bottom edge for replaced boxes like iframe/input,
            // own text baseline for inline-block). Using the full
            // height for every atomic pushed a 100px button with
            // a text baseline to y=87.2 next to 30px inputs.
            let bo = if a.kind == AtomKind::Atomic { a.baseline_off } else { bo };
            max_bo = max_bo.max(bo);
        }
        let line_baseline = line_top + max_bo;
        // Line width (atoms incl. pads, spaces counted).
        let mut line_width = 0.0f32;
        for &ai in line {
            let a = &collector.atoms[ai];
            line_width += a.width + a.pad_left + a.pad_right;
        }
        // text-align shift / justification.
        let mut x = content_x;
        match text_align.as_str() {
            "right" | "end" => x += (content_width - line_width).max(0.0),
            "center" => x += ((content_width - line_width).max(0.0)) / 2.0,
            "justify" => {
                if !is_last {
                    let spaces: Vec<usize> = line
                        .iter()
                        .copied()
                        .filter(|&ai| collector.atoms[ai].kind == AtomKind::Space)
                        .collect();
                    if !spaces.is_empty() {
                        let extra = (content_width - line_width).max(0.0);
                        let per = extra / spaces.len() as f32;
                        for si in spaces {
                            collector.atoms[si].width += per;
                        }
                    }
                }
            }
            _ => {}
        }
        let mut fragments: Vec<InlineFragment> = Vec::new();
        let mut cursor = x;
        for &ai in line {
            let a = &collector.atoms[ai];
            match a.kind {
                AtomKind::Space => {
                    cursor += a.width;
                }
                AtomKind::Word => {
                    let w = a.width + a.pad_left + a.pad_right;
                    let bo = {
                        let _m = PhaseTimer::new(Phase::InlineMeasurement);
                        ctx.measurer.baseline_offset_for(a.font_size, &a.family, a.weight)
                    };
                    let box_top = match a.va {
                        VaKind::Baseline => line_baseline - bo,
                        VaKind::Sub => line_baseline - bo + a.font_size * 0.2,
                        VaKind::Super => line_baseline - bo - a.font_size * 0.2,
                        VaKind::Top => line_top,
                        VaKind::Bottom => line_bottom - a.line_height,
                        VaKind::Middle => line_baseline - a.font_size * 0.25 - a.line_height / 2.0,
                    };
                    let rect = LayoutRect::new(cursor, box_top, w, a.line_height);
                    fragments.push(InlineFragment {
                        node: a.node.clone(),
                        text: a.text.clone(),
                        text_start: a.text_start,
                        text_end: a.text_end,
                        rect,
                        baseline: box_top + bo,
                    });
                    frag_insert(&mut frags, a.leaf_path.clone(), rect);
                    cursor += w;
                }
                AtomKind::Atomic | AtomKind::AtomicBlock => {
                    // Place the atomic box: its margin box starts at
                    // the cursor (plus ancestor inline padding); its
                    // baseline is its bottom edge (or its own baseline
                    // when it has line boxes). A block-level atomic
                    // sits at the top of its own line.
                    let target = node_at_path_mut(node, &a.leaf_path).unwrap();
                    let mb = target.margin_box();
                    let border = target.border_box();
                    let baseline_off = if target.baseline > 0.0 {
                        (target.baseline - target.box_model.content.y).max(0.0)
                    } else {
                        border.height
                    };
                    let box_top = if a.kind == AtomKind::AtomicBlock {
                        line_top
                    } else {
                        match a.va {
                            VaKind::Top => line_top,
                            VaKind::Bottom => line_bottom - border.height,
                            VaKind::Sub => line_baseline - baseline_off + a.font_size * 0.2,
                            VaKind::Super => line_baseline - baseline_off - a.font_size * 0.2,
                            VaKind::Middle => line_baseline - a.font_size * 0.25 - border.height / 2.0,
                            VaKind::Baseline => line_baseline - baseline_off,
                        }
                    };
                    let dx = cursor + a.pad_left - mb.x;
                    let dy = box_top - border.y;
                    target.shift_subtree(dx, dy);
                    let placed = target.border_box();
                    fragments.push(InlineFragment {
                        node: a.node.clone(),
                        text: empty_text(),
                        text_start: 0,
                        text_end: 0,
                        rect: placed,
                        baseline: line_baseline,
                    });
                    cursor += a.pad_left + mb.width + a.pad_right;
                }
                AtomKind::Break => {}
            }
        }
        line_boxes.push(LineBox {
            rect: LayoutRect::new(content_x, line_top, content_width, line_height),
            baseline: line_baseline,
            fragments,
        });
        y = line_bottom;
    }

    // M13: the frag Vec must be strictly increasing by leaf path
    // for `frag_lookup`'s binary search — fragments are created in
    // document order, which is lexicographic path order (pre-order
    // DFS). Checked in debug builds on every layout; zero cost in
    // release.
    debug_assert!(
        frags.windows(2).all(|w| w[0].0 < w[1].0),
        "frag entries must be strictly increasing by leaf path"
    );

    // Assign rects to text leaves / inline elements from fragments.
    assign_rects(node, Vec::new(), &frags, true);
    drop(_al);
    // Sub-phase: setup (M14) — the tail: container baseline,
    // height, `node.lines`. Second InlineSetup entry per
    // `layout_inline` call, by design.
    let _setup_tail = PhaseTimer::new(Phase::InlineSetup);
    // Container baseline = first line's baseline (0 when no lines).
    node.baseline = line_boxes.first().map(|l| l.baseline).unwrap_or(0.0);
    let height = y - content_y;
    node.lines = line_boxes;
    drop(_setup_tail);
    (height, collector.abs)
}

/// Set content rects for text leaves (fragment union) and inline
/// elements (union of descendants). Returns the union rect of the
/// subtree rooted at `node`, if any. `is_container` is true for the
/// node `layout_inline` was called on — it must not take the
/// atomic/block early return, or its children would never get rects.
fn assign_rects(
    node: &mut LayoutNode,
    path: Vec<usize>,
    frags: &[(Vec<usize>, LayoutRect)],
    is_container: bool,
) -> Option<LayoutRect> {
    if node.text.is_some() {
        if let Some(rect) = frag_lookup(frags, &path) {
            node.box_model.content = rect;
            return Some(rect);
        }
        return None;
    }
    if !is_container
        && matches!(node.display, Display::InlineBlock | Display::InlineFlex | Display::InlineGrid | Display::Block | Display::FlowRoot | Display::Flex | Display::Grid)
        && node.position == Position::Static
        && !node.is_anonymous
    {
        // Atomic / block child: geometry already set by its own layout.
        return Some(node.border_box());
    }
    let mut union: Option<LayoutRect> = None;
    for i in 0..node.children.len() {
        let mut child_path = path.clone();
        child_path.push(i);
        let mut child = std::mem::replace(
            &mut node.children[i],
            LayoutNode::new(None, Display::Inline, Rc::new(ComputedStyle::default())),
        );
        let r = assign_rects(&mut child, child_path, frags, false);
        node.children[i] = child;
        if let Some(r) = r {
            union = Some(match union {
                Some(u) => u.union(r),
                None => r,
            });
        }
    }
    if let Some(u) = union {
        // Inline elements: content rect = union of descendants.
        if node.display == Display::Inline {
            node.box_model.content = u;
        }
    }
    union
}

/// Recursively collect atoms from `node`'s subtree.
#[allow(clippy::too_many_arguments)]
fn collect_atoms(
    node: &mut LayoutNode,
    path: Vec<usize>,
    element: Option<NodeRef>,
    collector: &mut Collector,
    parent_font_size: f32,
    parent_weight: u16,
) {
    // M20 Fase 1: COUNT only — one prologue per node visited
    // (a per-node timer would cost ~1.46 ms of probe overhead
    // on layout-10000; the unit costs come from the
    // micro-benchmark).
    record_sub_count(SubCount::SegPrologue, 1);
    // Out-of-flow: record, do not emit atoms.
    if matches!(node.position, Position::Absolute | Position::Fixed) {
        collector.abs.push(AbsRecord { path, static_x: 0.0, static_y: 0.0 });
        return;
    }
    let font_size = resolve_font_size(&node.style, parent_font_size, collector.ctx.root_font_size);
    let weight = resolve_font_weight(&node.style, parent_weight);
    let line_height = {
        let _m = PhaseTimer::new(Phase::InlineMeasurement);
        resolve_line_height(&node.style, font_size, collector.ctx.measurer)
    };
    let va = va_from_style(&node.style);

    // <br> forces a break.
    if let Some(dom) = &node.node {
        if dom.borrow().tag_eq_ignore_case("br") {
            // M20 Fase 1: COUNT only — a directly-pushed atom
            // (not via `mk`, so not in `SegAtomPathClone`).
            record_sub_count(SubCount::SegAtomicPush, 1);
            collector.atoms.push(Atom {
                kind: AtomKind::Break,
                node: element.clone(),
                leaf_path: path,
                family: font_family(&node.style),
                font_size,
                weight,
                line_height,
                va,
                text: empty_text(),
                text_start: 0,
                text_end: 0,
                pad_left: 0.0,
                pad_right: 0.0,
                width: 0.0,
                height: 0.0,
                baseline_off: 0.0,
            });
            return;
        }
    }

    if let Some(run) = node.text.clone() {
        // M18 Fase 1: one timer per text run around
        // `tokenize_text` (~2,800 sites on layout-10000
        // ≈ 0.36 ms distortion — stated). Measurement
        // inside is subtracted (see `SubTimer`).
        let _tok = SubTimer::new(SubBucket::SegTokenize, true);
        tokenize_text(run, &node.style, font_size, weight, line_height, va, element, path, collector);
        return;
    }

    // Atomic: inline-block / inline-flex / inline-grid / replaced
    // element / block child.
    if matches!(node.display, Display::InlineBlock | Display::InlineFlex | Display::InlineGrid)
        || is_replaced(node)
        || matches!(node.display, Display::Block | Display::FlowRoot | Display::Flex | Display::Grid)
    {
        let kind = if matches!(node.display, Display::Block | Display::FlowRoot | Display::Flex) {
            AtomKind::AtomicBlock
        } else {
            AtomKind::Atomic
        };
        // M20 Fase 1: COUNT only — a directly-pushed atom
        // (not via `mk`, so not in `SegAtomPathClone`).
        record_sub_count(SubCount::SegAtomicPush, 1);
        collector.atoms.push(Atom {
            kind,
            node: node.node.clone(),
            leaf_path: path,
            family: font_family(&node.style),
            font_size,
            weight,
            line_height,
            va,
            text: empty_text(),
            text_start: 0,
            text_end: 0,
            pad_left: 0.0,
            pad_right: 0.0,
            width: 0.0,
            height: 0.0,
            baseline_off: 0.0,
        });
        return;
    }

    // Inline element: frame for padding/border, recurse.
    // M20 Fase 1: one timer per inline container around the
    // frame work (padding + border + push). No measurer call
    // inside, so no measurement to subtract.
    let _frames = SubTimer::new(SubBucket::SegFrames, false);
    let pad = inline_padding(&node.style, font_size);
    let border = inline_border(&node.style, font_size);
    collector.frames.push(Frame {
        pad_left: pad.0 + border.0,
        pad_right: pad.1 + border.1,
        first_atom: None,
        last_atom: None,
    });
    drop(_frames);
    let child_count = node.children.len();
    let element = node.node.clone().or(element);
    // M18 Fase 1: one timer per inline container around the
    // recursion loop (nested sub-timers are exclusive).
    // Measurement inside is subtracted (see `SubTimer`).
    let _rec = SubTimer::new(SubBucket::SegRecursion, true);
    for i in 0..child_count {
        let mut child_path = path.clone();
        child_path.push(i);
        let mut child = std::mem::replace(
            &mut node.children[i],
            LayoutNode::new(None, Display::Inline, Rc::new(ComputedStyle::default())),
        );
        // M18 Fase 1: COUNT only — one placeholder replace (and
        // one `child_path` clone) per loop iteration.
        record_sub_count(SubCount::SegPlaceholderReplace, 1);
        collect_atoms(&mut child, child_path, element.clone(), collector, font_size, weight);
        node.children[i] = child;
    }
    drop(_rec);
    collector.close_frame();
}

fn is_replaced(node: &LayoutNode) -> bool {
    // M18 Fase 1: COUNT only (no timer — one
    // `to_ascii_lowercase()` per call); the unit cost comes
    // from the micro-benchmark.
    record_sub_count(SubCount::SegIsReplacedLower, 1);
    match &node.node {
        Some(dom) => {
            let borrowed = dom.borrow();
            matches!(
                borrowed.tag_name().map(|t| t.to_ascii_lowercase()).as_deref(),
                Some("img") | Some("input") | Some("video") | Some("canvas") | Some("iframe")
            )
        }
        None => false,
    }
}

/// (left, right) padding in px for an inline element.
fn inline_padding(style: &ComputedStyle, font_size: f32) -> (f32, f32) {
    use crate::lengths::resolve_length;
    use crate::geometry::LayoutSize;
    let l = style
        .get(PropertyId::PaddingLeft)
        .and_then(|v| resolve_length(v, font_size, font_size, LayoutSize::zero(), None))
        .unwrap_or(0.0)
        .max(0.0);
    let r = style
        .get(PropertyId::PaddingRight)
        .and_then(|v| resolve_length(v, font_size, font_size, LayoutSize::zero(), None))
        .unwrap_or(0.0)
        .max(0.0);
    (l, r)
}

fn inline_border(style: &ComputedStyle, font_size: f32) -> (f32, f32) {
    use crate::lengths::border_width;
    let w = border_width(style, font_size, font_size);
    (w, w)
}

/// Split a text run into Word/Space/Break atoms per `white-space`.
/// M13: atoms are slices of the shared run (`Rc<str>` + byte range)
/// — no per-word `String`, no `c.to_string()` per space. The atom
/// sequence (kinds, widths, order) is identical to before.
#[allow(clippy::too_many_arguments)]
fn tokenize_text(
    run: Rc<str>,
    style: &ComputedStyle,
    font_size: f32,
    weight: u16,
    line_height: f32,
    va: VaKind,
    element: Option<NodeRef>,
    path: Vec<usize>,
    collector: &mut Collector,
) {
    let text: &str = &run;
    let ws = style_keyword(style, PropertyId::WhiteSpace).unwrap_or("normal");
    let family = font_family(style);
    let space_w = {
        let _m = PhaseTimer::new(Phase::InlineMeasurement);
        collector.ctx.measurer.measure_text(" ", font_size, &family, weight)
    };
    let mk = |kind: AtomKind, start: u32, end: u32, width: f32| {
        // M18 Fase 1: COUNT only — one `path.clone()` per
        // atom built (the M13 deviation: "the clearest next
        // allocation target"); the unit cost comes from the
        // micro-benchmark.
        record_sub_count(SubCount::SegAtomPathClone, 1);
        Atom {
            kind,
            node: element.clone(),
            leaf_path: path.clone(),
            family: family.clone(),
            font_size,
            weight,
            line_height,
            va,
            text: run.clone(),
            text_start: start,
            text_end: end,
            pad_left: 0.0,
            pad_right: 0.0,
            width,
            height: 0.0,
            baseline_off: 0.0,
        }
    };
    let mk_break = || {
        record_sub_count(SubCount::SegAtomPathClone, 1);
        Atom {
            kind: AtomKind::Break,
            node: element.clone(),
            leaf_path: path.clone(),
            family: family.clone(),
            font_size,
            weight,
            line_height,
            va,
            text: empty_text(),
            text_start: 0,
            text_end: 0,
            pad_left: 0.0,
            pad_right: 0.0,
            width: 0.0,
            height: 0.0,
            baseline_off: 0.0,
        }
    };
    // M20 Fase 1: one timer per text run around the char scan
    // (the `match ws` block: the `pre` / `pre-wrap` inline
    // loop + the `tokenize_collapsed` calls). Measurement
    // inside (per-word measures) is subtracted. The `mk` /
    // `mk_break` calls inside the loop are INCLUDED — they
    // cannot be excluded without per-atom timers, which are
    // forbidden; the atom-build cost is derived from COUNT ×
    // unit cost instead (see `PERFORMANCE_EVALUATION.md`
    // §16).
    let _scan = SubTimer::new(SubBucket::SegCharScan, true);
    match ws {
        "pre" | "pre-wrap" => {
            // Preserve spaces and newlines; wrap only for pre-wrap.
            let mut seg_start = 0usize;
            for (si, segment) in text.split('\n').enumerate() {
                if si > 0 {
                    collector.push_atom(mk_break());
                }
                let mut word_start: Option<usize> = None;
                for (i, c) in segment.char_indices() {
                    if c == ' ' || c == '\t' {
                        if let Some(s) = word_start.take() {
                            let word = &segment[s..i];
                            let w = {
                                let _m = PhaseTimer::new(Phase::InlineMeasurement);
                                collector.ctx.measurer.measure_text(word, font_size, &family, weight)
                            };
                            collector.push_atom(mk(
                                AtomKind::Word,
                                (seg_start + s) as u32,
                                (seg_start + i) as u32,
                                w,
                            ));
                        }
                        let w = if c == '\t' { space_w * 4.0 } else { space_w };
                        collector.push_atom(mk(
                            AtomKind::Space,
                            (seg_start + i) as u32,
                            (seg_start + i + c.len_utf8()) as u32,
                            w,
                        ));
                    } else if word_start.is_none() {
                        word_start = Some(i);
                    }
                }
                if let Some(s) = word_start {
                    let word = &segment[s..];
                    let w = {
                        let _m = PhaseTimer::new(Phase::InlineMeasurement);
                        collector.ctx.measurer.measure_text(word, font_size, &family, weight)
                    };
                    collector.push_atom(mk(
                        AtomKind::Word,
                        (seg_start + s) as u32,
                        (seg_start + segment.len()) as u32,
                        w,
                    ));
                }
                seg_start += segment.len() + 1; // +1 for the '\n'
            }
        }
        "pre-line" => {
            let mut seg_start = 0usize;
            for (si, segment) in text.split('\n').enumerate() {
                if si > 0 {
                    collector.push_atom(mk_break());
                }
                tokenize_collapsed(segment, seg_start as u32, font_size, weight, collector, &family, space_w, &mk);
                seg_start += segment.len() + 1;
            }
        }
        _ => {
            // normal / nowrap / break-spaces: collapse whitespace runs.
            tokenize_collapsed(text, 0, font_size, weight, collector, &family, space_w, &mk);
        }
    }
    drop(_scan);
}

#[allow(clippy::too_many_arguments)]
fn tokenize_collapsed(
    text: &str,
    text_base: u32,
    font_size: f32,
    weight: u16,
    collector: &mut Collector,
    family: &str,
    space_w: f32,
    mk: &dyn Fn(AtomKind, u32, u32, f32) -> Atom,
) {
    // `text` is a slice of the shared run starting at byte offset
    // `text_base`; words and spaces are recorded as ranges within
    // the run, never as fresh Strings.
    let base = text_base as usize;
    let mut word_start: Option<usize> = None;
    for (i, c) in text.char_indices() {
        if c.is_whitespace() {
            if let Some(s) = word_start.take() {
                let word = &text[s..i];
                let w = {
                    let _m = PhaseTimer::new(Phase::InlineMeasurement);
                    collector.ctx.measurer.measure_text(word, font_size, family, weight)
                };
                collector.push_atom(mk(AtomKind::Word, (base + s) as u32, (base + i) as u32, w));
            }
            collector.push_atom(mk(
                AtomKind::Space,
                (base + i) as u32,
                (base + i + c.len_utf8()) as u32,
                space_w,
            ));
        } else if word_start.is_none() {
            word_start = Some(i);
        }
    }
    if let Some(s) = word_start {
        let word = &text[s..];
        let w = {
            let _m = PhaseTimer::new(Phase::InlineMeasurement);
            collector.ctx.measurer.measure_text(word, font_size, family, weight)
        };
        collector.push_atom(mk(AtomKind::Word, (base + s) as u32, (base + text.len()) as u32, w));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    use crate::geometry::LayoutSize;
    use crate::layout::layout_document;
    use crate::text::FixedMeasurer;
    use crate::tree::LayoutTree;
    use veyra_dom::traversal::get_elements_by_tag_name;
    use veyra_dom::{Document, NodeRef};
    use veyra_style::StyleEngine;

    /// Parse + style + layout at 800x600 with the deterministic
    /// FixedMeasurer(0.5) (8px per char at 16px font).
    fn layout_html(html: &str) -> (Document, LayoutTree) {
        let doc = veyra_html::parse_document(html).document;
        let mut engine = StyleEngine::new();
        let styles = engine.compute(&doc);
        let tree = layout_document(&doc, &styles, LayoutSize::new(800.0, 600.0), &FixedMeasurer(0.5));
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

    fn test_context<'a>(measurer: &'a FixedMeasurer) -> LayoutContext<'a> {
        LayoutContext {
            viewport: LayoutSize::new(800.0, 600.0),
            measurer,
            root_font_size: 16.0,
            reuse: None,
            measurer_id: 0,
        }
    }

    fn fragment_texts(node: &LayoutNode, out: &mut Vec<String>) {
        for line in &node.lines {
            for frag in &line.fragments {
                if !frag.text().is_empty() {
                    out.push(frag.text().to_string());
                }
            }
        }
        for child in &node.children {
            fragment_texts(child, out);
        }
    }

    fn all_fragment_texts(tree: &LayoutTree) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(root) = &tree.root {
            fragment_texts(root, &mut out);
        }
        out
    }

    /// M13 Part C (1): all Word/Space atoms from one text run share
    /// ONE allocation — `Rc::ptr_eq` against the run.
    #[test]
    fn atoms_share_one_rc() {
        let run: Rc<str> = Rc::from("hello world foo bar");
        let measurer = FixedMeasurer(0.5);
        let ctx = test_context(&measurer);
        let mut collector = Collector {
            ctx: &ctx,
            atoms: Vec::new(),
            abs: Vec::new(),
            frames: Vec::new(),
        };
        let style = ComputedStyle::default();
        tokenize_text(
            run.clone(),
            &style,
            16.0,
            400,
            19.2,
            VaKind::Baseline,
            None,
            vec![0],
            &mut collector,
        );
        // 4 words + 3 spaces.
        assert_eq!(collector.atoms.len(), 7);
        for a in &collector.atoms {
            assert!(
                Rc::ptr_eq(&a.text, &run),
                "atom kind {:?} does not share the run Rc",
                a.kind
            );
        }
        let words: Vec<&str> = collector
            .atoms
            .iter()
            .filter(|a| a.kind == AtomKind::Word)
            .map(|a| a.text())
            .collect();
        assert_eq!(words, vec!["hello", "world", "foo", "bar"]);
        let spaces: Vec<&str> = collector
            .atoms
            .iter()
            .filter(|a| a.kind == AtomKind::Space)
            .map(|a| a.text())
            .collect();
        assert_eq!(spaces, vec![" ", " ", " "]);
    }

    /// M13 Part C (2): atom/fragment slices equal the original
    /// strings, including a `pre` fixture with tabs and a
    /// `pre-line` fixture.
    #[test]
    fn fragment_text_slices() {
        // Normal collapsing.
        let (_doc, tree) = layout_html("<body style=\"margin:0\"><p style=\"margin:0\">hello world</p></body>");
        assert_eq!(all_fragment_texts(&tree), vec!["hello", "world"]);

        // `pre` with tabs: fragments are the words; the tab itself
        // is a Space atom slicing the tab out of the run.
        let (_doc, tree) = layout_html(
            "<body style=\"margin:0\"><p style=\"margin:0;white-space:pre\">a\tb c</p></body>",
        );
        assert_eq!(all_fragment_texts(&tree), vec!["a", "b", "c"]);

        // Atom-level: the tab Space atom's slice is the tab char.
        let doc = veyra_html::parse_document("<p style=\"white-space:pre\">a\tb c</p>").document;
        let mut engine = StyleEngine::new();
        let styles = engine.compute(&doc);
        let p = get_elements_by_tag_name(&doc.root, "p")[0].clone();
        let style = styles.get(&p).expect("p style");
        let run: Rc<str> = Rc::from("a\tb c");
        let measurer = FixedMeasurer(0.5);
        let ctx = test_context(&measurer);
        let mut collector = Collector {
            ctx: &ctx,
            atoms: Vec::new(),
            abs: Vec::new(),
            frames: Vec::new(),
        };
        tokenize_text(
            run.clone(),
            style,
            16.0,
            400,
            19.2,
            VaKind::Baseline,
            None,
            vec![0],
            &mut collector,
        );
        let kinds: Vec<AtomKind> = collector.atoms.iter().map(|a| a.kind).collect();
        assert_eq!(
            kinds,
            vec![
                AtomKind::Word,
                AtomKind::Space,
                AtomKind::Word,
                AtomKind::Space,
                AtomKind::Word
            ]
        );
        assert_eq!(collector.atoms[1].text(), "\t", "tab Space atom must slice the tab");
        assert_eq!(collector.atoms[3].text(), " ");
        for a in &collector.atoms {
            assert!(Rc::ptr_eq(&a.text, &run));
        }

        // `pre-line`: newlines force breaks, words slice back.
        let (_doc, tree) = layout_html(
            "<body style=\"margin:0\"><p style=\"margin:0;white-space:pre-line\">one\ntwo three</p></body>",
        );
        assert_eq!(all_fragment_texts(&tree), vec!["one", "two", "three"]);
    }

    /// M13 Part C (3): the flat frag Vec is sorted by path AND
    /// every lookup returns the same rect the old HashMap returned
    /// (both built in the test from the same insert sequence).
    #[test]
    fn frag_vec_sorted_and_equivalent() {
        // y=88.0 exercises the f32 self-union rounding quirk (see
        // `frag_insert`): (y+h)-y != h there, so the HashMap
        // comparison also proves the quirk is replicated.
        let rect = |x: f32, w: f32| LayoutRect::new(x, 88.0, w, 19.2);
        // Nested-inline DFS order, with a duplicate path (one
        // leaf's words split across two lines) to exercise union.
        let inserts: Vec<(Vec<usize>, LayoutRect)> = vec![
            (vec![0], rect(0.0, 16.0)),
            (vec![0, 1, 0], rect(16.0, 8.0)),
            (vec![0, 1, 0], rect(24.0, 8.0)),
            (vec![1], rect(32.0, 16.0)),
            (vec![2, 0], rect(48.0, 8.0)),
        ];
        let mut frags: Vec<(Vec<usize>, LayoutRect)> = Vec::new();
        let mut map: HashMap<Vec<usize>, LayoutRect> = HashMap::new();
        for (p, r) in &inserts {
            frag_insert(&mut frags, p.clone(), *r);
            let e = map.entry(p.clone()).or_insert(*r);
            *e = e.union(*r);
        }
        assert!(
            frags.windows(2).all(|w| w[0].0 < w[1].0),
            "frag Vec must be strictly increasing by path: {frags:?}"
        );
        for (p, _) in &inserts {
            assert_eq!(
                frag_lookup(&frags, p),
                map.get(p).copied(),
                "lookup mismatch for path {p:?}"
            );
        }
        assert_eq!(frag_lookup(&frags, &[9]), None);
        // The unioned rect for the duplicated path is identical
        // bit-for-bit, quirk included.
        assert_eq!(
            frag_lookup(&frags, &[0, 1, 0]),
            map.get(&vec![0, 1, 0]).copied()
        );

        // End-to-end: nested inline really lays out, and the
        // `debug_assert!` on frag order runs on every layout in
        // this test binary. <b> = "a " + "b" + " c" = 16+8+16 px.
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><p style=\"margin:0\"><b>a <i>b</i> c</b> d</p></body>",
        );
        let b = box_of(&tree, &doc, "b", 0);
        approx(b.box_model.content.x, 0.0);
        approx(b.box_model.content.width, 40.0);
        approx(b.box_model.content.height, 19.2);
        let i = box_of(&tree, &doc, "i", 0);
        approx(i.box_model.content.x, 16.0);
        approx(i.box_model.content.width, 8.0);
    }

    /// M13 Part C (4): Break and Atomic atoms (no source run) share
    /// the one empty `Rc` — no allocation per atom.
    #[test]
    fn empty_text_atoms_share_one_rc() {
        let doc = veyra_html::parse_document("<p style=\"white-space:pre\">a\nb</p>").document;
        let mut engine = StyleEngine::new();
        let styles = engine.compute(&doc);
        let p = get_elements_by_tag_name(&doc.root, "p")[0].clone();
        let style = styles.get(&p).expect("p style");
        let measurer = FixedMeasurer(0.5);
        let ctx = test_context(&measurer);

        // Break atoms from two independent tokenize runs.
        let mut c1 = Collector {
            ctx: &ctx,
            atoms: Vec::new(),
            abs: Vec::new(),
            frames: Vec::new(),
        };
        tokenize_text(
            Rc::from("a\nb"),
            style,
            16.0,
            400,
            19.2,
            VaKind::Baseline,
            None,
            vec![0],
            &mut c1,
        );
        let br1 = c1
            .atoms
            .iter()
            .find(|a| a.kind == AtomKind::Break)
            .expect("Break atom");
        assert!(br1.text().is_empty());
        assert!(Rc::ptr_eq(&br1.text, &empty_text()));

        let mut c2 = Collector {
            ctx: &ctx,
            atoms: Vec::new(),
            abs: Vec::new(),
            frames: Vec::new(),
        };
        tokenize_text(
            Rc::from("x\ny"),
            style,
            16.0,
            400,
            19.2,
            VaKind::Baseline,
            None,
            vec![0],
            &mut c2,
        );
        let br2 = c2
            .atoms
            .iter()
            .find(|a| a.kind == AtomKind::Break)
            .expect("Break atom");
        assert!(Rc::ptr_eq(&br1.text, &br2.text), "Break atoms must share one empty Rc");

        // Atomic atom via collect_atoms on a bare inline-block node.
        let mut node = LayoutNode::new(None, Display::InlineBlock, Rc::new(ComputedStyle::default()));
        let mut c3 = Collector {
            ctx: &ctx,
            atoms: Vec::new(),
            abs: Vec::new(),
            frames: Vec::new(),
        };
        collect_atoms(&mut node, vec![0], None, &mut c3, 16.0, 400);
        let atomic = c3
            .atoms
            .iter()
            .find(|a| a.kind == AtomKind::Atomic)
            .expect("Atomic atom");
        assert!(atomic.text().is_empty());
        assert!(
            Rc::ptr_eq(&atomic.text, &br1.text),
            "Atomic atoms must share the same empty Rc as Break atoms"
        );
    }

    /// M20 Fase 1 scratch micro-benchmark, kept as a test (M17
    /// precedent — test-only code, zero production impact). It
    /// times each named segmentation suspect's unit cost in a
    /// tight loop and cross-checks the Fase 1 derivation:
    /// atom-build = COUNT × `mk` unit vs the measured
    /// `seg-char-scan` loop, prologue / replace / atomic
    /// estimates vs `seg-recursion`, and the tokenize
    /// overhead vs `seg-tokenize` (exclusive — the char-scan
    /// timer nests inside it).
    ///
    /// DEVIATION from the plan's literal "char-scan EXCLUDES
    /// `mk` by nesting": that is unimplementable without
    /// per-atom timers, which the plan itself forbids
    /// (14,000 sites). The `seg-char-scan` timer therefore
    /// INCLUDES the `mk` calls; the char-scan-exclusive
    /// cost is derived (loop − atom-build) and cross-checked
    /// the same way. The derived quantities are the plan's;
    /// only the measurement route differs.
    ///
    /// The cross-checks are STRUCTURAL (parts cannot exceed
    /// their wholes by more than 50%) plus the [0.5, 1.5]
    /// window where it applies; ratios are PRINTED for the
    /// §16 table (M18/M19 precedent: hot-key unit costs are
    /// a LOWER bound — cold lookups run 3–6× hotter — so a
    /// ratio < 1 is a finding, not a failure).
    #[test]
    fn m20_microbenchmark_split_sane() {
        use crate::probe_stats::{
            phase_stats, reset_phase_stats, reset_probe_stats, reset_sub_stats, sub_stats,
        };
        use std::hint::black_box;
        use std::time::Instant;

        fn article_markup(repeat: usize) -> String {
            let mut out =
                String::from("<!DOCTYPE html><html><head><title>Bench</title></head><body>");
            for i in 0..repeat {
                out.push_str(&format!(
                    "<article><h2>Heading {i}</h2><p>Some <b>bold</b> and <a href=\"/x\">linked</a> text with &amp; entities.</p><ul><li>one</li><li>two</li></ul></article>"
                ));
            }
            out.push_str("</body></html>");
            out
        }

        // Same fixture shape as the bench's layout-10000.
        let html = article_markup(700);
        let doc = veyra_html::parse_document(&html).document;
        let mut engine = StyleEngine::new();
        let styles = engine.compute(&doc);

        // Seven measured passes, bench discipline (M14
        // lesson: a single debug pass under parallel test
        // load flakes wall-time assertions).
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

        // A <b> element (for the `mk` element clone, the
        // `is_replaced` unit and the `<br>`-check unit) and a
        // <p> element (for the borrow in the check).
        let b_node = el(&doc, "b", 0);
        let p_node = el(&doc, "p", 0);
        let tree = layout_document(
            &doc,
            &styles,
            LayoutSize::new(800.0, 600.0),
            &FixedMeasurer(0.5),
        );
        let b_box = tree.find_by_node(&b_node).expect("b box");

        const ITERS: u64 = 200_000;
        let per_call =
            |total: std::time::Duration, iters: u64| total.as_nanos() as f64 / iters as f64;

        // (i) An `Instant` pair alone (the probe-overhead
        // yardstick).
        let started = Instant::now();
        for _ in 0..ITERS {
            let s = Instant::now();
            black_box(s.elapsed());
        }
        let instant_ns = per_call(started.elapsed(), ITERS);

        // (ii) `SubTimer` cycle + in-interval, measured from
        // an empty-timer loop (M19 method): the bucket
        // accumulation per timer is the in-interval cost;
        // the outer wall time per iteration is the cycle.
        reset_sub_stats();
        let started = Instant::now();
        for _ in 0..ITERS {
            let _t = SubTimer::new(SubBucket::SegFrames, false);
            drop(_t);
        }
        let subtimer_cycle_ns = per_call(started.elapsed(), ITERS);
        let subtimer_in_interval_ns =
            sub_stats().seg_frames.nanos as f64 / ITERS as f64;
        let subtimer_outside_ns = subtimer_cycle_ns - subtimer_in_interval_ns;

        // (iii) Same for `PhaseTimer` (the measurement-timer
        // bookkeeping that lands in the segmentation total
        // but outside every bucket — needed for the
        // seg-of-seg reconciliation).
        reset_phase_stats();
        let started = Instant::now();
        for _ in 0..ITERS {
            let _t = PhaseTimer::new(Phase::InlineMeasurement);
            drop(_t);
        }
        let phasetimer_cycle_ns = per_call(started.elapsed(), ITERS);
        let phasetimer_in_interval_ns =
            phase_stats().inline_measurement.nanos as f64 / ITERS as f64;
        let phasetimer_outside_ns = phasetimer_cycle_ns - phasetimer_in_interval_ns;

        // (iv) `resolve_font_size` + `resolve_font_weight` +
        // `va_from_style` on a default style.
        let style = ComputedStyle::default();
        let started = Instant::now();
        for _ in 0..ITERS {
            let s = black_box(resolve_font_size(&style, 16.0, 16.0));
            black_box(s);
        }
        let font_size_ns = per_call(started.elapsed(), ITERS);
        let started = Instant::now();
        for _ in 0..ITERS {
            let w = black_box(resolve_font_weight(&style, 400));
            black_box(w);
        }
        let font_weight_ns = per_call(started.elapsed(), ITERS);
        let started = Instant::now();
        for _ in 0..ITERS {
            let v = black_box(va_from_style(&style));
            black_box(v);
        }
        let va_ns = per_call(started.elapsed(), ITERS);

        // (v) `font_family` (the `Rc<str>` built per atom in
        // the M13 deviation note — measured here, not assumed).
        let started = Instant::now();
        for _ in 0..ITERS {
            let f = black_box(font_family(&style));
            black_box(f);
        }
        let family_ns = per_call(started.elapsed(), ITERS);

        // (vi) `style_keyword(WhiteSpace)` + `font_family`
        // (the `tokenize_text` prologue, for the tokenize
        // overhead cross-check).
        let started = Instant::now();
        for _ in 0..ITERS {
            let w = black_box(style_keyword(&style, PropertyId::WhiteSpace));
            let f = black_box(font_family(&style));
            black_box((w, f));
        }
        let tok_prologue_ns = per_call(started.elapsed(), ITERS);

        // (vii) The `mk` body: `path.clone()` +
        // `element.clone()` + `family.clone()` + `run.clone()`
        // + the `Atom` literal — exactly as `tokenize_text`
        // builds each atom.
        let run: Rc<str> = Rc::from("Some bold and linked text with & entities.");
        let family: Rc<str> = Rc::from("DejaVu Sans");
        let path: Vec<usize> = vec![0, 1];
        let element: Option<NodeRef> = Some(b_node.clone());
        let started = Instant::now();
        for _ in 0..ITERS {
            let atom = Atom {
                kind: AtomKind::Word,
                node: element.clone(),
                leaf_path: path.clone(),
                family: family.clone(),
                font_size: 16.0,
                weight: 400,
                line_height: 19.2,
                va: VaKind::Baseline,
                text: run.clone(),
                text_start: 0,
                text_end: 4,
                pad_left: 0.0,
                pad_right: 0.0,
                width: 40.0,
                height: 0.0,
                baseline_off: 0.0,
            };
            black_box(atom);
        }
        let mk_ns = per_call(started.elapsed(), ITERS);

        // (viii) `path.clone()` alone (len 2 — the
        // `child_path` clone per recursion-loop iteration).
        let started = Instant::now();
        for _ in 0..ITERS {
            let cloned = black_box(&path).clone();
            black_box(cloned);
        }
        let path_clone_ns = per_call(started.elapsed(), ITERS);

        // (ix) Placeholder construction (`Rc::new
        // (ComputedStyle::default())`) + `mem::swap` of two
        // `LayoutNode`s (the `mem::replace` move, measured
        // without dropping anything — the real code moves the
        // child out and back, it never drops it in the loop).
        let started = Instant::now();
        for _ in 0..ITERS {
            let ph = Rc::new(ComputedStyle::default());
            black_box(ph);
        }
        let placeholder_ns = per_call(started.elapsed(), ITERS);
        let mut x = LayoutNode::new(None, Display::Inline, Rc::new(ComputedStyle::default()));
        let mut y = LayoutNode::new(None, Display::Inline, Rc::new(ComputedStyle::default()));
        let started = Instant::now();
        for _ in 0..ITERS {
            std::mem::swap(&mut x, &mut y);
            black_box(&x);
        }
        let swap_ns = per_call(started.elapsed(), ITERS);

        // (x) `inline_padding` + `inline_border` + the
        // `Frame` push (the `SegFrames` unit).
        let started = Instant::now();
        let mut frames: Vec<Frame> = Vec::new();
        for _ in 0..ITERS {
            let pad = inline_padding(&style, 16.0);
            let border = inline_border(&style, 16.0);
            frames.push(Frame {
                pad_left: pad.0 + border.0,
                pad_right: pad.1 + border.1,
                first_atom: None,
                last_atom: None,
            });
            if frames.len() >= 1024 {
                frames.clear();
            }
        }
        let frames_unit_ns = per_call(started.elapsed(), ITERS);
        black_box(frames.len());

        // (xi) The `<br>` check: borrow + `tag_eq_ignore_case`.
        let started = Instant::now();
        for _ in 0..ITERS {
            let borrowed = p_node.borrow();
            let hit = borrowed.tag_eq_ignore_case("br");
            black_box(hit);
        }
        let br_check_ns = per_call(started.elapsed(), ITERS);

        // (xii) `is_replaced` on a real `<b>` layout node
        // (borrow + lowercase + matches).
        let started = Instant::now();
        for _ in 0..ITERS {
            let r = black_box(is_replaced(b_box));
            black_box(r);
        }
        let is_replaced_ns = per_call(started.elapsed(), ITERS);

        // (xiii) The char-scan skeleton: `char_indices` +
        // `is_whitespace` + word-start tracking, exactly as
        // `tokenize_collapsed` scans (no measure calls, no
        // `mk`) — per char.
        let text = "Some bold and linked text with & entities.";
        let chars = text.chars().count() as u64;
        let started = Instant::now();
        for _ in 0..ITERS {
            let mut word_start: Option<usize> = None;
            let mut words = 0u32;
            for (i, c) in text.char_indices() {
                if c.is_whitespace() {
                    if word_start.take().is_some() {
                        words += 1;
                    }
                } else if word_start.is_none() {
                    word_start = Some(i);
                }
            }
            black_box(words);
        }
        let scan_char_ns = per_call(started.elapsed(), ITERS) / chars as f64;

        println!(
            "M20 micro-benchmark (ns/call, {ITERS} iters): instant-pair {instant_ns:.1}, subtimer-cycle {subtimer_cycle_ns:.1}, subtimer-in-interval {subtimer_in_interval_ns:.1}, subtimer-outside {subtimer_outside_ns:.1}, phasetimer-cycle {phasetimer_cycle_ns:.1}, phasetimer-in-interval {phasetimer_in_interval_ns:.1}, phasetimer-outside {phasetimer_outside_ns:.1}, font-size {font_size_ns:.1}, font-weight {font_weight_ns:.1}, va {va_ns:.1}, family {family_ns:.1}, tok-prologue {tok_prologue_ns:.1}, mk {mk_ns:.1}, path-clone {path_clone_ns:.1}, placeholder {placeholder_ns:.1}, swap {swap_ns:.1}, frames-unit {frames_unit_ns:.1}, br-check {br_check_ns:.1}, is-replaced {is_replaced_ns:.1}, scan-char {scan_char_ns:.1}"
        );
        assert!(instant_ns > 0.0, "instant-pair timed");
        assert!(subtimer_cycle_ns > 0.0, "subtimer cycle timed");
        assert!(subtimer_in_interval_ns > 0.0, "subtimer in-interval timed");
        assert!(phasetimer_cycle_ns > 0.0, "phasetimer cycle timed");
        assert!(phasetimer_in_interval_ns > 0.0, "phasetimer in-interval timed");
        assert!(font_size_ns > 0.0, "font-size timed");
        assert!(font_weight_ns > 0.0, "font-weight timed");
        assert!(va_ns > 0.0, "va timed");
        assert!(family_ns > 0.0, "family timed");
        assert!(tok_prologue_ns > 0.0, "tok-prologue timed");
        assert!(mk_ns > 0.0, "mk timed");
        assert!(path_clone_ns > 0.0, "path-clone timed");
        assert!(placeholder_ns > 0.0, "placeholder timed");
        assert!(swap_ns > 0.0, "swap timed");
        assert!(frames_unit_ns > 0.0, "frames unit timed");
        assert!(br_check_ns > 0.0, "br-check timed");
        assert!(is_replaced_ns > 0.0, "is-replaced timed");
        assert!(scan_char_ns > 0.0, "scan-char timed");

        // Derived estimates (ms per run — the 7-pass totals
        // divided by 7). Counts are exact (see
        // `segmentation_subcounters_partition`); unit costs
        // are the tight-loop numbers above.
        let runs = 7.0;
        let per_run = |total_ms: f64| total_ms / runs;
        let seg_total = per_run(phases.inline_segmentation.millis());
        let tokenize = per_run(sub.seg_tokenize.millis());
        let recursion = per_run(sub.seg_recursion.millis());
        let char_scan = per_run(sub.seg_char_scan.millis());
        let frames = per_run(sub.seg_frames.millis());
        let atom_build_est =
            sub.seg_atom_path_clone as f64 / runs * mk_ns / 1_000_000.0;
        let char_scan_excl = char_scan - atom_build_est;
        let tok_overhead_est = 5_600.0 * tok_prologue_ns / 1_000_000.0;
        // The `<br>` check runs only on the 1,400 element
        // nodes (text leaves have `node: None`); the rest of
        // the prologue runs on all 7,000 `collect_atoms`
        // calls.
        let prologue_unit_ns =
            font_size_ns + font_weight_ns + va_ns + br_check_ns * 1_400.0 / 7_000.0;
        let prologue_est = 7_000.0 * prologue_unit_ns / 1_000_000.0;
        let replace_unit_ns = path_clone_ns + placeholder_ns + swap_ns;
        let replace_est =
            sub.seg_placeholder_replace as f64 / runs * replace_unit_ns / 1_000_000.0;
        let atomic_est = sub.seg_is_replaced_lower as f64 / runs * is_replaced_ns
            / 1_000_000.0
            + sub.seg_atomic_push as f64 / runs * (family_ns + mk_ns) / 1_000_000.0;
        let recur_mech = recursion - prologue_est - replace_est - atomic_est;
        let seg_of_seg = seg_total - (tokenize + recursion + char_scan + frames);
        // Probe bookkeeping inside the segmentation total:
        // every SubTimer in the phase (~16,800/run: tokenize
        // 5,600 + recursion 4,200 + char-scan 5,600 + frames
        // 1,400) pays the outside-interval cost, and every
        // measurement timer created inside the phase pays
        // the PhaseTimer outside cost (bounded: at least the
        // 7,000 line-height + 5,600 space-width calls, at
        // most all 46,200 measurement calls per run).
        let subtimer_sites = 5_600.0 + 4_200.0 + 5_600.0 + 1_400.0;
        let subtimer_bookkeeping_ms =
            subtimer_sites * subtimer_outside_ns / 1_000_000.0;
        let phasetimer_bookkeeping_lo_ms =
            (7_000.0 + 5_600.0) * phasetimer_outside_ns / 1_000_000.0;
        let phasetimer_bookkeeping_hi_ms = 46_200.0 * phasetimer_outside_ns / 1_000_000.0;
        println!(
            "M20 derived (ms/run): seg-total {seg_total:.2}, tokenize {tokenize:.2}, recursion {recursion:.2}, char-scan {char_scan:.2}, frames {frames:.2}, atom-build-est {atom_build_est:.2}, char-scan-excl {char_scan_excl:.2}, tok-overhead {tokenize:.2} vs est {tok_overhead_est:.2}, prologue-est {prologue_est:.2}, replace-est {replace_est:.2}, atomic-est {atomic_est:.2}, recur-mech {recur_mech:.2}, seg-of-seg {seg_of_seg:.2}, subtimer-bookkeeping {subtimer_bookkeeping_ms:.2}, phasetimer-bookkeeping [{phasetimer_bookkeeping_lo_ms:.2}, {phasetimer_bookkeeping_hi_ms:.2}]"
        );

        // Structural guards (M18 pattern: parts ≤ wholes
        // with 50% tolerance for estimation error; ratios
        // are printed above, not forced).
        assert!(
            atom_build_est <= 1.5 * char_scan,
            "atom-build estimate fits inside the char-scan loop"
        );
        assert!(
            char_scan_excl >= -0.20 * char_scan,
            "char-scan-exclusive is not materially negative"
        );
        assert!(
            tok_overhead_est <= 1.5 * tokenize,
            "tokenize-prologue estimate fits inside tokenize"
        );
        assert!(
            prologue_est <= 1.5 * recursion,
            "prologue estimate fits inside recursion"
        );
        assert!(
            replace_est <= 1.5 * recursion,
            "replace estimate fits inside recursion"
        );
        assert!(
            atomic_est <= 1.5 * recursion,
            "atomic estimate fits inside recursion"
        );
        assert!(
            recur_mech >= -0.20 * recursion,
            "recursion mechanics residual is not materially negative"
        );
        assert!(
            frames <= 1.5 * seg_total,
            "frames fits inside segmentation"
        );
    }
}
