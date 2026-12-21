# Veyra Milestone 3 — Implementation Plan (Layout Engine)

Status: in progress (2026-11-06). Verified baseline before M3:
`cargo test` **106/106 green** (M1 63 incl. WPT tree-construction 77.8% + M2 43),
`cargo build` zero warnings. **Do not rewrite M1 or M2. Do not implement paint,
rasterization, compositor, GPU, browser UI, networking, or JS.** Layout only:
DOM + Computed Styles → Layout Tree + Geometry.

Read first: `docs/M2_PLAN.md`, `docs/CSS_EVALUATION.md`, `docs/ARCHITECTURE.md`,
`crates/veyra-style/src/computed.rs` (`ComputedStyle::get(PropertyId)`,
`StyleMap::get(&NodeRef)`, `StyleEngine::compute(&Document) -> StyleMap`),
`crates/veyra-style/src/properties.rs` (M2 property list + validation),
`crates/veyra-dom/src/traversal.rs` (`descendants_inclusive`, sibling helpers
in `node.rs`: `parent_node`, `previous_sibling`, `next_sibling`).

## Audit findings (verified 2026-11-06, do not re-assume)

- Computed styles are consumed via `StyleMap` (Vec<(NodeRef, ComputedStyle)>,
  ptr_eq lookup) — layout takes `&StyleMap` once per pass. **Never recompute
  styles inside layout** (M2 style-compute baseline is 107.53 ms / 204 el / 800 rules).
- M2 properties present: display, color, background(-color), font-family/size/
  weight/style, line-height, text-align, width, height, margin/padding/border
  (single width/style/color for all sides), opacity, visibility, white-space.
- **Missing for layout — ADD to `veyra-style` (extension, not rewrite):**
  `position`, `top`, `right`, `bottom`, `left`, `overflow`, `overflow-x`,
  `overflow-y`, `box-sizing`, `min-width`, `max-width`, `min-height`,
  `max-height`, `flex-direction`, `flex-wrap`, `justify-content`,
  `align-items`, `align-content`, `align-self`, `flex-grow`, `flex-shrink`,
  `flex-basis`, `order`, `flex` (shorthand → grow/shrink/basis), `gap`,
  `row-gap`, `column-gap`, `z-index`, `vertical-align`. All `is_inherited()=false`
  except none; initials: position=static, top/right/bottom/left=auto,
  overflow=visible, box-sizing=content-box, min-width/height=auto(0),
  max-width/height=none, flex-direction=row, flex-wrap=nowrap,
  justify-content=flex-start, align-items=stretch, align-content=normal
  (treat as stretch), align-self=auto, flex-grow=0, flex-shrink=1,
  flex-basis=auto, order=0, gap=0, z-index=auto, vertical-align=baseline.
  Validate per spec keywords; unknown → dropped by cascade (existing behaviour).
  `border-width` (single value) applies to all four sides in layout; per-side
  border longhands are NOT in M3 scope — document it.
- Fonts on this machine: system fonts exist (`/usr/share/fonts/truetype/`
  DejaVu, Liberation, Noto incl. Hebrew/Telugu). `~/.cargo/registry/` is
  **empty** (no cached crates) and a raw `curl -I https://crates.io` through
  the proxy returned 403 — **cargo's ability to fetch crates is UNVERIFIED**.
  The text spike (below) must test this first and record the outcome honestly.

## Architecture (no circular dependencies)

```
veyra-layout (depends: veyra-dom, veyra-css, veyra-style)
veyra-engine-api (adds layout re-exports + Engine layout methods)
veyra-cli (adds: `veyra layout <file.html> [--width N]`, `veyra layout-fuzz`, layout benches)
```

Layout geometry is **NOT stored in DOM nodes**. The layout tree is an owned
snapshot (`Vec`-based tree, no `Rc`), rebuilt when dirty. DOM nodes are
referenced by `NodeRef` (for `StyleMap` lookup and for callers to map a
layout node back to its element).

Coordinate system (document in code + docs): origin = top-left of the
**initial containing block** (viewport, default 800×600 unless the caller
passes another size); x → right, y → down; all units are CSS px as `f32`;
margins/borders/padding are outside→in (margin box ⊇ border box ⊇ padding
box ⊇ content box). Fractional px are kept (no rounding in M3 — paint may
round later).

## veyra-layout — public API contract (exact names; note deviations in docs)

```rust
// geometry.rs
pub type Px = f32;
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LayoutPoint { pub x: f32, pub y: f32 }
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LayoutSize { pub width: f32, pub height: f32 }
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LayoutRect { pub x: f32, pub y: f32, pub width: f32, pub height: f32 }
impl LayoutRect {
    pub fn right(&self) -> f32; pub fn bottom(&self) -> f32;
    pub fn contains_point(&self, p: LayoutPoint) -> bool;
    pub fn union(&self, other: LayoutRect) -> LayoutRect;
    pub fn inset(&self, e: EdgeSizes) -> LayoutRect; // shrink by edges (clamped at 0)
}
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct EdgeSizes { pub top: f32, pub right: f32, pub bottom: f32, pub left: f32 }
impl EdgeSizes { pub fn horizontal(&self) -> f32; pub fn vertical(&self) -> f32; pub fn zero() -> Self; }
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BoxModel { pub content: LayoutRect, pub padding: EdgeSizes, pub border: EdgeSizes, pub margin: EdgeSizes }
impl BoxModel {
    pub fn border_box(&self) -> LayoutRect;   // content expanded by padding+border
    pub fn padding_box(&self) -> LayoutRect;  // content expanded by padding
    pub fn margin_box(&self) -> LayoutRect;   // border box expanded by margin
}

// text.rs — measurement abstraction (THE text spike, see below)
pub trait TextMeasurer {
    /// Width of `text` at `font_size` px. Must never panic; empty text → 0.
    fn measure_text(&self, text: &str, font_size: f32, font_family: &str, font_weight: u16) -> f32;
    /// Per-character advances (same order as `text.chars()`), for line breaking.
    /// Default impl may call measure_text per char; override when cheaper.
    fn char_widths(&self, text: &str, font_size: f32, font_family: &str, font_weight: u16) -> Vec<f32>;
    /// Line height for a font size (used when computed line-height is `normal`).
    fn line_height(&self, font_size: f32) -> f32 { font_size * 1.2 }
    /// Distance from the top of the line box to the alphabetic baseline.
    fn baseline_offset(&self, font_size: f32) -> f32 { font_size * 0.8 }
}
/// Deterministic measurer for tests: every char advances `advance_em * font_size`.
pub struct FixedMeasurer(pub f32); // e.g. FixedMeasurer(0.5) → 8px/char at 16px
/// Unicode-aware estimator (NOT real glyph measurement — see spike): wide
/// (East Asian Wide/Fullwidth) chars = 1.0em, emoji = 1.0em, combining marks
/// = 0, other chars = 0.5em, scaled by font_size. Documented as provisional.
pub struct FallbackMeasurer;
/// Real font measurement — ONLY if the spike succeeds (see below).
/// `fontdb` discovery + `rustybuzz` shaping + `ttf-parser` advances, or
/// `cosmic-text` if that proves simpler. Behind cargo feature `real-text`.
/// If the spike fails, this type MUST NOT exist and the failure goes in
/// docs/LAYOUT_EVALUATION.md with the exact error observed.
#[cfg(feature = "real-text")]
pub struct RealFontMeasurer { /* ... */ }

// tree.rs
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Display { Block, Inline, InlineBlock, Flex, InlineFlex, FlowRoot, None }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Position { Static, Relative, Absolute, Fixed }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Overflow { Visible, Hidden, Scroll, Auto }
#[derive(Debug, Clone, PartialEq)]
pub struct InlineFragment {
    pub node: Option<NodeRef>,   // element the fragment belongs to (None for anonymous text)
    pub text: String,
    pub rect: LayoutRect,        // content-box-relative, absolute page coords
    pub baseline: f32,           // absolute y of the alphabetic baseline
}
#[derive(Debug, Clone, PartialEq)]
pub struct LineBox { pub rect: LayoutRect, pub baseline: f32, pub fragments: Vec<InlineFragment> }
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutNode {
    pub node: Option<NodeRef>,   // None for anonymous boxes
    pub is_anonymous: bool,
    pub display: Display,
    pub position: Position,
    pub z_index: Option<i32>,
    pub style: ComputedStyle,    // cloned from StyleMap (cheap enough for M3; note the cost in docs)
    pub box_model: BoxModel,     // content rect is in absolute page coords
    pub overflow_size: LayoutSize, // scrollable overflow size (content size incl. overflowing descendants)
    pub children: Vec<LayoutNode>,
    pub lines: Vec<LineBox>,     // non-empty only for inline formatting contexts
    pub text: Option<String>,    // Some(_) only for text-run leaf nodes (display Inline, no element)
    pub baseline: f32,           // absolute y, 0 when not applicable
}
impl LayoutNode {
    pub fn find_by_node(&self, node: &NodeRef) -> Option<&LayoutNode>; // ptr_eq, depth-first
    pub fn border_box(&self) -> LayoutRect;
    pub fn margin_box(&self) -> LayoutRect;
}
#[derive(Debug, Default)]
pub struct LayoutTree { pub root: Option<LayoutNode>, pub viewport: LayoutSize }
impl LayoutTree {
    pub fn find_by_node(&self, node: &NodeRef) -> Option<&LayoutNode>;
    pub fn element_count(&self) -> usize;
}

// layout.rs
#[derive(Debug, Clone, Copy)]
pub struct LayoutConstraints { pub available_width: f32, pub available_height: Option<f32> }
pub struct LayoutContext<'a> {
    pub viewport: LayoutSize,
    pub measurer: &'a dyn TextMeasurer,
    pub root_font_size: f32, // 16.0 unless <html> computes otherwise
}
pub fn layout_document(doc: &Document, styles: &StyleMap, viewport: LayoutSize, measurer: &dyn TextMeasurer) -> LayoutTree;
pub struct LayoutEngine {
    pub viewport: LayoutSize,
    pub dirty: bool,
    pub layout_count: u64, // how many full layouts have run (for tests/benches)
}
impl LayoutEngine {
    pub fn new(viewport: LayoutSize) -> Self;
    pub fn mark_dirty(&mut self);
    pub fn is_dirty(&self) -> bool;
    /// Returns the cached tree when clean AND the document root pointer AND
    /// the StyleMap pointer/version are unchanged; otherwise rebuilds.
    /// Takes `style_version: u64` from the caller (StyleEngine::version).
    pub fn layout(&mut self, doc: &Document, styles: &StyleMap, style_version: u64, measurer: &dyn TextMeasurer) -> &LayoutTree;
    pub fn tree(&self) -> Option<&LayoutTree>;
}
```

## Algorithms (implement per spec, document every simplification)

### Length resolution
`resolve_length(value: &CssValue, font_size: f32, root_font_size: f32, viewport: LayoutSize, percentage_base: Option<f32>) -> Option<f32>`:
`Px` → value; `Em` → × font_size; `Rem` → × root_font_size; `%` → × percentage_base
(None → unresolved/auto); `Vw/Vh/Vmin/Vmax` → × viewport; `Pt/Pc/In/Cm/Mm/Q` →
CSS absolute conversions (1in=96px etc.); `Number(0)` → 0; anything else → None.
`font-size` keywords (xx-small…xxx-large, smaller/larger) resolve against the
parent font size per CSS (medium=16px, scale ×1.2 steps; smaller/larger ×0.833/1.2).
`line-height: normal` → measurer.line_height; number → × font_size; length/% → resolved.

### Box construction (`build`)
Walk the DOM from the document element (`<html>`; if absent, empty tree).
Skip: non-element/text nodes except text; `display:none` subtrees entirely
(DOM still exists — assert this in tests); `<head>` and its descendants
(display:none via UA sheet — they are skipped by the same rule, no special case);
whitespace-only text nodes in a block context are dropped (CSS collapses them;
in `white-space: pre*` they are kept); comments/doctype never become boxes.
Text nodes become `LayoutNode { text: Some(..), display: Inline }` leaves.
Inline-level children of a block container are wrapped in anonymous block
boxes per CSS (an anonymous block holds a run of consecutive inline-level
children); a block container with mixed block+inline children gets anonymous
blocks around each inline run. `display:flow-root` = block + new block
formatting context (no margin leaking out — implement via BFC flag on the node:
margins of children do not collapse through it). `visibility:hidden` still
lays out (space reserved). `visibility:collapse` → treat as `hidden` in M3,
document it.

### Block layout
- Width: containing block width = content width of the containing block.
  `width:auto` → fill available (containing − margins − borders − padding);
  definite width → that; `min/max-width` clamp after resolution.
  Auto margins: if both auto and width is definite → split leftover equally
  (centering); one auto → takes the leftover; over-constrained → ignore
  `margin-right` (LTR). `box-sizing:border-box` → specified width includes
  padding+border. `margin-left/right: auto` on auto-width block → 0.
- Height: `height:auto` → sum of in-flow children (block children stacked,
  inline content = line boxes); definite height → that, clamped by min/max.
  Percentage heights resolve only when the containing block height is definite
  (else treated as auto — per spec; document + test).
- Vertical: children stacked top→bottom starting at the content-box top;
  each child's margin box top = cursor + margin collapsing (below).
- Margin collapsing (basic, documented subset): (a) adjacent in-flow siblings:
  collapsed = max(positive margins) + min(negative margins) — M3 implements
  non-negative only (negative margins are clamped to 0 at resolution and the
  clamping is documented); (b) parent/first-child and parent/last-child
  collapse when no border/padding/inline content intervenes; (c) no collapsing
  through a `flow-root`/flex container, or when the parent has a definite
  height... keep (a)+(b) + the flow-root exception; empty blocks and
  self-collapsing margins are NOT implemented — document.
- `inline-block`: shrink-to-fit width (preferred width = min(max-content,
  max(min-content, available))); height auto = content height. Implemented as
  an atomic inline-level box inside line layout (see inline).

### Inline layout
- Collect inline-level boxes + text runs into an inline formatting context.
- Whitespace: `white-space:normal/nowrap` → collapse runs of whitespace to a
  single space, drop leading/trailing space at line edges; `pre` → preserve,
  no wrapping; `pre-wrap` → preserve + wrap; `pre-line` → collapse + preserve
  newlines + wrap; `nowrap` → collapse, no wrap (overflow recorded).
- Line breaking: greedy, break at spaces (and after `-`? — break opportunities:
  spaces + hyphen-after, per UAX#14 simplified: spaces and after hyphens only;
  CJK/emoji break rules NOT implemented — document); use `char_widths` from
  the measurer so a break can split a text run mid-word only when a single
  word exceeds the line (overflow-wrap: normal → the word overflows the line,
  recorded; `overflow-wrap` is NOT a property in M3 — document the behaviour
  as "long words overflow", matching `normal`).
- Line boxes: height = max line-height of fragments in the line (strut: the
  block container's own line-height participates even on empty lines);
  baseline = top + max baseline offset of fragments; `vertical-align`:
  baseline (default), sub/super (±0.2em shift approx), top/bottom (align to
  line-box top/bottom), middle (align to x-height centre ≈ baseline − 0.25em);
  `text-align`: left/right/center/justify (justify = distribute extra space
  between words on all but the last line; `start`/`end` = left in LTR).
- Inline boxes (e.g. `<span>`, `<a>`, `<b>`): fragments carry the element's
  `NodeRef`; borders/padding on inline boxes are NOT split across lines in M3
  (single fragment per line, padding/border drawn on each fragment — paint's
  problem; layout records the fragment rect including the element's padding/
  border on that line, documented as an approximation).
- RTL: `direction` is NOT a property in M3. Text is laid out LTR always;
  bidi/RTL is a documented gap (the measurer still reports advances, but
  visual reordering is not done). Do NOT claim RTL support.
- Empty inline elements contribute zero width (except `<br>`: forces a line
  break — implement `br` as a break opportunity, since HTML puts it in the DOM).

### Positioning
- `static`: normal flow. `relative`: laid out in normal flow, then offset by
  resolved top/left (top wins over bottom, left wins over right in LTR);
  the original space is preserved (later siblings do not move).
- `absolute`: out of flow (does not affect siblings/parent height); containing
  block = nearest ancestor with position ≠ static, else the initial containing
  block (viewport); top/left/right/bottom resolve against the containing
  block's padding box; `auto` offsets → static position (where the box would
  have been in flow, approximated as the containing block's content origin +
  current cursor — document the approximation); width/height auto → shrink-to-fit.
- `fixed`: containing block = viewport; otherwise like absolute. (No scrolling
  in M3, so fixed ≡ absolute-to-viewport — say so.)
- `z-index`: stored on the node; no painting in M3, so stacking order is
  recorded only. Document.

### Overflow
- `visible`: children may exceed the padding box; `overflow_size` = union of
  the content box and all descendant border boxes (scrollable overflow area).
- `hidden`/`scroll`/`auto`: clip rect = padding box (recorded on the node as
  `clip: Option<LayoutRect>` — add this field to LayoutNode); `overflow_size`
  still recorded. No scrollbars, no scrolling UI, no scroll offsets in M3.

### Flexbox (foundation — do NOT claim full compliance)
- Container: `display:flex` (block-level) / `inline-flex` (inline-level,
  shrink-to-fit outer width). Items: in-flow children, in `order` order
  (stable sort); text runs wrapped in anonymous flex items; `display:none`
  children excluded; absolutely-positioned children are NOT flex items
  (they are laid out by the positioning rules, static position = flex
  container's content origin — document).
- Axes: `flex-direction` row/row-reverse/column/column-reverse;
  `flex-wrap` nowrap/wrap/wrap-reverse.
- Sizing: `flex-basis` (auto → item's content size from a measure pass:
  lay the item out with indefinite available width and take its max-content
  width — for text items this is the measurer width; for block items the
  preferred width); `flex-grow`/`flex-shrink` resolve free space per spec
  §9.7 (grow: distribute by grow factor; shrink: by shrink × scaled basis);
  `min/max-width/height` clamp the result; definite container main size.
- Alignment: `justify-content` (flex-start/flex-end/center/space-between/
  space-around/space-evenly), `align-items` (stretch/flex-start/flex-end/
  center/baseline≈), `align-self` override, `align-content` for multi-line
  (flex-start/flex-end/center/space-between/space-around/stretch).
- NOT in M3: `flex` shorthand longhands beyond grow/shrink/basis (covered),
  `gap` IS implemented (row/column gap between items/lines), `flex-flow`
  shorthand is NOT parsed (document), `align-content: normal` → stretch.
- Nested flex containers work (a flex item that is itself a flex container
  lays out its own items).

## Text spike (do this FIRST, record the outcome)

1. Check whether `cargo` can fetch from crates.io in this sandbox
   (`cargo add` a tiny crate in /tmp or `cargo fetch` with a test manifest).
   Record the exact result.
2. If fetching works: spike `fontdb` + `rustybuzz` (shaping) + `ttf-parser`
   (advances) against the system fonts (DejaVu Sans) — measure "Hello",
   an Arabic string, a combining-character string, and an emoji string;
   compare advances against the fallback estimator and record the numbers.
   Wire `RealFontMeasurer` behind feature `real-text` (default OFF in M3
   so the default build stays zero-dependency and reproducible; document
   how to enable it). Geometry tests must pass with BOTH measurers where
   they assert structure; tests that assert exact widths use `FixedMeasurer`.
3. If fetching fails: `RealFontMeasurer` does not exist; `FallbackMeasurer`
   is the shipped measurer; `docs/LAYOUT_EVALUATION.md` records the fetch
   failure verbatim and the consequence (no real shaping in M3; text layout
   is structurally correct but widths are estimates). **Do not** hand-roll a
   TTF parser in M3 scope, and do not present fallback widths as measured
   glyph advances.

## veyra-engine-api additions

Re-export `veyra_layout::{LayoutTree, LayoutNode, LayoutBox, LayoutRect,
LayoutSize, LayoutPoint, BoxModel, EdgeSizes, LayoutEngine, TextMeasurer,
FallbackMeasurer, FixedMeasurer, Display, Position, Overflow}`.
`Engine` additions:
```rust
pub fn layout(&mut self, viewport_width: f32, viewport_height: f32) -> &LayoutTree;
pub fn layout_with_measurer(&mut self, viewport_width: f32, viewport_height: f32, measurer: &dyn TextMeasurer) -> &LayoutTree;
pub fn mark_layout_dirty(&mut self);
pub fn layout_tree(&self) -> Option<&LayoutTree>;
```
`layout()` uses `FallbackMeasurer` and the cached `StyleMap` (recompute styles
first if dirty — style recompute happens at most once per layout call).
`load_html`/`navigate` mark BOTH style and layout dirty.

## Tests (all must pass; do not weaken M1/M2 tests)

- veyra-layout unit tests (deterministic, `FixedMeasurer(0.5)` unless noted):
  geometry (rect union/inset, box-model conversions), length resolution
  (px/em/rem/%/vw/absolute units, auto→None, font-size keywords),
  box model (content-box vs border-box, padding/border/margin arithmetic),
  block (nested blocks, width auto vs definite, auto margins centering,
  height auto vs definite, % height definite-vs-auto parent, margin
  collapsing siblings + parent/first-child, flow-root blocks collapsing),
  inline (line breaking at spaces, wrapping, text-align center/right/justify,
  line-height/strut, baseline + vertical-align, `br` break, white-space
  pre/nowrap, long-word overflow), display:none (subtree absent from tree,
  DOM intact), positioning (relative offset preserves space, absolute vs
  positioned ancestor vs viewport, fixed≡viewport, auto offsets),
  overflow (visible overflow_size, hidden clip rect), flexbox (row/column,
  direction reverse, wrap, grow, shrink, basis, justify variants,
  align-items incl. stretch, align-self, order, gap).
- `crates/veyra-engine-api/tests/layout.rs` integration: load HTML with
  `<style>` + inline styles, assert geometry of named elements via
  `find_by_node`; a `<div style="display:none">` child is absent;
  `mark_layout_dirty` + mutation → recompute reflects the change;
  layout consumes the cached StyleMap (style recompute count does not grow
  on a second layout call with no changes — expose a counter or test via
  `layout_count` on the engine).
- Fuzz: `veyra layout-fuzz [--iterations N] [--seed S]` — mutate HTML+CSS
  inputs, run parse → style → layout under `catch_unwind`; ≥2,000 iterations,
  0 panics target. Re-run `veyra css-fuzz` 1,000 + `veyra fuzz` 1,000.
- Benchmarks: extend `veyra bench` with layout sections on generated docs:
  100 / 1,000 / 10,000 nodes, deep nesting (depth ~200), wide tree
  (1,000 siblings), inline-heavy, block-heavy — median of 7, same format as
  the CSS benches. Record real numbers only.

## Docs to update (in the same work)

- New `docs/LAYOUT_EVALUATION.md`: text-spike outcome (fetch test, shaping
  numbers if any), coverage table, test/fuzz/bench numbers, known gaps.
- `docs/ARCHITECTURE.md`: layout layer, tree snapshot model, invalidation.
- `docs/ROADMAP.md`: Phase 2 layout items checked (M3 date + numbers);
  paint/compositor remain open.
- `docs/COMPATIBILITY.md`: Layout → Partial with limits.
- `docs/ENGINE_DECISIONS.md`: append M3 decisions (own layout vs Taffy —
  own layout implemented per M1 decision, Taffy not used; text spike outcome;
  owned snapshot tree vs geometry-in-DOM; margin-collapsing subset).
- `docs/BENCHMARKS.md`: layout bench numbers (real measurements only).
- `README.md`: M3 status line.

## Verification before reporting

`cargo build` (zero warnings), `cargo test` (all green, old 106 + new),
`cargo run --release -p veyra-cli -- bench`, `layout-fuzz` ≥2,000 iterations,
`veyra layout <sample.html>` smoke test with a hand-checked geometry case.
Report ONLY measured numbers. If something is not implemented, say so in the
docs and the final message — never claim it.
