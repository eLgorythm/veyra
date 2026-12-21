//! Flexbox foundation (CSS Flexbox §9; M9 hardening).
//!
//! Implemented: row/column (+ reverse), wrap/wrap-reverse, order,
//! flex-grow/shrink/basis with iterative freezing (§9.7), min/max
//! clamping, `min-width: auto` → min-content (row), justify-content,
//! align-items (incl. stretch and real first-baseline), align-self,
//! align-content (incl. `normal` → stretch, single-line cross size
//! per §9.4 step 12), auto margins absorbing free space (§9.2),
//! gap, `flex-flow` shorthand (parsed in veyra-style).
//! NOT implemented: `flex-basis: content` is treated as `auto`
//! (max-content — the same value in this engine, see
//! LAYOUT_HARDENING_EVALUATION.md); `min-height: auto` on column
//! items is 0 (min-content height is not measured in M9).

use veyra_style::PropertyId;

use crate::geometry::{LayoutPoint, LayoutRect};
use crate::layout::{resolve_edges, AbsRecord, Cb, LayoutConstraints, LayoutContext};
use crate::lengths::{
    preferred_widths, resolve_font_size, resolve_font_weight, resolve_length,
    style_keyword, style_number,
};
use crate::tree::{Display, LayoutNode, Position};

fn is_row(direction: &str) -> bool {
    direction == "row" || direction == "row-reverse"
}

fn is_reverse(direction: &str) -> bool {
    direction == "row-reverse" || direction == "column-reverse"
}

/// Resolve flexible lengths on one flex line (CSS Flexbox §9.7).
///
/// Distributes the free space among unfrozen items, freezes any
/// item that would violate its min/max clamp (at the clamped value),
/// and redistributes the remainder — repeating until every item is
/// frozen. Items with zero grow/shrink factor (or that are already
/// frozen at their clamp) are frozen from the start. When the total
/// grow/shrink factor of the unfrozen items is < 1, only that
/// fraction of the free space is distributed (§9.7 step 5/6: "if the
/// sum of the flex factors is less than 1, multiply the initial free
/// space by the sum").
fn resolve_flexible_lengths(data: &mut [Item], line: &[usize], main: f32, gap_main: f32) {
    // Initial free space: container main size minus the items'
    // hypothetical sizes, margins, and gaps (§9.7 step 3).
    let used: f32 = line
        .iter()
        .map(|&di| data[di].hypothetical + data[di].margin_main)
        .sum::<f32>()
        + gap_main * line.len().saturating_sub(1) as f32;
    let mut free = main - used;
    for &di in line {
        data[di].main = data[di].hypothetical;
    }
    if free.abs() < 0.001 {
        return;
    }
    let growing = free > 0.0;
    // Freeze items that cannot flex in the needed direction (§9.7
    // step 2: "freeze any item whose flex factor is 0" — and any
    // item already at its clamp).
    let mut frozen: Vec<bool> = vec![false; data.len()];
    for &di in line {
        let item = &data[di];
        let factor = if growing { item.grow } else { item.shrink };
        if factor == 0.0
            || (growing && item.main >= item.max_main)
            || (!growing && item.main <= item.min_main)
        {
            frozen[di] = true;
        }
    }
    loop {
        // Sum the factors of the unfrozen items.
        let factor_sum: f32 = line
            .iter()
            .filter(|&&di| !frozen[di])
            .map(|&di| if growing { data[di].grow } else { data[di].shrink * data[di].hypothetical })
            .sum();
        if factor_sum <= 0.0 {
            break;
        }
        // Distribute only factor_sum of the free space when the sum
        // is < 1 (§9.7 steps 5/6).
        let distributable = if factor_sum < 1.0 { free * factor_sum } else { free };
        let mut min_violation: Option<(usize, f32)> = None;
        let mut max_violation: Option<(usize, f32)> = None;
        for &di in line {
            if frozen[di] {
                continue;
            }
            let item = &data[di];
            let share = if growing {
                distributable * item.grow / factor_sum
            } else {
                distributable * (item.shrink * item.hypothetical) / factor_sum
            };
            let target = item.hypothetical + share;
            if target < item.min_main {
                let v = min_violation.get_or_insert((di, f32::INFINITY));
                if item.min_main - target < v.1 {
                    *v = (di, item.min_main - target);
                }
            } else if target > item.max_main {
                let v = max_violation.get_or_insert((di, f32::INFINITY));
                if target - item.max_main < v.1 {
                    *v = (di, target - item.max_main);
                }
            }
        }
        // Freeze the item with the smallest violation (§9.7 step 5).
        let (freeze_di, clamp_to) = match (min_violation, max_violation) {
            (Some((di, dv)), Some((dj, mv))) => {
                if dv <= mv {
                    (di, data[di].min_main)
                } else {
                    (dj, data[dj].max_main)
                }
            }
            (Some((di, _)), None) => (di, data[di].min_main),
            (None, Some((di, _))) => (di, data[di].max_main),
            (None, None) => {
                // No violations: distribute and finish.
                for &di in line {
                    if frozen[di] {
                        continue;
                    }
                    let item = &data[di];
                    let share = if growing {
                        distributable * item.grow / factor_sum
                    } else {
                        distributable * (item.shrink * item.hypothetical) / factor_sum
                    };
                    data[di].main = item.hypothetical + share;
                }
                break;
            }
        };
        // Freeze at the clamped value and recompute the remaining
        // free space from the frozen items' actual sizes.
        data[freeze_di].main = clamp_to;
        frozen[freeze_di] = true;
        let used_now: f32 = line
            .iter()
            .map(|&di| data[di].main + data[di].margin_main)
            .sum::<f32>()
            + gap_main * line.len().saturating_sub(1) as f32;
        free = main - used_now;
        if line.iter().all(|&di| frozen[di]) {
            break;
        }
        // When the remaining free space has flipped sign (e.g. a
        // min-clamp pushed the line over), the unfrozen items stay
        // at their hypothetical sizes (§9.7: once frozen, an item's
        // size does not change).
        if (growing && free <= 0.0) || (!growing && free >= 0.0) {
            break;
        }
    }
    // Items never reached keep their hypothetical size; clamp
    // defensively (already enforced by freezing).
    for &di in line {
        data[di].main = data[di].main.clamp(data[di].min_main, data[di].max_main);
    }
}

/// Per-item flex data (see `item_flex_data`).
struct Item {
    idx: usize,
    /// Hypothetical main size (CSS Flexbox §9.7 step 2):
    /// flex-basis clamped by min/max.
    hypothetical: f32,
    grow: f32,
    shrink: f32,
    min_main: f32,
    max_main: f32,
    margin_main: f32,
    /// Specified main-axis margins (auto margins count as 0 here;
    /// their resolved values are computed per line in the placement
    /// pass, §9.2).
    margin_main_start: f32,
    margin_main_end: f32,
    margin_main_start_auto: bool,
    margin_main_end_auto: bool,
    margin_cross: f32,
    cross: f32,       // natural cross content size (measured)
    cross_definite: Option<f32>,
    align_self: String,
    /// First-baseline offset from the item's content top (0 when the
    /// item has no baseline; measured by a probe layout). Only
    /// computed when some item on a line needs baseline alignment.
    baseline_off: f32,
    /// Cross-axis margin/border/padding split, for converting the
    /// content-top baseline into a margin-box offset.
    cross_margin_start: f32,
    cross_margin_end: f32,
    cross_pb_start: f32,
    cross_pb_end: f32,
    main: f32,        // resolved main content size
    line: usize,
}

/// Hypothetical cross content size: definite cross size, else the
/// measured cross size (pre-stretch, CSS Flexbox §9.4 step 7).
fn hypo_cross_content(item: &Item) -> f32 {
    item.cross_definite.unwrap_or(item.cross)
}

/// Hypothetical outer cross size: margins + border/padding +
/// content (§9.4: line cross sizes are outer sizes).
fn hypo_outer_cross(item: &Item) -> f32 {
    item.cross_margin_start
        + item.cross_pb_start
        + hypo_cross_content(item)
        + item.cross_pb_end
        + item.cross_margin_end
}

/// Hypothetical margin-box baseline offset (§9.4 step 9): the real
/// first baseline where one exists, else the synthesized baseline
/// (the bottom margin edge).
fn hypo_margin_baseline(item: &Item) -> f32 {
    if item.baseline_off > 0.0 {
        item.cross_margin_start + item.cross_pb_start + item.baseline_off
    } else {
        hypo_outer_cross(item)
    }
}

/// Lay out a flex container. The container's content rect (x/y/width)
/// is already set; `main_size`/`cross_size` are the definite sizes in
/// the main/cross axes (None = auto). Returns (content height in the
/// container's own axes — i.e. cross size for row, main size for
/// column — and out-of-flow records).
#[allow(clippy::too_many_arguments)]
pub(crate) fn layout_flex(
    node: &mut LayoutNode,
    ctx: &LayoutContext,
    cb: &Cb,
    parent_font_size: f32,
    parent_weight: u16,
    main_size: Option<f32>,
    cross_size: Option<f32>,
) -> (f32, Vec<AbsRecord>) {
    let font_size = resolve_font_size(&node.style, parent_font_size, ctx.root_font_size);
    let weight = resolve_font_weight(&node.style, parent_weight);
    let direction = style_keyword(&node.style, PropertyId::FlexDirection).unwrap_or("row");
    let row = is_row(direction);
    let reverse = is_reverse(direction);
    let wrap = style_keyword(&node.style, PropertyId::FlexWrap).unwrap_or("nowrap");
    let justify = style_keyword(&node.style, PropertyId::JustifyContent).unwrap_or("flex-start");
    let align_items = style_keyword(&node.style, PropertyId::AlignItems).unwrap_or("stretch");
    let align_content = style_keyword(&node.style, PropertyId::AlignContent).unwrap_or("normal");
    let content_x = node.box_model.content.x;
    let content_y = node.box_model.content.y;
    let content_w = node.box_model.content.width;
    let content_h = node.box_model.content.height; // provisional (0 when auto)

    // Gaps: percentages resolve against the container content size
    // in that axis (0 when indefinite).
    let gap_main = resolve_gap(node, true, row, content_w, content_h, font_size);
    let gap_cross = resolve_gap(node, false, row, content_w, content_h, font_size);

    // --- collect items (stable sort by `order`) ---
    let mut items: Vec<usize> = Vec::new();
    let mut abs: Vec<AbsRecord> = Vec::new();
    for (i, child) in node.children.iter().enumerate() {
        if matches!(child.position, Position::Absolute | Position::Fixed) {
            abs.push(AbsRecord { path: vec![i], static_x: content_x, static_y: content_y });
        } else {
            items.push(i);
        }
    }
    let orders: Vec<f64> = items
        .iter()
        .map(|&i| style_number(&node.children[i].style, PropertyId::Order).unwrap_or(0.0))
        .collect();
    let mut order_pairs: Vec<(usize, f64)> = items.into_iter().zip(orders).collect();
    order_pairs.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
    let items: Vec<usize> = order_pairs.into_iter().map(|(i, _)| i).collect();

    // --- per-item flex data ---
    // A baseline probe is needed for every item on a line when any
    // item on that line is baseline-aligned (§9.4 step 9: the line
    // baseline is the maximum baseline of the items on the line —
    // real first baselines where they exist, synthesized otherwise).
    let need_baseline = align_items == "baseline"
        || items.iter().any(|&i| {
            style_keyword(&node.children[i].style, PropertyId::AlignSelf) == Some("baseline")
        });
    let mut data: Vec<Item> = Vec::new();
    for &idx in &items {
        let d = item_flex_data(node, ctx, idx, row, main_size, font_size, weight, need_baseline);
        data.push(Item {
            idx,
            hypothetical: d.hypothetical,
            grow: d.grow,
            shrink: d.shrink,
            min_main: d.min_main,
            max_main: d.max_main,
            margin_main: d.margin_main,
            margin_main_start: d.margin_main_start,
            margin_main_end: d.margin_main_end,
            margin_main_start_auto: d.margin_main_start_auto,
            margin_main_end_auto: d.margin_main_end_auto,
            margin_cross: d.margin_cross,
            cross: d.cross,
            cross_definite: d.cross_definite,
            align_self: d.align_self,
            baseline_off: d.baseline_off,
            cross_margin_start: d.cross_margin_start,
            cross_margin_end: d.cross_margin_end,
            cross_pb_start: d.cross_pb_start,
            cross_pb_end: d.cross_pb_end,
            main: d.hypothetical,
            line: 0,
        });
    }

    // --- flex lines ---
    let mut lines: Vec<Vec<usize>> = Vec::new(); // indices into `data`
    if wrap == "nowrap" || main_size.is_none() {
        lines.push((0..data.len()).collect());
    } else {
        let main = main_size.unwrap();
        let mut cur: Vec<usize> = Vec::new();
        let mut cur_main = 0.0f32;
        for (di, item) in data.iter().enumerate() {
            // Line breaking uses the hypothetical main size (§9.7
            // step 3: collect items into lines by hypothetical size).
            let outer = item.hypothetical + item.margin_main;
            let needed = if cur.is_empty() { outer } else { cur_main + gap_main + outer };
            if !cur.is_empty() && needed > main {
                lines.push(std::mem::take(&mut cur));
                cur_main = 0.0;
            }
            if !cur.is_empty() {
                cur_main += gap_main;
            }
            cur.push(di);
            cur_main += outer;
        }
        if !cur.is_empty() {
            lines.push(cur);
        }
        if lines.is_empty() {
            lines.push(Vec::new());
        }
    }
    for (li, line) in lines.iter().enumerate() {
        for &di in line {
            data[di].line = li;
        }
    }

    // --- resolve flexible lengths per line ---
    // Iterative freezing per CSS Flexbox §9.7: distribute free
    // space, freeze any item that would violate its min/max clamp,
    // and redistribute the remainder among the unfrozen items until
    // every item is frozen. (M3 did this in a single pass, which
    // under-distributed when a clamp hit mid-distribution.)
    for line in &lines {
        let Some(main) = main_size else { continue };
        resolve_flexible_lengths(&mut data, line, main, gap_main);
    }

    // --- line cross sizes ---
    // CSS Flexbox §9.4: a line's cross size is the largest outer
    // cross size of its items — except a line with baseline-aligned
    // items, whose cross size is its baseline (the largest baseline
    // offset on the line) plus its largest descent (outer cross
    // size minus baseline offset). All sizes are hypothetical
    // (pre-stretch, step 7): stretch is resolved later, in the
    // placement pass. (M9 fuzzer regression: the old code used the
    // tallest item's height, so a line with a 32px item (baseline
    // 25.6, height 38.4) and a two-line 16px item (baseline 12.8,
    // height 38.4, descent 25.6) was laid out at 38.4px instead of
    // 25.6 + 25.6 = 51.2px, and the second item's bottom at 51.2
    // overflowed the line.)
    let mut line_cross: Vec<f32> = Vec::new();
    let mut line_baselines: Vec<f32> = Vec::new();
    for line in &lines {
        let has_baseline = row
            && line.iter().any(|&di| {
                let item = &data[di];
                let align = if item.align_self == "auto" {
                    align_items
                } else {
                    item.align_self.as_str()
                };
                align == "baseline"
            });
        let baseline = line
            .iter()
            .map(|&di| hypo_margin_baseline(&data[di]))
            .fold(0.0f32, f32::max);
        line_baselines.push(baseline);
        if has_baseline {
            let descent = line
                .iter()
                .map(|&di| hypo_outer_cross(&data[di]) - hypo_margin_baseline(&data[di]))
                .fold(0.0f32, f32::max);
            line_cross.push(baseline + descent);
        } else {
            line_cross.push(
                line.iter()
                    .map(|&di| hypo_outer_cross(&data[di]))
                    .fold(0.0f32, f32::max),
            );
        }
    }
    // CSS Flexbox §9.4 step 12: a single line's cross size is the
    // flex container's inner cross size when that is definite,
    // regardless of align-content. (M3 only grew the line under
    // align-content: stretch; a column flex with definite width
    // therefore never stretched its items to the container width.)
    if lines.len() == 1 {
        if let Some(c) = cross_size {
            line_cross[0] = c;
        }
    }
    // Container cross size.
    let container_cross = match cross_size {
        Some(c) => c,
        None => {
            line_cross.iter().sum::<f32>() + gap_cross * lines.len().saturating_sub(1) as f32
        }
    };
    // align-content: distribute free cross space across lines.
    let mut line_cross_offset: Vec<f32> = vec![0.0; lines.len()];
    if wrap == "wrap-reverse" {
        // Lines stack from the cross end: first line at the bottom.
        let total: f32 = line_cross.iter().sum::<f32>() + gap_cross * lines.len().saturating_sub(1) as f32;
        let mut acc = total;
        for (i, c) in line_cross.iter().enumerate() {
            acc -= c;
            line_cross_offset[i] = acc;
            acc -= gap_cross;
        }
        // Free cross space sits at the cross start (top).
        let free = (container_cross - total).max(0.0);
        for o in line_cross_offset.iter_mut() {
            *o += free;
        }
    } else {
        let used_cross: f32 = line_cross.iter().sum::<f32>() + gap_cross * lines.len().saturating_sub(1) as f32;
        let free_cross = container_cross - used_cross;
        if free_cross > 0.0 {
            let n = lines.len() as f32;
            match align_content {
                "flex-end" | "end" => {
                    line_cross_offset.iter_mut().for_each(|o| *o += free_cross);
                }
                "center" => {
                    line_cross_offset.iter_mut().for_each(|o| *o += free_cross / 2.0);
                }
                "space-between" if lines.len() > 1 => {
                    let step = free_cross / (lines.len() - 1) as f32;
                    for (i, o) in line_cross_offset.iter_mut().enumerate() {
                        *o += step * i as f32;
                    }
                }
                "space-around" => {
                    let step = free_cross / n;
                    for (i, o) in line_cross_offset.iter_mut().enumerate() {
                        *o += step * (i as f32 + 0.5);
                    }
                }
                "space-evenly" => {
                    let step = free_cross / (n + 1.0);
                    for (i, o) in line_cross_offset.iter_mut().enumerate() {
                        *o += step * (i as f32 + 1.0);
                    }
                }
                "stretch" | "normal" => {
                    let per = free_cross / n;
                    for c in line_cross.iter_mut() {
                        *c += per;
                    }
                }
                _ => {}
            }
        }
        // Lines stack in the cross direction: each line's offset is
        // the align-content base offset plus the cross sizes of all
        // previous lines and the gaps between them. (M3 never
        // stacked the lines — every wrapped line was placed at
        // cross offset 0, overlapping the first line. The old wrap
        // test only passed because it read an absolute y.)
        let mut acc = 0.0f32;
        for (i, o) in line_cross_offset.iter_mut().enumerate() {
            *o += acc;
            acc += line_cross[i] + gap_cross;
        }
    }

    // --- place items (final layout pass) ---
    for (li, line) in lines.iter().enumerate() {
        let line_main_used: f32 = line.iter().map(|&di| data[di].main + data[di].margin_main).sum::<f32>()
            + gap_main * line.len().saturating_sub(1) as f32;
        let main_free = main_size.map(|m| (m - line_main_used).max(0.0)).unwrap_or(0.0);
        // Auto margins absorb the free space before justify-content
        // (CSS Flexbox §9.2): every auto margin on the line gets an
        // equal share, and justify-content is ignored entirely.
        let auto_count: usize = line
            .iter()
            .map(|&di| data[di].margin_main_start_auto as usize + data[di].margin_main_end_auto as usize)
            .sum();
        let auto_each = if auto_count > 0 { main_free / auto_count as f32 } else { 0.0 };
        let n = line.len() as f32;
        let (start_off, between) = if auto_count > 0 {
            (0.0, 0.0)
        } else {
            match justify {
                "flex-end" | "end" | "right" => (main_free, 0.0),
                "center" => (main_free / 2.0, 0.0),
                "space-between" if line.len() > 1 => (0.0, main_free / (n - 1.0)),
                "space-around" => (main_free / n / 2.0, main_free / n),
                "space-evenly" => (main_free / (n + 1.0), main_free / (n + 1.0)),
                _ => (0.0, 0.0),
            }
        };
        // Per-item cross size + baseline offset from the margin-box
        // cross start. An item with no baseline gets the synthesized
        // baseline: its bottom margin edge (§9.4 step 9). Baselines
        // are computed from HYPOTHETICAL cross sizes (pre-stretch):
        // a stretched item's first baseline does not move when it
        // stretches, so the line baseline must not be computed from
        // stretched sizes (the old code did, inflating the line
        // baseline and misplacing baseline-aligned siblings).
        // Likewise the stretched cross content is the line cross
        // size minus margins AND border/padding, since line cross
        // sizes are outer sizes (§9.4 step 8).
        let mut cross_content: Vec<f32> = vec![0.0; data.len()];
        let mut margin_box_baseline: Vec<f32> = vec![0.0; data.len()];
        for &di in line {
            let item = &data[di];
            let align = if item.align_self == "auto" { align_items } else { item.align_self.as_str() };
            let item_line_cross = line_cross[li];
            let cc = if align == "stretch" && item.cross_definite.is_none() {
                (item_line_cross - item.margin_cross - item.cross_pb_start - item.cross_pb_end)
                    .max(0.0)
            } else {
                item.cross_definite.unwrap_or(item.cross)
            };
            cross_content[di] = cc;
            margin_box_baseline[di] = hypo_margin_baseline(item);
        }
        // The line's baseline is the maximum baseline of the items
        // on the line (§9.4 step 9) — the same hypothetical values
        // the line cross size was computed from, not stretched ones.
        let line_baseline = line_baselines[li];
        let mut main_cursor = start_off;
        let mut ordered: Vec<usize> = line.clone();
        if reverse {
            ordered.reverse();
        }
        for &di in &ordered {
            let item = &data[di];
            let align = if item.align_self == "auto" { align_items } else { item.align_self.as_str() };
            let item_line_cross = line_cross[li];
            let item_cross_content = cross_content[di];
            let off = margin_box_baseline[di];
            // Cross offset within the line. In a column container,
            // `baseline` behaves as flex-start (§8.3). Offsets are
            // measured against the line cross size, which is an
            // outer size — so margins and border/padding are
            // subtracted along with the content size.
            let cross_off = match align {
                "flex-end" | "end" => {
                    item_line_cross
                        - item_cross_content
                        - item.margin_cross
                        - item.cross_pb_start
                        - item.cross_pb_end
                }
                "center" => {
                    (item_line_cross
                        - item_cross_content
                        - item.margin_cross
                        - item.cross_pb_start
                        - item.cross_pb_end)
                        / 2.0
                }
                "baseline" if row => line_baseline - off,
                _ => 0.0, // flex-start / stretch / baseline-in-column
            };
            // Main/cross offsets → content origin.
            let edges = {
                let child = &node.children[item.idx];
                resolve_edges(child, ctx, content_w, font_size)
            };
            let m_start = if item.margin_main_start_auto { auto_each } else { item.margin_main_start };
            let m_end = if item.margin_main_end_auto { auto_each } else { item.margin_main_end };
            let cross_margin_start = item.cross_margin_start;
            let main_box = main_cursor + m_start;
            let cross_box = line_cross_offset[li] + cross_off + cross_margin_start;
            let (origin_x, origin_y, override_w, override_h) = if row {
                let x = content_x + main_box + edges.border.left + edges.padding.left;
                let y = content_y + cross_box + edges.border.top + edges.padding.top;
                (x, y, Some(item.main), Some(item_cross_content))
            } else {
                let x = content_x + cross_box + edges.border.left + edges.padding.left;
                let y = content_y + main_box + edges.border.top + edges.padding.top;
                (x, y, Some(item_cross_content), Some(item.main))
            };
            // Final layout pass at the computed origin.
            let mut child = std::mem::replace(
                &mut node.children[item.idx],
                LayoutNode::new(None, Display::Inline, Default::default()),
            );
            let child_cb = Cb {
                content: LayoutRect::new(content_x, content_y, content_w, content_h),
                positioned_padding: cb.positioned_padding,
            };
            crate::layout::layout_node(
                &mut child,
                ctx,
                &child_cb,
                &LayoutConstraints {
                    available_width: content_w,
                    available_height: if row { cross_size } else { main_size },
                },
                font_size,
                weight,
                override_w,
                override_h,
                Some(LayoutPoint::new(origin_x, origin_y)),
                None,
            );
            // Write the resolved auto margins back into the child's
            // box model so paint/compositor see the real margins.
            if item.margin_main_start_auto || item.margin_main_end_auto {
                if row {
                    if item.margin_main_start_auto {
                        child.box_model.margin.left = m_start;
                    }
                    if item.margin_main_end_auto {
                        child.box_model.margin.right = m_end;
                    }
                } else {
                    if item.margin_main_start_auto {
                        child.box_model.margin.top = m_start;
                    }
                    if item.margin_main_end_auto {
                        child.box_model.margin.bottom = m_end;
                    }
                }
            }
            node.children[item.idx] = child;
            main_cursor += item.main + m_start + m_end + gap_main + between;
        }
    }

    // The container's first baseline comes from the first item in
    // order-sorted order (§9.4), not from placement order.
    let mut first_baseline: Option<f32> = None;
    for item in &data {
        let b = node.children[item.idx].baseline;
        if b > 0.0 {
            first_baseline = Some(b);
            break;
        }
    }
    node.baseline = first_baseline.unwrap_or(0.0);
    // Container content size in its own axes.
    let height = if row {
        cross_size.unwrap_or_else(|| {
            line_cross.iter().sum::<f32>() + gap_cross * lines.len().saturating_sub(1) as f32
        })
    } else {
        main_size.unwrap_or_else(|| {
            // Column: the container's main size is the LONGEST line
            // (lines are columns side by side); each line's extent
            // is its items plus the gaps between them.
            lines
                .iter()
                .map(|line| {
                    let used: f32 =
                        line.iter().map(|&di| data[di].main + data[di].margin_main).sum::<f32>();
                    used + gap_main * line.len().saturating_sub(1) as f32
                })
                .fold(0.0f32, f32::max)
        })
    };
    (height, abs)
}

/// Resolve a gap (row/column) in px. `main_axis` selects
/// column-gap (row containers) vs row-gap.
fn resolve_gap(
    node: &LayoutNode,
    main_axis: bool,
    row: bool,
    content_w: f32,
    content_h: f32,
    font_size: f32,
) -> f32 {
    let prop = if row == main_axis {
        PropertyId::ColumnGap
    } else {
        PropertyId::RowGap
    };
    // Column gaps are horizontal (resolve against width), row gaps
    // vertical (resolve against height).
    let base = if main_axis { content_w } else { content_h };
    match node.style.get(prop) {
        Some(v) => resolve_length(v, font_size, font_size, crate::geometry::LayoutSize::new(content_w, content_h), Some(base))
            .unwrap_or(0.0)
            .max(0.0),
        None => 0.0,
    }
}

/// Per-item data collected by `item_flex_data`.
struct FlexItemData {
    hypothetical: f32,
    grow: f32,
    shrink: f32,
    min_main: f32,
    max_main: f32,
    margin_main: f32,
    margin_main_start: f32,
    margin_main_end: f32,
    margin_main_start_auto: bool,
    margin_main_end_auto: bool,
    margin_cross: f32,
    cross: f32,
    cross_definite: Option<f32>,
    align_self: String,
    /// First-baseline offset from the item's content top (0 when the
    /// item has no baseline). Only measured when `need_baseline`.
    baseline_off: f32,
    cross_margin_start: f32,
    cross_margin_end: f32,
    cross_pb_start: f32,
    cross_pb_end: f32,
}

#[allow(clippy::too_many_arguments)]
fn item_flex_data(
    node: &LayoutNode,
    ctx: &LayoutContext,
    idx: usize,
    row: bool,
    main_size: Option<f32>,
    font_size: f32,
    weight: u16,
    need_baseline: bool,
) -> FlexItemData {
    let child = &node.children[idx];
    let edges = resolve_edges(child, ctx, node.box_model.content.width, font_size);
    // Main-axis margins: auto is flagged (the value resolves per
    // line in the placement pass, §9.2); vertical auto margins are
    // not flagged by `resolve_edges`, so check the style directly.
    let is_auto = |prop: PropertyId| {
        matches!(child.style.get(prop), Some(veyra_css::CssValue::Keyword(k)) if k == "auto")
    };
    let (margin_main_start, margin_main_end, margin_main_start_auto, margin_main_end_auto) =
        if row {
            (
                edges.margin.left,
                edges.margin.right,
                edges.margin_left_auto,
                edges.margin_right_auto,
            )
        } else {
            (
                edges.margin.top,
                edges.margin.bottom,
                is_auto(PropertyId::MarginTop),
                is_auto(PropertyId::MarginBottom),
            )
        };
    let margin_main = margin_main_start + margin_main_end;
    let (cross_margin_start, cross_margin_end) = if row {
        (edges.margin.top, edges.margin.bottom)
    } else {
        (edges.margin.left, edges.margin.right)
    };
    let margin_cross = cross_margin_start + cross_margin_end;
    let (cross_pb_start, cross_pb_end) = if row {
        (
            edges.border.top + edges.padding.top,
            edges.border.bottom + edges.padding.bottom,
        )
    } else {
        (
            edges.border.left + edges.padding.left,
            edges.border.right + edges.padding.right,
        )
    };
    let pad_border_main = if row {
        edges.padding.horizontal() + edges.border.horizontal()
    } else {
        edges.padding.vertical() + edges.border.vertical()
    };
    let pad_border_cross = if row {
        edges.padding.vertical() + edges.border.vertical()
    } else {
        edges.padding.horizontal() + edges.border.horizontal()
    };
    let grow = style_number(&child.style, PropertyId::FlexGrow).unwrap_or(0.0).max(0.0) as f32;
    let shrink = style_number(&child.style, PropertyId::FlexShrink).unwrap_or(1.0).max(0.0) as f32;
    // flex-basis
    let basis_prop = child.style.get(PropertyId::FlexBasis);
    let basis_content = match basis_prop {
        // `content` ≡ max-content in this engine (see module docs).
        Some(veyra_css::CssValue::Keyword(k)) if k == "auto" || k == "content" => None,
        Some(v) => {
            let base = main_size;
            resolve_length(v, font_size, font_size, ctx.viewport, base)
        }
        None => None,
    };
    let basis = match basis_content {
        Some(b) => b,
        None => {
            // auto → content size from a measure pass.
            if row {
                let (_min, max) = preferred_widths(child, ctx.measurer, font_size, ctx.root_font_size);
                (max - pad_border_main).max(0.0)
            } else {
                // Column: measure height with the container width.
                let mut probe = clone_for_measure(child);
                let probe_cb = Cb {
                    content: LayoutRect::new(0.0, 0.0, node.box_model.content.width, 0.0),
                    positioned_padding: LayoutRect::new(0.0, 0.0, ctx.viewport.width, ctx.viewport.height),
                };
                let __probe_start = std::time::Instant::now();
                {
                    // M12 Fase A: probe layouts stay out of the
                    // phase table (they have their own M11 counters).
                    let _suppress = crate::probe_stats::suppress_phase_timing();
                    crate::layout::layout_node(
                        &mut probe,
                        ctx,
                        &probe_cb,
                        &LayoutConstraints { available_width: node.box_model.content.width, available_height: None },
                        font_size,
                        weight,
                        None,
                        None,
                        Some(LayoutPoint::new(0.0, 0.0)),
                        None,
                    );
                }
                crate::probe_stats::record_probe_layout(__probe_start.elapsed());
                probe.box_model.content.height
            }
        }
    };
    // min/max main clamp bounds (content sizes).
    let (min_prop, max_prop) = if row {
        (PropertyId::MinWidth, PropertyId::MaxWidth)
    } else {
        (PropertyId::MinHeight, PropertyId::MaxHeight)
    };
    // `min-width: auto` / `min-height: auto` on a flex item is the
    // automatic minimum size (CSS Flexbox §4.5): the min-content
    // size. Row only in M9 — a column item's min-content height is
    // not measured, so `min-height: auto` is 0 there (documented).
    let min_val = child.style.get(min_prop);
    let min_is_auto = matches!(
        min_val,
        Some(veyra_css::CssValue::Keyword(k)) if k == "auto"
    );
    let min_main = if min_is_auto && row {
        let (min_c, _max) = preferred_widths(child, ctx.measurer, font_size, ctx.root_font_size);
        (min_c - pad_border_main).max(0.0)
    } else if min_is_auto {
        0.0
    } else {
        min_val
            .and_then(|v| resolve_length(v, font_size, font_size, ctx.viewport, main_size))
            .unwrap_or(0.0)
            .max(0.0)
    };
    let max_main = child
        .style
        .get(max_prop)
        .and_then(|v| resolve_length(v, font_size, font_size, ctx.viewport, main_size))
        .unwrap_or(f32::INFINITY);
    // An authored min larger than the authored max is not an error:
    // the used max is the min (otherwise `clamp` would panic).
    let max_main = max_main.max(min_main);
    // Hypothetical main size (§9.7 step 2): basis clamped by min/max.
    let hypothetical = basis.clamp(min_main, max_main);
    // Cross size: definite style value, else a measure pass.
    let cross_definite = match if row {
        child.style.get(PropertyId::Height)
    } else {
        child.style.get(PropertyId::Width)
    } {
        Some(veyra_css::CssValue::Keyword(k)) if k == "auto" => None,
        Some(v) => {
            let base = if row { None } else { Some(node.box_model.content.width) };
            resolve_length(v, font_size, font_size, ctx.viewport, base).map(|c| {
                if style_keyword(&child.style, PropertyId::BoxSizing) == Some("border-box") {
                    (c - pad_border_cross).max(0.0)
                } else {
                    c
                }
            })
        }
        None => None,
    };
    let align_self = style_keyword(&child.style, PropertyId::AlignSelf).unwrap_or("auto").to_string();
    // Cross size + baseline offset. The cross probe (row, indefinite
    // cross) also yields the first baseline; when the cross size is
    // definite the probe is skipped for sizing, but a baseline probe
    // is still run when some item on a line needs baseline alignment
    // — the M3 code measured no baseline at all for definite-cross
    // items (baseline fell back to the bottom edge, wrongly).
    let mut baseline_off = 0.0f32;
    let cross = match cross_definite {
        Some(c) => c,
        None => {
            if row {
                // Measure height with the basis as the available width.
                let mut probe = clone_for_measure(child);
                let probe_cb = Cb {
                    content: LayoutRect::new(0.0, 0.0, node.box_model.content.width, 0.0),
                    positioned_padding: LayoutRect::new(0.0, 0.0, ctx.viewport.width, ctx.viewport.height),
                };
                let avail = (basis + pad_border_main).max(0.0);
                let __probe_start = std::time::Instant::now();
                {
                    // M12 Fase A: probe layouts stay out of the
                    // phase table (they have their own M11 counters).
                    let _suppress = crate::probe_stats::suppress_phase_timing();
                    crate::layout::layout_node(
                        &mut probe,
                        ctx,
                        &probe_cb,
                        &LayoutConstraints { available_width: avail, available_height: None },
                        font_size,
                        weight,
                        Some(basis.max(0.0)),
                        None,
                        Some(LayoutPoint::new(0.0, 0.0)),
                        None,
                    );
                }
                crate::probe_stats::record_probe_layout(__probe_start.elapsed());
                if probe.baseline > 0.0 {
                    baseline_off = probe.baseline;
                }
                probe.box_model.content.height
            } else {
                let (_min, max) = preferred_widths(child, ctx.measurer, font_size, ctx.root_font_size);
                (max - pad_border_cross).max(0.0)
            }
        }
    };
    if row && cross_definite.is_some() && (need_baseline || align_self == "baseline") {
        // Baseline-only probe (cross size already known): lay the
        // item out at its basis width with its definite cross size.
        // (When the cross size is indefinite, the probe above has
        // already measured the baseline.)
        let mut probe = clone_for_measure(child);
        let probe_cb = Cb {
            content: LayoutRect::new(0.0, 0.0, node.box_model.content.width, 0.0),
            positioned_padding: LayoutRect::new(0.0, 0.0, ctx.viewport.width, ctx.viewport.height),
        };
        let avail = (basis + pad_border_main).max(0.0);
        let __probe_start = std::time::Instant::now();
        {
            // M12 Fase A: probe layouts stay out of the phase
            // table (they have their own M11 counters).
            let _suppress = crate::probe_stats::suppress_phase_timing();
            crate::layout::layout_node(
                &mut probe,
                ctx,
                &probe_cb,
                &LayoutConstraints { available_width: avail, available_height: None },
                font_size,
                weight,
                Some(basis.max(0.0)),
                cross_definite,
                Some(LayoutPoint::new(0.0, 0.0)),
                None,
            );
        }
        crate::probe_stats::record_probe_layout(__probe_start.elapsed());
        if probe.baseline > 0.0 {
            baseline_off = probe.baseline;
        }
    }
    FlexItemData {
        hypothetical,
        grow,
        shrink,
        min_main,
        max_main,
        margin_main,
        margin_main_start,
        margin_main_end,
        margin_main_start_auto,
        margin_main_end_auto,
        margin_cross,
        cross,
        cross_definite,
        align_self,
        baseline_off,
        cross_margin_start,
        cross_margin_end,
        cross_pb_start,
        cross_pb_end,
    }
}

/// Clone a layout subtree for a measure pass (styles are cloned;
/// geometry is overwritten by the probe layout).
fn clone_for_measure(node: &LayoutNode) -> LayoutNode {
    crate::probe_stats::record_probe_clone();
    node.clone()
}
