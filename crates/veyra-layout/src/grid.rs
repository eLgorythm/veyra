//! Grid layout (CSS Grid §7–§8; M9, own implementation — no Taffy,
//! per the M3 decision recorded in ENGINE_DECISIONS.md §18).
//!
//! Implemented: explicit/implicit tracks (definite lengths, %,
//! `auto`, `fr`, `minmax()`, `repeat(n)` and `repeat(auto-fill /
//! auto-fit)` against a definite container size), auto-placement
//! **sparse** (§8.5) with explicit line numbers (incl. negatives),
//! `span N`, `order`-modified document order, alignment
//! (`justify-items`/`align-items` defaulting to stretch,
//! `justify-self`/`align-self`, `justify-content`/`align-content`
//! incl. stretch growing tracks, auto margins absorbing free space
//! in the grid area), container sizing (definite size sizes the
//! tracks to it; auto size shrink-to-fits / sizes from content),
//! `display: inline-grid` as an atomic inline box.
//! NOT implemented: `dense` is parsed but placement stays sparse;
//! subgrid; `grid-template-areas`; spanning-item content is divided
//! evenly across spanned tracks (not the full §7.2 dance);
//! `fr` tracks size to `auto` when the container size is indefinite;
//! `justify-self: baseline` is treated as `start` (only
//! `align-self: baseline` shifts items); `min-height: auto` on grid
//! items is 0 (min-content height is not measured in M9); negative
//! line numbers that fall before the first explicit line clamp to
//! line 1 (no implicit tracks are created on the negative side).

use std::collections::HashSet;

use veyra_css::CssValue;
use veyra_style::PropertyId;

use crate::geometry::{LayoutPoint, LayoutRect, LayoutSize};
use crate::layout::{resolve_edges, AbsRecord, Cb, LayoutConstraints, LayoutContext};
use crate::lengths::{
    preferred_widths, resolve_font_size, resolve_font_weight, resolve_length, style_keyword,
    style_number,
};
use crate::text::TextMeasurer;
use crate::tree::{Display, LayoutNode, Position};

/// A grid line specifier (CSS Grid §8.3): `auto`, a line number
/// (negative = counted from the end), or `span N`.
#[derive(Debug, Clone, Copy, PartialEq)]
enum GridLine {
    Auto,
    Line(i32),
    Span(u32),
}

fn parse_grid_line(value: &CssValue) -> Option<GridLine> {
    match value {
        CssValue::Keyword(k) if k == "auto" => Some(GridLine::Auto),
        CssValue::Number(n) if *n != 0.0 && n.is_finite() => Some(GridLine::Line((*n as i64).clamp(-1001, 1001) as i32)), // M200 cap
        CssValue::List(items) if items.len() == 2 => match (&items[0], &items[1]) {
            (CssValue::Keyword(k), CssValue::Number(n)) if k == "span" && *n > 0.0 => {
                Some(GridLine::Span((*n as u64).min(1000) as u32)) // M200 A200-H29 cap
            }
            _ => None,
        },
        CssValue::List(items) if items.len() == 1 => parse_grid_line(&items[0]),
        _ => None,
    }
}

/// A track sizing function (CSS Grid §7.2).
#[derive(Debug, Clone, PartialEq)]
enum TrackSize {
    Fixed(f32),
    Pct(f32), // fraction of the container size
    Auto,
    Fr(f32),
    MinMax(Box<TrackSize>, Box<TrackSize>),
    MinContent,
    MaxContent,
}

fn parse_track(value: &CssValue, font_size: f32, root_font_size: f32, viewport: LayoutSize) -> Option<TrackSize> {
    match value {
        CssValue::Keyword(k) => match k.as_str() {
            "auto" => Some(TrackSize::Auto),
            "min-content" => Some(TrackSize::MinContent),
            "max-content" => Some(TrackSize::MaxContent),
            _ => None,
        },
        CssValue::Number(n) if *n == 0.0 => Some(TrackSize::Fixed(0.0)),
        CssValue::Length(n, unit) => {
            use veyra_css::LengthUnit;
            if let LengthUnit::Other(u) = unit {
                if u == "fr" && *n >= 0.0 {
                    return Some(TrackSize::Fr(*n as f32));
                }
            }
            resolve_length(value, font_size, root_font_size, viewport, None).map(TrackSize::Fixed)
        }
        CssValue::Percentage(p) if *p >= 0.0 => Some(TrackSize::Pct((*p / 100.0) as f32)),
        CssValue::Function(name, args) if name == "minmax" && args.len() == 2 => {
            let min = parse_track(&args[0], font_size, root_font_size, viewport)?;
            let max = parse_track(&args[1], font_size, root_font_size, viewport)?;
            // `fr` is not a valid minmax minimum (§7.2.3).
            if matches!(min, TrackSize::Fr(_)) {
                return None;
            }
            Some(TrackSize::MinMax(Box::new(min), Box::new(max)))
        }
        _ => None,
    }
}

/// Parse a track list. `repeat()` is expanded here; auto-fill /
/// auto-fit counts are resolved against `container` (definite) —
/// with an indefinite container they produce a single repetition.
/// Returns the tracks plus, per track, whether it came from an
/// auto-fit repeat (those are the only tracks auto-fit may
/// collapse, §7.2.3.2).
fn parse_track_list(
    value: &CssValue,
    font_size: f32,
    root_font_size: f32,
    viewport: LayoutSize,
    container: Option<f32>,
    gap: f32,
) -> (Vec<TrackSize>, Vec<bool>) {
    let mut tracks: Vec<TrackSize> = Vec::new();
    let mut from_auto_fit: Vec<bool> = Vec::new();
    let items: &[CssValue] = match value {
        CssValue::Keyword(k) if k == "none" => return (tracks, from_auto_fit),
        CssValue::List(items) => items,
        single => std::slice::from_ref(single),
    };
    for item in items {
        if let CssValue::Function(name, args) = item {
            if name == "repeat" && !args.is_empty() {
                let count_arg = &args[0];
                let repeated: Vec<TrackSize> = args[1..]
                    .iter()
                    .map(|v| parse_track(v, font_size, root_font_size, viewport))
                    .collect::<Option<Vec<_>>>()
                    .unwrap_or_default();
                if repeated.is_empty() {
                    continue;
                }
                let (count, is_auto_fit) = match count_arg {
                    CssValue::Number(n) => ((*n as usize).clamp(1, 1000), false),
                    CssValue::Keyword(k) if k == "auto-fill" || k == "auto-fit" => {
                        (auto_repeat_count(&repeated, container, gap), k == "auto-fit")
                    }
                    _ => continue,
                };
                for _ in 0..count {
                    tracks.extend(repeated.iter().cloned());
                    from_auto_fit.extend(std::iter::repeat_n(is_auto_fit, repeated.len()));
                }
                continue;
            }
        }
        if let Some(t) = parse_track(item, font_size, root_font_size, viewport) {
            tracks.push(t);
            from_auto_fit.push(false);
        }
    }
    (tracks, from_auto_fit)
}

/// How many times an auto-fill/auto-fit repeat repeats: as many
/// tracks of at least the minimum size as fit in the container
/// (§7.2.3.2). A zero minimum (e.g. a bare `1fr`) yields 1 track;
/// the count is capped at 1000.
fn auto_repeat_count(repeated: &[TrackSize], container: Option<f32>, gap: f32) -> usize {
    let min: f32 = repeated
        .iter()
        .map(|t| match t {
            TrackSize::Fixed(v) => *v,
            TrackSize::MinMax(min, _) => match **min {
                TrackSize::Fixed(v) => v,
                _ => 0.0,
            },
            _ => 0.0,
        })
        .fold(0.0f32, f32::max);
    match container {
        Some(c) if min > 0.0 => {
            let n = ((c + gap) / (min + gap)).floor() as usize;
            n.clamp(1, 1000)
        }
        _ => 1,
    }
}

/// The `fr` factor of a track: `Fr(f)` → f, `minmax(_, fr)` → f,
/// anything else → 0. Tracks with a factor participate in the
/// flexible-length distribution (§7.2.3), not in the grow-to-limit
/// phase.
fn fr_factor(t: &TrackSize) -> f32 {
    match t {
        TrackSize::Fr(f) => *f,
        TrackSize::MinMax(_, max) => match &**max {
            TrackSize::Fr(f) => *f,
            _ => 0.0,
        },
        _ => 0.0,
    }
}
/// Simplified track sizing (CSS Grid §7.2).
///
/// Base sizes: fixed → value; % → resolved against the definite
/// container (0 when indefinite); `auto`/min-content → content min;
/// max-content → content max; `minmax()` → its minimum (fr → 0);
/// `fr` → 0 when the container is definite, content min when
/// indefinite (fr sizes to auto there). Growth limits are the
/// corresponding maxima (`fr` → ∞). With a definite container,
/// remaining space first grows tracks up to their limits, then is
/// shared among `fr` tracks proportionally. `content` holds the
/// per-track (min-content, max-content) contributions.
fn size_tracks(
    tracks: &[TrackSize],
    container: Option<f32>,
    gap: f32,
    content: &[(f32, f32)],
) -> Vec<f32> {
    let n = tracks.len();
    let mut base = vec![0.0f32; n];
    let mut limit = vec![f32::INFINITY; n];
    for (i, t) in tracks.iter().enumerate() {
        let (cmin, cmax) = content.get(i).copied().unwrap_or((0.0, 0.0));
        let (b, l) = match t {
            TrackSize::Fixed(v) => (*v, *v),
            TrackSize::Pct(p) => {
                let v = container.map(|c| p * c).unwrap_or(0.0);
                (v, v)
            }
            TrackSize::Auto => (cmin, cmax),
            TrackSize::Fr(_) => {
                if container.is_some() {
                    (0.0, f32::INFINITY)
                } else {
                    (cmin, cmax)
                }
            }
            TrackSize::MinContent => (cmin, cmin),
            TrackSize::MaxContent => (cmax, cmax),
            TrackSize::MinMax(min, max) => {
                let b = match &**min {
                    TrackSize::Fixed(v) => *v,
                    TrackSize::Pct(p) => container.map(|c| p * c).unwrap_or(0.0),
                    TrackSize::Auto | TrackSize::MinContent => cmin,
                    TrackSize::MaxContent => cmax,
                    TrackSize::Fr(_) => 0.0,
                    TrackSize::MinMax(_, _) => 0.0,
                };
                let l = match &**max {
                    TrackSize::Fixed(v) => *v,
                    TrackSize::Pct(p) => container.map(|c| p * c).unwrap_or(0.0),
                    TrackSize::Auto | TrackSize::MaxContent => cmax,
                    TrackSize::MinContent => cmin,
                    TrackSize::Fr(_) => f32::INFINITY,
                    TrackSize::MinMax(_, _) => f32::INFINITY,
                };
                (b, l)
            }
        };
        base[i] = b.max(0.0);
        limit[i] = l.max(base[i]);
    }
    let Some(container) = container else {
        return base;
    };
    let gaps = gap * n.saturating_sub(1) as f32;
    let mut free = container - base.iter().sum::<f32>() - gaps;
    // Grow tracks up to their limits, smallest headroom first
    // (iterative rounds; equal shares within a round). Flexible
    // (fr) tracks do not grow here — they grow in the fr phase
    // below.
    while free > 0.001 {
        let growable: Vec<usize> = (0..n)
            .filter(|&i| fr_factor(&tracks[i]) == 0.0 && base[i] < limit[i])
            .collect();
        if growable.is_empty() {
            break;
        }
        let share = free / growable.len() as f32;
        let mut spent = 0.0f32;
        for i in growable {
            let add = (limit[i] - base[i]).min(share);
            base[i] += add;
            spent += add;
        }
        if spent <= 0.0 {
            break;
        }
        free -= spent;
    }
    // Remaining space goes to flexible tracks, proportionally to
    // their fr factors (`minmax(100px, 1fr)` counts as flexible
    // with its base already counted).
    let total_fr: f32 = tracks.iter().map(fr_factor).sum();
    if total_fr > 0.0 && free > 0.001 {
        for (i, t) in tracks.iter().enumerate() {
            let f = fr_factor(t);
            if f > 0.0 {
                base[i] += free * f / total_fr;
            }
        }
    }
    base
}

/// Resolve a grid line number to a 0-based track index. Positive
/// lines count from the start (line 1 → track 0); negative lines
/// count from the end (line -1 → the last line, i.e. track
/// `count`). Lines before the first explicit line clamp to 0
/// (documented simplification — no negative implicit tracks).
fn resolve_line(line: i32, explicit_count: usize) -> usize {
    if line > 0 {
        (line - 1) as usize
    } else {
        let count = explicit_count as i32;
        (count + line + 1).max(0) as usize
    }
}

struct GridItemSpec {
    idx: usize,
    col_start: GridLine,
    col_end: GridLine,
    row_start: GridLine,
    row_end: GridLine,
}

struct PlacedItem {
    idx: usize,
    row: usize,
    col: usize,
    row_span: usize,
    col_span: usize,
}

/// Auto-placement, sparse (CSS Grid §8.5). Definite placements
/// are exact (overlap allowed, M207 A200-M36); auto-placed
/// items scan forward from the cursor.
/// `dense` is accepted by the style layer but ignored here —
///
/// placement stays sparse (documented).
#[allow(clippy::too_many_arguments)]
fn place_items(
    items: &[GridItemSpec],
    ncols_explicit: usize,
    nrows_explicit: usize,
    flow_row: bool,
) -> (Vec<PlacedItem>, usize, usize) {
    // (row, col) cells occupied so far.
    let mut occupied: HashSet<(usize, usize)> = HashSet::new();
    let mut placed: Vec<PlacedItem> = Vec::with_capacity(items.len());
    let mut ncols = ncols_explicit;
    let mut nrows = nrows_explicit;
    // Auto-placement wraps at the explicit track count (1 when
    // there is no explicit template — auto-placement never creates
    // implicit tracks in the flow direction on its own).
    let wrap_cols = ncols_explicit.max(1);
    let wrap_rows = nrows_explicit.max(1);
    let mut cursor = (0usize, 0usize); // (row, col)

    let occupies = |row: usize, col: usize, rs: usize, cs: usize, occupied: &HashSet<(usize, usize)>| -> bool {
        for r in row..row + rs {
            for c in col..col + cs {
                if occupied.contains(&(r, c)) {
                    return true;
                }
            }
        }
        false
    };
    let mark = |row: usize, col: usize, rs: usize, cs: usize, occupied: &mut HashSet<(usize, usize)>| {
        for r in row..row + rs {
            for c in col..col + cs {
                occupied.insert((r, c));
            }
        }
    };

    for item in items {
        // Resolve one axis: (start, span, is_auto).
        let resolve_axis = |start: GridLine, end: GridLine, explicit: usize| -> (usize, usize, bool) {
            match (start, end) {
                (GridLine::Line(s), GridLine::Line(e)) => {
                    let cs = resolve_line(s, explicit);
                    let ce = resolve_line(e, explicit);
                    let span = if ce > cs { ce - cs } else { 1 };
                    (cs, span, false)
                }
                (GridLine::Line(s), GridLine::Span(sp)) => {
                    (resolve_line(s, explicit), sp as usize, false)
                }
                (GridLine::Span(sp), GridLine::Line(e)) => {
                    let ce = resolve_line(e, explicit);
                    let cs = ce.saturating_sub(sp as usize);
                    (cs, sp as usize, false)
                }
                (GridLine::Line(s), GridLine::Auto) => (resolve_line(s, explicit), 1, false),
                (GridLine::Auto, GridLine::Line(e)) => {
                    let ce = resolve_line(e, explicit);
                    (ce.saturating_sub(1), 1, false)
                }
                (GridLine::Auto, GridLine::Span(sp)) => (0, sp as usize, true),
                (GridLine::Span(sp), GridLine::Auto) => (0, sp as usize, true),
                (GridLine::Auto, GridLine::Auto) => (0, 1, true),
                (GridLine::Span(_), GridLine::Span(_)) => (0, 1, true),
            }
        };
        let (mut col, col_span, col_auto) =
            resolve_axis(item.col_start, item.col_end, ncols_explicit);
        let (mut row, row_span, row_auto) =
            resolve_axis(item.row_start, item.row_end, nrows_explicit);

        if !col_auto && !row_auto {
            // M207 A200-M36: definite placement in both axes is
            // exact — overlapping definite items overlap (CSS
            // Grid §8.5 step 1); they are never moved.
        } else if flow_row {
            // Row flow. A definite row is scanned in that row only
            // (implicit columns may grow); an auto row scans rows
            // from the cursor and wraps at the explicit column
            // count (auto-placement never creates implicit tracks
            // in the flow direction on its own).
            if !row_auto {
                let r = row;
                let start_c = if r == cursor.0 { cursor.1 } else { 0 };
                if col_auto {
                    let mut cc = start_c;
                    while occupies(r, cc, row_span, col_span, &occupied) {
                        cc += 1;
                    }
                    col = cc;
                }
                // (row definite + col definite is the branch above.)
            } else {
                let mut r = cursor.0;
                loop {
                    let start_c = if r == cursor.0 { cursor.1 } else { 0 };
                    let mut found: Option<(usize, usize)> = None;
                    if col_auto {
                        if col_span > wrap_cols {
                            // Wider than the explicit grid: the
                            // first free position at the cursor
                            // column of this row (the grid grows).
                            if !occupies(r, start_c, row_span, col_span, &occupied) {
                                found = Some((r, start_c));
                            }
                        } else {
                            let mut cc = start_c;
                            while cc + col_span <= wrap_cols {
                                if !occupies(r, cc, row_span, col_span, &occupied) {
                                    found = Some((r, cc));
                                    break;
                                }
                                cc += 1;
                            }
                        }
                    } else if !occupies(r, col, row_span, col_span, &occupied) {
                        found = Some((r, col));
                    }
                    match found {
                        Some((fr, fc)) => {
                            row = fr;
                            col = fc;
                            break;
                        }
                        None => r += 1,
                    }
                }
            }
        } else {
            // Column flow: symmetric.
            if !col_auto {
                let c = col;
                let start_r = if c == cursor.1 { cursor.0 } else { 0 };
                if row_auto {
                    let mut rr = start_r;
                    while occupies(rr, c, row_span, col_span, &occupied) {
                        rr += 1;
                    }
                    row = rr;
                }
            } else {
                let mut c = cursor.1;
                loop {
                    let start_r = if c == cursor.1 { cursor.0 } else { 0 };
                    let mut found: Option<(usize, usize)> = None;
                    if row_auto {
                        if row_span > wrap_rows {
                            if !occupies(start_r, c, row_span, col_span, &occupied) {
                                found = Some((start_r, c));
                            }
                        } else {
                            let mut rr = start_r;
                            while rr + row_span <= wrap_rows {
                                if !occupies(rr, c, row_span, col_span, &occupied) {
                                    found = Some((rr, c));
                                    break;
                                }
                                rr += 1;
                            }
                        }
                    } else if !occupies(row, c, row_span, col_span, &occupied) {
                        found = Some((row, c));
                    }
                    match found {
                        Some((fr, fc)) => {
                            row = fr;
                            col = fc;
                            break;
                        }
                        None => c += 1,
                    }
                }
            }
        }
        mark(row, col, row_span, col_span, &mut occupied);
        ncols = ncols.max(col + col_span);
        nrows = nrows.max(row + row_span);
        cursor = (row, col);
        placed.push(PlacedItem { idx: item.idx, row, col, row_span, col_span });
    }
    (placed, ncols, nrows)
}

/// Content contributions of one item to the tracks it spans:
/// its (min, max) content size divided evenly across the span
/// (documented simplification of §7.2 — the full algorithm sizes
/// spanning items against the tracks' growth limits).
fn contribute(
    content: &mut [(f32, f32)],
    start: usize,
    span: usize,
    min: f32,
    max: f32,
) {
    let span = span.max(1) as f32;
    for i in start..start + span as usize {
        if let Some(slot) = content.get_mut(i) {
            slot.0 = slot.0.max(min / span);
            slot.1 = slot.1.max(max / span);
        }
    }
}

/// Resolve one item's size on one axis: definite style size, else
/// stretch to the area (minus margins), else content size clamped
/// to the area (not below the min-content size — the automatic
/// minimum, §4.5; row/width only in M9, height min is 0). When the
/// authored min exceeds the authored max, the max is ignored (the
/// used max is the min — otherwise `clamp` would panic).
fn resolve_item_size(
    definite: Option<f32>,
    min_main: f32,
    max_main: f32,
    content: f32,
    area: f32,
    margin: f32,
    stretch: bool,
) -> f32 {
    let max_main = max_main.max(min_main);
    let avail = (area - margin).max(0.0);
    match definite {
        Some(d) => d.clamp(min_main, max_main),
        None => {
            if stretch {
                (avail.max(min_main)).min(max_main)
            } else {
                content.clamp(min_main, avail.max(min_main)).min(max_main)
            }
        }
    }
}

fn is_auto(value: Option<&CssValue>) -> bool {
    matches!(value, Some(CssValue::Keyword(k)) if k == "auto")
}

// M12 Fase C: the height a probe layout would produce for a
// grid item, computed WITHOUT laying it out. Returns `Some(h)`
// only when the result is provably identical to the probe's:
//
// - `height` must be a definite ABSOLUTE length (px/em/rem…).
//   A percentage cannot resolve at probe time (the row area
//   height is unknown — the probe's `available_height` is
//   `None`), so percentage/auto/missing heights return `None`
//   and the item is probed as before.
// - The probe's block layout clamps the definite height by
//   min/max-height resolved the same way (against no available
//   height: percentage min/max resolve to nothing, and
//   `min-height: auto` floors at 0 — this engine applies no
//   min-content floor for `min-height: auto`, see layout.rs).
//   Clamping is done in content space, which is equivalent to
//   the probe's border-box clamping (same pad/border offset).
// - Callers must ALSO check that no item in the container is
//   baseline-aligned: the probe's baseline output is only read
//   by the `baseline` arm in final placement, so it may be
//   replaced by 0.0 only under that condition.
fn definite_probe_height(
    child: &LayoutNode,
    pad_border_h: f32,
    font_size: f32,
    ctx: &LayoutContext,
) -> Option<f32> {
    let definite = match child.style.get(PropertyId::Height) {
        Some(CssValue::Keyword(k)) if k == "auto" => return None,
        Some(v) => resolve_length(v, font_size, font_size, ctx.viewport, None).map(|c| {
            if style_keyword(&child.style, PropertyId::BoxSizing) == Some("border-box") {
                (c - pad_border_h).max(0.0)
            } else {
                c
            }
        }),
        None => return None,
    }?;
    let min_h = child
        .style
        .get(PropertyId::MinHeight)
        .and_then(|v| resolve_length(v, font_size, font_size, ctx.viewport, None))
        .unwrap_or(0.0)
        .max(0.0);
    let max_h = child
        .style
        .get(PropertyId::MaxHeight)
        .and_then(|v| resolve_length(v, font_size, font_size, ctx.viewport, None))
        .unwrap_or(f32::INFINITY);
    Some(definite.clamp(min_h, max_h.max(min_h)))
}

fn clone_for_measure(node: &LayoutNode) -> LayoutNode {
    crate::probe_stats::record_probe_clone();
    node.clone()
}

/// Lay out a grid formatting context. `content_width` is the
/// container's definite content width (shrink-to-fit already
/// resolved by the caller); `definite_h` is the definite content
/// height, if any. Returns (content height, out-of-flow records).
#[allow(clippy::too_many_arguments)]
pub(crate) fn layout_grid(
    node: &mut LayoutNode,
    ctx: &LayoutContext,
    cb: &Cb,
    parent_font_size: f32,
    parent_weight: u16,
    content_width: f32,
    definite_h: Option<f32>,
) -> (f32, Vec<AbsRecord>) {
    let font_size = resolve_font_size(&node.style, parent_font_size, ctx.root_font_size);
    let weight = resolve_font_weight(&node.style, parent_weight);
    let content_x = node.box_model.content.x;
    let content_y = node.box_model.content.y;
    let content_h = node.box_model.content.height;

    let gap_col = node
        .style
        .get(PropertyId::ColumnGap)
        .and_then(|v| resolve_length(v, font_size, font_size, ctx.viewport, Some(content_width)))
        .unwrap_or(0.0)
        .max(0.0);
    let gap_row = node
        .style
        .get(PropertyId::RowGap)
        .and_then(|v| resolve_length(v, font_size, font_size, ctx.viewport, definite_h))
        .unwrap_or(0.0)
        .max(0.0);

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

    // --- templates ---
    let (mut col_tracks, col_auto_fit) = node
        .style
        .get(PropertyId::GridTemplateColumns)
        .map(|v| parse_track_list(v, font_size, ctx.root_font_size, ctx.viewport, Some(content_width), gap_col))
        .unwrap_or_default();
    let (mut row_tracks, _) = node
        .style
        .get(PropertyId::GridTemplateRows)
        .map(|v| parse_track_list(v, font_size, ctx.root_font_size, ctx.viewport, definite_h, gap_row))
        .unwrap_or_default();
    let auto_cols: Vec<TrackSize> = node
        .style
        .get(PropertyId::GridAutoColumns)
        .map(|v| parse_track_list(v, font_size, ctx.root_font_size, ctx.viewport, Some(content_width), gap_col).0)
        .unwrap_or_else(|| vec![TrackSize::Auto]);
    let auto_rows: Vec<TrackSize> = node
        .style
        .get(PropertyId::GridAutoRows)
        .map(|v| parse_track_list(v, font_size, ctx.root_font_size, ctx.viewport, definite_h, gap_row).0)
        .unwrap_or_else(|| vec![TrackSize::Auto]);
    let flow = style_keyword(&node.style, PropertyId::GridAutoFlow).unwrap_or("row");
    let flow_row = !flow.contains("column");
    // `dense` is accepted by the style layer but placement stays
    // sparse (documented).

    // --- placement ---
    let specs: Vec<GridItemSpec> = items
        .iter()
        .map(|&idx| {
            let s = &node.children[idx].style;
            let line = |p: PropertyId| {
                s.get(p).and_then(parse_grid_line).unwrap_or(GridLine::Auto)
            };
            GridItemSpec {
                idx,
                col_start: line(PropertyId::GridColumnStart),
                col_end: line(PropertyId::GridColumnEnd),
                row_start: line(PropertyId::GridRowStart),
                row_end: line(PropertyId::GridRowEnd),
            }
        })
        .collect();
    let (mut placed, mut ncols, nrows) =
        place_items(&specs, col_tracks.len(), row_tracks.len(), flow_row);

    // Auto-fit: collapse empty tracks created by the auto-fit
    // repeat, remapping placements (§7.2.3.2). At least one track
    // is always kept.
    if col_auto_fit.iter().any(|&b| b) {
        let used: HashSet<usize> = placed
            .iter()
            .flat_map(|p| p.col..p.col + p.col_span)
            .collect();
        let keep: Vec<bool> = (0..ncols)
            .map(|c| {
                let collapsible = c < col_auto_fit.len() && col_auto_fit[c];
                used.contains(&c) || !collapsible
            })
            .collect();
        let keep_any = keep.iter().any(|&k| k);
        let mut remap = vec![0usize; ncols];
        let mut kept = 0usize;
        let mut new_tracks: Vec<TrackSize> = Vec::new();
        for c in 0..ncols {
            let k = keep[c] || (!keep_any && c == 0);
            remap[c] = kept;
            if k {
                kept += 1;
                if c < col_tracks.len() {
                    new_tracks.push(col_tracks[c].clone());
                } else {
                    new_tracks.push(auto_cols.first().cloned().unwrap_or(TrackSize::Auto));
                }
            }
        }
        if kept != ncols {
            for p in placed.iter_mut() {
                p.col = remap[p.col];
            }
            ncols = new_tracks.len().max(1);
            col_tracks = new_tracks;
        }
    }
    // Grow the track lists with implicit tracks (grid-auto-*).
    while col_tracks.len() < ncols {
        col_tracks.push(auto_cols.first().cloned().unwrap_or(TrackSize::Auto));
    }
    while row_tracks.len() < nrows {
        row_tracks.push(auto_rows.first().cloned().unwrap_or(TrackSize::Auto));
    }

    // --- measure items: preferred widths ---
    struct ItemMeasure {
        min_w: f32,
        max_w: f32,
        pad_border_w: f32,
        pad_border_h: f32,
        margin_w: f32,
        margin_h: f32,
    }    let mut measures: Vec<ItemMeasure> = Vec::with_capacity(placed.len());
    for p in &placed {
        let child = &node.children[p.idx];
        let edges = resolve_edges(child, ctx, content_width, font_size);
        let (min_w, max_w) = preferred_widths(child, ctx.measurer, font_size, ctx.root_font_size);
        measures.push(ItemMeasure {
            min_w: (min_w - edges.padding.horizontal() - edges.border.horizontal()).max(0.0),
            max_w: (max_w - edges.padding.horizontal() - edges.border.horizontal()).max(0.0),
            pad_border_w: edges.padding.horizontal() + edges.border.horizontal(),
            pad_border_h: edges.padding.vertical() + edges.border.vertical(),
            margin_w: edges.margin.left + edges.margin.right,
            margin_h: edges.margin.top + edges.margin.bottom,
        });
    }

    // --- size columns (container width is definite here) ---
    let mut col_content = vec![(0.0f32, 0.0f32); ncols];
    for (pi, p) in placed.iter().enumerate() {
        let m = &measures[pi];
        contribute(&mut col_content, p.col, p.col_span, m.min_w, m.max_w);
    }
    let col_sizes = size_tracks(&col_tracks, Some(content_width), gap_col, &col_content);

    // Content distribution helper: given track sizes and the
    // container size, returns each track's start offset, growing
    // the tracks in place for `stretch`/`normal`. Free space is
    // 0 when the container size is indefinite.
    let distribute = |sizes: &mut Vec<f32>, gap: f32, container: Option<f32>, mode: &str| -> Vec<f32> {
        let n = sizes.len();
        let total: f32 = sizes.iter().sum::<f32>() + gap * n.saturating_sub(1) as f32;
        let free = container.map(|c| (c - total).max(0.0)).unwrap_or(0.0);
        let mut offsets = vec![0.0f32; n];
        if free <= 0.0 || n == 0 {
            let mut acc = 0.0f32;
            for (i, s) in sizes.iter().enumerate() {
                offsets[i] = acc;
                acc += s + gap;
            }
            return offsets;
        }
        match mode {
            "stretch" | "normal" => {
                let per = free / n as f32;
                for s in sizes.iter_mut() {
                    *s += per;
                }
            }
            "flex-end" | "end" => {
                for o in offsets.iter_mut() {
                    *o += free;
                }
            }
            "center" => {
                for o in offsets.iter_mut() {
                    *o += free / 2.0;
                }
            }
            "space-between" if n > 1 => {
                let step = free / (n - 1) as f32;
                for (i, o) in offsets.iter_mut().enumerate() {
                    *o += step * i as f32;
                }
            }
            "space-around" => {
                let step = free / n as f32;
                for (i, o) in offsets.iter_mut().enumerate() {
                    *o += step * (i as f32 + 0.5);
                }
            }
            "space-evenly" => {
                let step = free / (n + 1) as f32;
                for (i, o) in offsets.iter_mut().enumerate() {
                    *o += step * (i as f32 + 1.0);
                }
            }
            _ => {}
        }
        let mut acc = 0.0f32;
        for (i, s) in sizes.iter().enumerate() {
            offsets[i] += acc;
            acc += s + gap;
        }
        offsets
    };
    // Columns are distributed before item widths are resolved:
    // `justify-content: stretch` grows the tracks, and item
    // widths (and the height probes) must use the final sizes.
    let justify_content = style_keyword(&node.style, PropertyId::JustifyContent).unwrap_or("normal");
    let mut col_sizes = col_sizes;
    let col_offsets = distribute(&mut col_sizes, gap_col, Some(content_width), justify_content);

    // --- resolve item widths (needs column sizes), then probe
    // heights at those widths ---
    let justify_items = style_keyword(&node.style, PropertyId::JustifyItems).unwrap_or("normal");
    let align_items = style_keyword(&node.style, PropertyId::AlignItems).unwrap_or("stretch");
    // M12 Fase C: the height probe can be skipped when its result
    // is already known (see `definite_probe_height`): no probe is
    // needed for a definite-height item when no item in the
    // container is baseline-aligned (the probe's baseline is only
    // read by the `baseline` arm in final placement).
    let any_baseline = placed.iter().any(|p| {
        let item = &node.children[p.idx];
        let align_self = style_keyword(&item.style, PropertyId::AlignSelf).unwrap_or("auto");
        align_self == "baseline" || (align_self == "auto" && align_items == "baseline")
    });
    let mut widths: Vec<f32> = Vec::with_capacity(placed.len());
    let mut heights: Vec<f32> = Vec::with_capacity(placed.len());
    let mut baselines: Vec<f32> = Vec::with_capacity(placed.len());
    for (pi, p) in placed.iter().enumerate() {
        let child = &node.children[p.idx];
        let m = &measures[pi];
        let area_w: f32 = (p.col..p.col + p.col_span).map(|c| col_sizes[c]).sum::<f32>()
            + gap_col * p.col_span.saturating_sub(1) as f32;
        let justify_self = style_keyword(&child.style, PropertyId::JustifySelf).unwrap_or("auto");
        let align = match justify_self {
            "auto" => justify_items,
            other => other,
        };
        let stretch = matches!(align, "stretch" | "normal");
        let definite_w = match child.style.get(PropertyId::Width) {
            Some(CssValue::Keyword(k)) if k == "auto" => None,
            Some(v) => resolve_length(v, font_size, font_size, ctx.viewport, Some(area_w)).map(|c| {
                if style_keyword(&child.style, PropertyId::BoxSizing) == Some("border-box") {
                    (c - m.pad_border_w).max(0.0)
                } else {
                    c
                }
            }),
            None => None,
        };
        let min_w = child
            .style
            .get(PropertyId::MinWidth)
            .and_then(|v| resolve_length(v, font_size, font_size, ctx.viewport, Some(area_w)))
            .unwrap_or_else(|| {
                // `min-width: auto` → min-content (automatic minimum).
                if is_auto(child.style.get(PropertyId::MinWidth)) {
                    m.min_w
                } else {
                    0.0
                }
            })
            .max(0.0);
        let max_w = child
            .style
            .get(PropertyId::MaxWidth)
            .and_then(|v| resolve_length(v, font_size, font_size, ctx.viewport, Some(area_w)))
            .unwrap_or(f32::INFINITY);
        // NOTE: `min-width: auto` is the initial value, so an
        // item with no authored min-width also takes the
        // min-content floor above (the `is_auto` branch).
        let w = resolve_item_size(definite_w, min_w, max_w, m.max_w, area_w, m.margin_w, stretch);
        widths.push(w);
        // M12 Fase C: skip the probe when `definite_probe_height`
        // knows the answer (definite absolute height, no baseline
        // alignment in the container). The pushed height must be
        // exactly what the probe would have produced — the
        // clamped definite content height — and the baseline is
        // 0.0 (unread when nothing is baseline-aligned).
        if !any_baseline {
            if let Some(h) = definite_probe_height(child, m.pad_border_h, font_size, ctx) {
                heights.push(h);
                baselines.push(0.0);
                continue;
            }
        }
        // Probe the height at the resolved width (also yields the
        // first baseline for align-self: baseline).
        let mut probe = clone_for_measure(child);
        let probe_cb = Cb {
            content: LayoutRect::new(0.0, 0.0, content_width, 0.0),
            positioned_padding: LayoutRect::new(0.0, 0.0, ctx.viewport.width, ctx.viewport.height),
        };
        let __probe_start = std::time::Instant::now();
        {
            // M12 Fase A: probe layouts stay out of the phase
            // table (they have their own M11 counters).
            let _suppress = crate::probe_stats::suppress_phase_timing();
            crate::layout::layout_node(
                &mut probe,
                ctx,
                &probe_cb,
                &LayoutConstraints { available_width: w + m.pad_border_w, available_height: None },
                font_size,
                weight,
                Some(w),
                None,
                Some(LayoutPoint::new(0.0, 0.0)),
                None,
            );
        }
        crate::probe_stats::record_probe_layout(__probe_start.elapsed());
        heights.push(probe.box_model.content.height);
        baselines.push(if probe.baseline > 0.0 { probe.baseline } else { 0.0 });
    }

    // --- size rows ---
    let mut row_content = vec![(0.0f32, 0.0f32); nrows];
    for (pi, p) in placed.iter().enumerate() {
        // Row auto sizing uses the item height at its resolved
        // column width (a min-content height is not measured in M9).
        contribute(&mut row_content, p.row, p.row_span, heights[pi], heights[pi]);
    }
    let row_sizes = size_tracks(&row_tracks, definite_h, gap_row, &row_content);

    // --- content distribution: align-content (rows) ---
    let align_content = style_keyword(&node.style, PropertyId::AlignContent).unwrap_or("normal");
    let mut row_sizes = row_sizes;
    let row_offsets = distribute(&mut row_sizes, gap_row, definite_h, align_content);

    // --- final placement ---
    // Baseline offsets per row (align-self: baseline): the maximum
    // margin-box baseline of ALL items in the row — the line
    // baseline is defined by every item, not just the ones being
    // aligned (§9.4 step 9, applied to grid rows).
    let mut row_baseline: Vec<f32> = vec![0.0; nrows];
    for (pi, p) in placed.iter().enumerate() {
        let child = &node.children[p.idx];
        let h = heights[pi];
        // Margin-box baseline: top margin + top border/padding +
        // the first baseline — or the bottom margin edge when the
        // item has no baseline (synthesized, §9.4 step 9).
        let edges = resolve_edges(child, ctx, content_width, font_size);
        let off = if baselines[pi] > 0.0 {
            edges.margin.top + edges.border.top + edges.padding.top + baselines[pi]
        } else {
            edges.margin.top + edges.border.top + edges.padding.top + h + edges.padding.bottom
                + edges.border.bottom
                + edges.margin.bottom
        };
        row_baseline[p.row] = row_baseline[p.row].max(off);
    }

    for (pi, p) in placed.iter().enumerate() {
        let child = &node.children[p.idx];
        let edges = resolve_edges(child, ctx, content_width, font_size);
        let m = &measures[pi];
        let area_x = col_offsets[p.col];
        let area_y = row_offsets[p.row];
        let area_w: f32 = (p.col..p.col + p.col_span).map(|c| col_sizes[c]).sum::<f32>()
            + gap_col * p.col_span.saturating_sub(1) as f32;
        let area_h: f32 = (p.row..p.row + p.row_span).map(|r| row_sizes[r]).sum::<f32>()
            + gap_row * p.row_span.saturating_sub(1) as f32;

        let justify_self = style_keyword(&child.style, PropertyId::JustifySelf).unwrap_or("auto");
        let align_self = style_keyword(&child.style, PropertyId::AlignSelf).unwrap_or("auto");
        let halign = match justify_self {
            "auto" => justify_items,
            other => other,
        };
        let valign = if align_self == "auto" { align_items } else { align_self };
        let hstretch = matches!(halign, "stretch" | "normal");
        let vstretch = matches!(valign, "stretch" | "normal");
        let w = widths[pi];
        // Height: definite, else stretch, else probed content height.
        let definite_h_item = match child.style.get(PropertyId::Height) {
            Some(CssValue::Keyword(k)) if k == "auto" => None,
            Some(v) => resolve_length(v, font_size, font_size, ctx.viewport, Some(area_h)).map(|c| {
                if style_keyword(&child.style, PropertyId::BoxSizing) == Some("border-box") {
                    (c - m.pad_border_h).max(0.0)
                } else {
                    c
                }
            }),
            None => None,
        };
        let min_h = child
            .style
            .get(PropertyId::MinHeight)
            .and_then(|v| resolve_length(v, font_size, font_size, ctx.viewport, Some(area_h)))
            .unwrap_or(0.0)
            .max(0.0);
        let max_h = child
            .style
            .get(PropertyId::MaxHeight)
            .and_then(|v| resolve_length(v, font_size, font_size, ctx.viewport, Some(area_h)))
            .unwrap_or(f32::INFINITY);
        let h = resolve_item_size(definite_h_item, min_h, max_h, heights[pi], area_h, m.margin_h, vstretch);

        // Auto margins absorb the free space in the area (§10.4 /
        // CSS Align: auto margins on grid items absorb free space
        // before alignment).
        let (mx_start_auto, mx_end_auto) = (
            is_auto(child.style.get(PropertyId::MarginLeft)),
            is_auto(child.style.get(PropertyId::MarginRight)),
        );
        let (my_start_auto, my_end_auto) = (
            is_auto(child.style.get(PropertyId::MarginTop)),
            is_auto(child.style.get(PropertyId::MarginBottom)),
        );
        let free_x = (area_w - w - m.margin_w).max(0.0);
        let free_y = (area_h - h - m.margin_h).max(0.0);
        let auto_count_x = mx_start_auto as usize + mx_end_auto as usize;
        let auto_count_y = my_start_auto as usize + my_end_auto as usize;
        let (mx_start, mx_end) = (
            if mx_start_auto { free_x / auto_count_x.max(1) as f32 } else { edges.margin.left },
            if mx_end_auto { free_x / auto_count_x.max(1) as f32 } else { edges.margin.right },
        );
        let (my_start, my_end) = (
            if my_start_auto { free_y / auto_count_y.max(1) as f32 } else { edges.margin.top },
            if my_end_auto { free_y / auto_count_y.max(1) as f32 } else { edges.margin.bottom },
        );
        let _ = (mx_end, my_end);

        let x_off = if auto_count_x > 0 {
            0.0
        } else {
            match halign {
                "end" | "flex-end" | "self-end" | "right" => area_w - w - m.margin_w,
                "center" => (area_w - w - m.margin_w) / 2.0,
                _ => 0.0, // start / stretch / normal / baseline
            }
        };
        let y_off = if auto_count_y > 0 {
            0.0
        } else {
            match valign {
                "end" | "flex-end" | "self-end" => area_h - h - m.margin_h,
                "center" => (area_h - h - m.margin_h) / 2.0,
                "baseline" => {
                    let own = if baselines[pi] > 0.0 {
                        edges.margin.top + edges.border.top + edges.padding.top + baselines[pi]
                    } else {
                        edges.margin.top + edges.border.top + edges.padding.top + h
                            + edges.padding.bottom
                            + edges.border.bottom
                            + edges.margin.bottom
                    };
                    (row_baseline[p.row] - own).max(0.0)
                }
                _ => 0.0, // start / stretch / normal
            }
        };
        let _ = hstretch;

        let origin_x = content_x + area_x + x_off + mx_start + edges.border.left + edges.padding.left;
        let origin_y = content_y + area_y + y_off + my_start + edges.border.top + edges.padding.top;
        let mut child = std::mem::replace(
            &mut node.children[p.idx],
            LayoutNode::new(None, Display::Inline, Default::default()),
        );
        let child_cb = Cb {
            content: LayoutRect::new(content_x, content_y, content_width, content_h),
            positioned_padding: cb.positioned_padding,
        };
        crate::layout::layout_node(
            &mut child,
            ctx,
            &child_cb,
            &LayoutConstraints {
                available_width: content_width,
                available_height: definite_h,
            },
            font_size,
            weight,
            Some(w),
            Some(h),
            Some(LayoutPoint::new(origin_x, origin_y)),
            None,
        );
        // Write resolved auto margins back into the box model.
        if mx_start_auto {
            child.box_model.margin.left = mx_start;
        }
        if mx_end_auto {
            child.box_model.margin.right = mx_end;
        }
        if my_start_auto {
            child.box_model.margin.top = my_start;
        }
        if my_end_auto {
            child.box_model.margin.bottom = my_end;
        }
        node.children[p.idx] = child;
    }

    // The container's first baseline: the first item in
    // order-sorted order with a baseline (§10.6).
    let mut first_baseline = 0.0f32;
    for p in &placed {
        let b = node.children[p.idx].baseline;
        if b > 0.0 {
            first_baseline = b;
            break;
        }
    }
    node.baseline = first_baseline;

    let height = row_sizes.iter().sum::<f32>() + gap_row * nrows.saturating_sub(1) as f32;
    (height, abs)
}

/// Preferred (min-content, max-content) **border-box** widths of a
/// grid container (for shrink-to-fit / inline-grid). Tracks size
/// from content only (a definite container is not available here),
/// so `fr` tracks behave as `auto` and % tracks count as 0.
pub fn grid_preferred_widths(
    node: &LayoutNode,
    measurer: &dyn TextMeasurer,
    parent_font_size: f32,
    root_font_size: f32,
) -> (f32, f32) {
    let font_size = resolve_font_size(&node.style, parent_font_size, root_font_size);
    let pad_border = {
        let pad = crate::lengths::edge_sum(
            &node.style,
            PropertyId::PaddingLeft,
            PropertyId::PaddingRight,
            font_size,
            root_font_size,
        );
        let bdr = crate::lengths::border_width(&node.style, font_size, root_font_size) * 2.0;
        pad + bdr
    };
    let gap_col = node
        .style
        .get(PropertyId::ColumnGap)
        .and_then(|v| resolve_length(v, font_size, root_font_size, LayoutSize::zero(), None))
        .unwrap_or(0.0)
        .max(0.0);
    let (col_tracks, _) = node
        .style
        .get(PropertyId::GridTemplateColumns)
        .map(|v| parse_track_list(v, font_size, root_font_size, LayoutSize::zero(), None, gap_col))
        .unwrap_or_default();
    // Items in order-sorted order (order affects placement only
    // through which tracks fill first; min/max sums are the same).
    let mut items: Vec<usize> = Vec::new();
    for (i, child) in node.children.iter().enumerate() {
        if child.display == Display::None
            || matches!(child.position, Position::Absolute | Position::Fixed)
        {
            continue;
        }
        items.push(i);
    }
    let mut col_content: Vec<(f32, f32)> = vec![(0.0, 0.0); col_tracks.len().max(1)];
    if col_tracks.is_empty() {
        // No explicit columns: a single implicit column; the
        // container's width is the widest item.
        for &i in &items {
            let (cmin, cmax) = preferred_widths(&node.children[i], measurer, font_size, root_font_size);
            col_content[0].0 = col_content[0].0.max(cmin);
            col_content[0].1 = col_content[0].1.max(cmax);
        }
        let sizes = size_tracks(&[TrackSize::Auto], None, gap_col, &col_content);
        return (sizes[0] + pad_border, sizes[0] + pad_border);
    }
    // With an explicit template, auto-placement fills columns in
    // order (row flow assumed for the min/max sum — the column flow
    // case is a documented approximation: it uses the same order).
    let ncols = col_tracks.len();
    for (k, &i) in items.iter().enumerate() {
        let col = k % ncols;
        let (cmin, cmax) = preferred_widths(&node.children[i], measurer, font_size, root_font_size);
        col_content[col].0 = col_content[col].0.max(cmin);
        col_content[col].1 = col_content[col].1.max(cmax);
    }
    let sizes = size_tracks(&col_tracks, None, gap_col, &col_content);
    let total: f32 = sizes.iter().sum::<f32>() + gap_col * ncols.saturating_sub(1) as f32;
    (total + pad_border, total + pad_border)
}

#[cfg(test)]
mod tests {
    use super::*;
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

    // ---- M9 grid corpus ----
    // Every expectation is hand-computed from CSS Grid §7–§8
    // (cited per test). Items have height:10px unless the test is
    // about heights; empty items have no text content.

    #[test]
    fn grid_two_col_fr() {
        // §7.2.3: 300px, two 1fr tracks -> 150 each.
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:grid;grid-template-columns:1fr 1fr;width:300px\">\
             <div style=\"height:10px\"></div><div style=\"height:10px\"></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.width, 150.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.x, 150.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.width, 150.0);
        approx(box_of(&tree, &doc, "div", 0).box_model.content.height, 10.0);
    }

    #[test]
    fn grid_repeat_three_fr() {
        // §7.2.2: repeat(3, 1fr) on 300px -> 100 each.
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:grid;grid-template-columns:repeat(3, 1fr);width:300px\">\
             <div style=\"height:10px\"></div><div style=\"height:10px\"></div><div style=\"height:10px\"></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 2).box_model.content.x, 100.0);
        approx(box_of(&tree, &doc, "div", 3).box_model.content.x, 200.0);
    }

    #[test]
    fn grid_fixed_plus_fr() {
        // §7.2.3: 100px + 1fr on 300px -> 100, 200.
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:grid;grid-template-columns:100px 1fr;width:300px\">\
             <div style=\"height:10px\"></div><div style=\"height:10px\"></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.width, 100.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.x, 100.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.width, 200.0);
    }

    #[test]
    fn grid_minmax_fr() {
        // §7.2.3: minmax(100px, 1fr) 1fr on 300px. Bases 100 + 0,
        // free 200 shared equally by the two flexible tracks ->
        // 200, 100.
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:grid;grid-template-columns:minmax(100px, 1fr) 1fr;width:300px\">\
             <div style=\"height:10px\"></div><div style=\"height:10px\"></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.width, 200.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.x, 200.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.width, 100.0);
    }

    #[test]
    fn grid_span_two_columns() {
        // §8.5: grid-column: 1 / 3 spans both 100px tracks of a
        // 200px grid; the second item auto-places into row 2.
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:grid;grid-template-columns:1fr 1fr;width:200px\">\
             <div style=\"grid-column:1 / 3;height:10px\"></div><div style=\"height:10px\"></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.width, 200.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.y, 10.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.x, 0.0);
    }

    #[test]
    fn grid_negative_lines() {
        // §8.3: line -1 is the last line, -2 the one before it.
        // -2 / -1 on a 3-column 300px grid is column 3 (x=200).
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:grid;grid-template-columns:1fr 1fr 1fr;width:300px\">\
             <div style=\"grid-column:-2 / -1;height:10px\"></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.x, 200.0);
        approx(box_of(&tree, &doc, "div", 1).box_model.content.width, 100.0);
    }

    #[test]
    fn grid_auto_placement_with_spanning_item() {
        // §8.5: A spans 2 columns (row 1); B and C auto-place
        // into row 2, columns 1 and 2.
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:grid;grid-template-columns:1fr 1fr;width:200px\">\
             <div style=\"grid-column:span 2;height:10px\"></div>\
             <div style=\"height:10px\"></div><div style=\"height:10px\"></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.width, 200.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.y, 10.0);
        approx(box_of(&tree, &doc, "div", 3).box_model.content.x, 100.0);
        approx(box_of(&tree, &doc, "div", 3).box_model.content.y, 10.0);
    }

    #[test]
    fn grid_implicit_rows_from_auto_rows() {
        // §7.2.1 + §7.5: explicit row 20px, implicit rows from
        // grid-auto-rows: 50px. Item 3 lands in row 2 at y=20
        // with height 50 (stretch).
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:grid;grid-template-columns:1fr 1fr;grid-template-rows:20px;grid-auto-rows:50px;width:200px\">\
             <div></div><div></div><div></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.height, 20.0);
        approx(box_of(&tree, &doc, "div", 3).box_model.content.y, 20.0);
        approx(box_of(&tree, &doc, "div", 3).box_model.content.height, 50.0);
        approx(box_of(&tree, &doc, "div", 0).box_model.content.height, 70.0);
    }

    #[test]
    fn grid_gap_both_axes() {
        // §10.3 / §11: gap 10px on a 300px two-column grid ->
        // tracks (300-10)/2 = 145; second column at 155; second
        // row at 10 (item height) + 10 (gap) = 20.
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:grid;grid-template-columns:1fr 1fr;gap:10px;width:300px\">\
             <div style=\"height:10px\"></div><div style=\"height:10px\"></div><div style=\"height:10px\"></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.width, 145.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.x, 155.0);
        approx(box_of(&tree, &doc, "div", 3).box_model.content.y, 20.0);
    }

    #[test]
    fn grid_justify_content_center() {
        // §10.5: two 100px tracks in a 300px container, centered
        // -> free 100, offset 50.
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:grid;grid-template-columns:100px 100px;justify-content:center;width:300px\">\
             <div style=\"height:10px\"></div><div style=\"height:10px\"></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.x, 50.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.x, 150.0);
    }

    #[test]
    fn grid_justify_content_stretch_grows_tracks() {
        // §10.5: justify-content: stretch (and `normal`) grows
        // the tracks: two 100px tracks in 300px -> 150 each.
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:grid;grid-template-columns:100px 100px;width:300px\">\
             <div style=\"height:10px\"></div><div style=\"height:10px\"></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.width, 150.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.x, 150.0);
    }

    #[test]
    fn grid_align_self_end() {
        // §10.4: align-self: end puts the 20px item at the bottom
        // of its 50px row (y=30); the stretched sibling is 50px.
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:grid;grid-template-columns:100px 100px;grid-template-rows:50px;width:200px\">\
             <div style=\"height:20px;align-self:end\"></div><div></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.y, 30.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.height, 50.0);
    }

    #[test]
    fn grid_auto_track_by_content() {
        // §7.2.3: `auto` sizes to content — a 10-char word is
        // 80px at 8px/char; the 1fr track takes the remaining 220.
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:grid;grid-template-columns:auto 1fr;width:300px\">\
             <div style=\"height:10px\">aaaaaaaaaa</div><div style=\"height:10px\"></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.width, 80.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.x, 80.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.width, 220.0);
    }

    #[test]
    fn grid_auto_fill_keeps_empty_tracks() {
        // §7.2.3.2: repeat(auto-fill, minmax(100px, 1fr)) on
        // 450px -> floor(450/100) = 4 tracks; the two empty ones
        // stay, so each track is 450/4 = 112.5.
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:grid;grid-template-columns:repeat(auto-fill, minmax(100px, 1fr));width:450px\">\
             <div style=\"height:10px\"></div><div style=\"height:10px\"></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.width, 112.5);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.x, 112.5);
    }

    #[test]
    fn grid_auto_fit_collapses_empty_tracks() {
        // §7.2.3.2: repeat(auto-fit, ...) on 450px with 2 items
        // -> 4 tracks created, the 2 empty ones collapse, leaving
        // 2 tracks of 450/2 = 225.
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:grid;grid-template-columns:repeat(auto-fit, minmax(100px, 1fr));width:450px\">\
             <div style=\"height:10px\"></div><div style=\"height:10px\"></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.width, 225.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.x, 225.0);
    }

    #[test]
    fn grid_justify_items_center() {
        // §10.3: justify-items: center puts each 50px item in the
        // middle of its 100px cell: x=25 and x=125.
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:grid;grid-template-columns:1fr 1fr;justify-items:center;width:200px\">\
             <div style=\"width:50px;height:10px\"></div><div style=\"width:50px;height:10px\"></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.x, 25.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.x, 125.0);
    }

    #[test]
    fn grid_align_content_center() {
        // §10.5: two 20px rows in a 100px-tall container, centered
        // -> free 60, offset 30; row 2 starts at 30+20 = 50.
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:grid;grid-template-columns:1fr 1fr;grid-template-rows:20px 20px;align-content:center;height:100px;width:200px\">\
             <div style=\"height:10px\"></div><div style=\"height:10px\"></div>\
             <div style=\"height:10px\"></div><div style=\"height:10px\"></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.y, 30.0);
        approx(box_of(&tree, &doc, "div", 3).box_model.content.y, 50.0);
    }

    #[test]
    fn grid_explicit_row_and_column() {
        // §8.5: grid-row: 2 + grid-column: 2 places the item in
        // row 2, column 2 (x=100, y=30 on 100px/30px tracks).
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:grid;grid-template-columns:100px 100px;grid-template-rows:30px 30px;width:200px\">\
             <div style=\"height:10px\"></div><div style=\"grid-row:2;grid-column:2;height:10px\"></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.x, 0.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.x, 100.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.y, 30.0);
    }

    #[test]
    fn grid_order_changes_placement() {
        // §8.5: placement follows `order`-modified document
        // order — the order:1 item (second in the DOM) is placed
        // first, at x=0.
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:grid;grid-template-columns:1fr 1fr;width:200px\">\
             <div style=\"order:2;height:10px\"></div><div style=\"order:1;height:10px\"></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 2).box_model.content.x, 0.0);
        approx(box_of(&tree, &doc, "div", 1).box_model.content.x, 100.0);
    }

    #[test]
    fn grid_inline_shrink_to_fit() {
        // §7.2 + shrink-to-fit: an inline-grid with `1fr 1fr`
        // sizes its tracks from content (32 + 48 = 80px wide);
        // the items then stretch to fill their 40px cells.
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:inline-grid;grid-template-columns:1fr 1fr\">\
             <div>aaaa</div><div>bbbbbb</div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 0).box_model.content.width, 80.0);
        approx(box_of(&tree, &doc, "div", 1).box_model.content.width, 40.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.x, 40.0);
    }

    #[test]
    fn grid_dense_parsed_but_placement_stays_sparse() {
        // §8.5: `dense` is accepted by the style layer, but M9
        // placement stays sparse. A spans 2 cols (row 1), B spans
        // 2 cols (row 2), C takes the last cell of row 2 — the
        // hole at row 1, column 3 is left empty, and D (span 1)
        // goes to row 3 (y=20) instead of backfilling it (dense
        // would put D at x=200, y=0).
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:grid;grid-template-columns:1fr 1fr 1fr;grid-auto-flow:row dense;width:300px\">\
             <div style=\"grid-column:span 2;height:10px\"></div>\
             <div style=\"grid-column:span 2;height:10px\"></div>\
             <div style=\"height:10px\"></div><div style=\"height:10px\"></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 3).box_model.content.x, 200.0);
        approx(box_of(&tree, &doc, "div", 3).box_model.content.y, 10.0);
        approx(box_of(&tree, &doc, "div", 4).box_model.content.y, 20.0);
        approx(box_of(&tree, &doc, "div", 4).box_model.content.x, 0.0);
    }

    #[test]
    fn grid_auto_margins() {
        // CSS Align §6.2: auto margins absorb the free space in
        // the grid area. Item 1 (margin-left: auto) sits at x=50
        // in its 100px cell; item 2 (both margins auto) is
        // centered at 100+25 = 125.
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:grid;grid-template-columns:1fr 1fr;width:200px\">\
             <div style=\"width:50px;height:10px;margin-left:auto\"></div>\
             <div style=\"width:50px;height:10px;margin-left:auto;margin-right:auto\"></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.x, 50.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.x, 125.0);
    }

    #[test]
    fn grid_align_self_baseline() {
        // §10.4: align-self: baseline aligns the first baselines.
        // 16px text (baseline 12.8) and 32px text (baseline 25.6)
        // share the line baseline 25.6, so the 16px item shifts
        // down 12.8px.
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:grid;grid-template-columns:1fr 1fr;width:200px\">\
             <div style=\"font-size:16px;align-self:baseline\">a</div>\
             <div style=\"font-size:32px\">b</div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.y, 12.8);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.y, 0.0);
    }

    #[test]
    fn grid_definite_height_skip_matches_probe() {
        // M12 Fase C: definite-height items skip the height probe
        // — the row must still size to the definite height, even
        // when the content is taller (3 lines of 16px text =
        // 60px content vs height:40px). The probe would return
        // 40px; the skip must return exactly that.
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:grid;grid-template-columns:1fr 1fr;width:200px\">\
             <div style=\"height:40px;font-size:16px\">a<br>b<br>c</div>\
             <div style=\"height:40px\">d</div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.height, 40.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.y, 0.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.height, 40.0);
    }

    #[test]
    fn grid_min_height_clamp_matches_probe() {
        // M12 Fase C: height:20px + min-height:50px — the probe
        // would clamp to 50px; the skip must clamp identically,
        // so the auto row is 50px tall.
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:grid;grid-template-columns:1fr;width:200px\">\
             <div style=\"height:20px;min-height:50px\"></div>\
             <div style=\"height:10px\"></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.height, 50.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.y, 50.0);
    }

    #[test]
    fn grid_baseline_alignment_still_probes() {
        // M12 Fase C: a baseline-aligned item in the container
        // disables the probe skip for EVERY item (the row
        // baseline is the max over all items). Probes must run.
        use crate::probe_stats::{probe_stats, reset_probe_stats};
        let html = "<body style=\"margin:0\"><div style=\"display:grid;grid-template-columns:1fr 1fr;width:200px\">\
             <div style=\"height:40px;font-size:16px;align-self:baseline\">a</div>\
             <div style=\"height:40px\">b</div></div></body>";
        let doc = veyra_html::parse_document(html).document;
        let mut engine = StyleEngine::new();
        let styles = engine.compute(&doc);
        reset_probe_stats();
        let _tree = layout_document(&doc, &styles, LayoutSize::new(800.0, 600.0), &FixedMeasurer(0.5));
        assert!(
            probe_stats().layouts > 0,
            "baseline alignment must keep the probes"
        );
    }

    #[test]
    fn grid_percentage_height_still_probes() {
        // M12 Fase C: height:50% cannot resolve at probe time
        // (no row area height yet) — the item must still probe.
        use crate::probe_stats::{probe_stats, reset_probe_stats};
        let html = "<body style=\"margin:0\"><div style=\"display:grid;grid-template-columns:1fr;width:200px;height:200px\">\
             <div style=\"height:50%\">a</div></div></body>";
        let doc = veyra_html::parse_document(html).document;
        let mut engine = StyleEngine::new();
        let styles = engine.compute(&doc);
        reset_probe_stats();
        let tree = layout_document(&doc, &styles, LayoutSize::new(800.0, 600.0), &FixedMeasurer(0.5));
        assert!(
            probe_stats().layouts > 0,
            "percentage height must keep the probe"
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.height, 100.0);
    }

    #[test]
    fn grid_row_fr_with_definite_height() {
        // §7.2.3: two 1fr rows in a 200px-tall container -> 100
        // each; the third item (row 2) starts at y=100.
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:grid;grid-template-columns:1fr 1fr;grid-template-rows:1fr 1fr;height:200px;width:200px\">\
             <div></div><div></div><div></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 3).box_model.content.y, 100.0);
        approx(box_of(&tree, &doc, "div", 1).box_model.content.height, 100.0);
    }

    #[test]
    fn grid_minmax_auto_grows_to_content() {
        // §7.2.3: minmax(50px, auto) grows to its content max
        // (an 80px word) when there is free space.
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:grid;grid-template-columns:minmax(50px, auto);justify-content:flex-start;width:300px\">\
             <div style=\"height:10px\">aaaaaaaaaa</div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.width, 80.0);
    }

    #[test]
    fn grid_auto_flow_column() {
        // §8.5: grid-auto-flow: column fills down the first
        // column first: items 1-2 in column 1 (rows 1-2), item 3
        // in column 2, row 1. (justify-content: flex-start keeps
        // the implicit 100px columns from stretching to fill the
        // 300px container.)
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:grid;grid-template-rows:20px 20px;grid-auto-flow:column;grid-auto-columns:100px;justify-content:flex-start;width:300px\">\
             <div style=\"height:10px\"></div><div style=\"height:10px\"></div><div style=\"height:10px\"></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 1).box_model.content.x, 0.0);
        approx(box_of(&tree, &doc, "div", 2).box_model.content.y, 20.0);
        approx(box_of(&tree, &doc, "div", 3).box_model.content.x, 100.0);
        approx(box_of(&tree, &doc, "div", 3).box_model.content.y, 0.0);
    }

    #[test]
    fn grid_nested_in_flex() {
        // A grid inside a flex item lays out its own tracks: the
        // 150px grid splits into two 75px columns. (div 1 is the
        // grid container, divs 2-3 its items.)
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:flex;width:300px\">\
             <div style=\"display:grid;grid-template-columns:1fr 1fr;width:150px\">\
             <div style=\"height:10px\"></div><div style=\"height:10px\"></div></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 3).box_model.content.x, 75.0);
        approx(box_of(&tree, &doc, "div", 3).box_model.content.width, 75.0);
    }

    #[test]
    fn grid_flex_inside_grid_cell() {
        // A flex row inside a grid cell lays out its items: the
        // cell starts at x=100 (second 100px column); the flex
        // items sit at 100 and 120.
        let (doc, tree) = layout_html(
            "<body style=\"margin:0\"><div style=\"display:grid;grid-template-columns:100px 100px;width:200px\">\
             <div style=\"height:10px\"></div>\
             <div style=\"display:flex\"><div style=\"width:20px;height:10px\"></div>\
             <div style=\"width:20px;height:10px\"></div></div></div></body>",
        );
        approx(box_of(&tree, &doc, "div", 3).box_model.content.x, 100.0);
        approx(box_of(&tree, &doc, "div", 4).box_model.content.x, 120.0);
    }
}
