# Layout Evaluation (Milestone 3, 2026-11-06)

How the M3 layout engine was evaluated: text-measurement spike,
coverage against the plan, tests, fuzzing, and benchmarks. All numbers
are measured on this sandbox (Linux x86_64, 4 cores, ~7.7 GiB RAM,
rustc 1.99.1); nothing here is a performance claim about other machines.

## 1. Text spike (done FIRST, before the layout crate)

Question: can this sandbox fetch crates.io, and does real font shaping
work here?

- `cargo fetch` for a test manifest with `fontdb 0.21`,
  `rustybuzz 0.14`, `ttf-parser 0.21` **worked** (exit 0). An earlier
  raw `curl -I https://crates.io` 403 was a proxy artifact for raw
  curl; cargo itself reaches crates.io fine.
- Shaping spike vs DejaVu Sans (`/usr/share/fonts/truetype/dejavu/
  DejaVuSans.ttf`, upem 2048) at 16px, rustybuzz 0.14
  (`UnicodeBuffer::push_str`, `shape`, sum of `x_advance / upem *
  size`):

  | Text | Shaped width | Fallback estimator |
  |---|---|---|
  | `Hello` | **40.55** | 40.00 |
  | Arabic `مرحبا` | **36.99** | 40.00 |
  | combining `e` + U+0301 | **9.84** | 8.00 |
  | emoji `😀` | **16.68** | 16.00 |
  | mixed `Hello مرحبا` | **93.11** | 88.00 |
  | `hello world` | **87.80** | 88.00 |

- Consequence: `RealFontMeasurer` **is implemented** behind cargo
  feature `real-text` (default OFF; the default build stays
  zero-dependency). It uses fontdb discovery + rustybuzz shaping for
  whole-text width, cluster-mapped `char_widths` (a ligature's
  advance lands on its first char, the rest get 0 — documented),
  and ttf-parser metrics for line-height/baseline. When no face
  resolves it falls back to `FallbackMeasurer`, never panics.
- The feature-gated unit test `real_measurer_shapes_dejavu`
  reproduces the spike numbers (Hello 40.55±1.0, combining 9.84±1.0,
  Arabic 36.99±2.0, `char_widths` sum == shaped width).
- `FallbackMeasurer` is honestly an **estimator**: combining marks 0,
  wide/East-Asian/emoji 1.0em, everything else 0.5em. It is the
  default only because real text is opt-in; it is never presented as
  measurement.

## 2. Coverage vs the M3 plan

| Area | Status |
|---|---|
| Geometry types (`Px`, `LayoutPoint/Size/Rect`, `EdgeSizes`, `BoxModel`) | Done, unit-tested (rect ops, box-model conversions) |
| Length resolution (px/em/rem/%/vw/vh/vmin/vmax/pt/pc/in/cm/mm/q, font keywords, line-height) | Done, unit-tested |
| Box construction (display:none skipped, `<head>` skipped, anonymous blocks, `display:contents` splice, whitespace-only runs dropped) | Done |
| Block layout (fill/definitite/shrink widths, auto margins, min/max clamp, box-sizing, % height) | Done, unit-tested |
| Margin collapsing (siblings; parent/first; parent/last; flow-root exception) | Done, unit-tested. Empty blocks / self-collapsing NOT implemented (documented gap) |
| Inline layout (greedy breaking, white-space modes, text-align incl. justify, strut, baseline, vertical-align, `<br>`) | Done, unit-tested. No `overflow-wrap`; CJK/emoji break rules not implemented; inline-box padding/border not split across lines (single fragment per line, documented) |
| Positioning (static/relative/absolute/fixed, auto offsets = static position, z-index stored) | Done, unit-tested |
| Overflow (`overflow_size`, clip rect for hidden/scroll/auto) | Done, unit-tested. No scrollbars, no scrolling |
| Flexbox (row/column/reverse, wrap, grow/shrink/basis with iterative freezing §9.7, justify, align-items/self/content incl. real baselines, order, gap, auto margins, `flex-flow`) | Done, unit-tested (22 M9 tests in `layout.rs` + 28 grid tests in `grid.rs`; see `docs/LAYOUT_HARDENING_EVALUATION.md` §2). `flex-basis: content` ≡ `auto`; `min-height: auto` on column items is 0 |
| `LayoutEngine` caching (doc ptr + style version + viewport + dirty flag) | Done, unit-tested |
| Engine integration (`Engine::layout/layout_with_measurer/mark_layout_dirty/layout_tree`) | Done, integration-tested (incl. M9 grid hero, flex nav, JS `className` block → grid re-layout) |
| CLI (`veyra layout`, `veyra layout-fuzz`, layout benches) | Done |
| Grid (`display: grid`/`inline-grid`; explicit/implicit tracks, `fr`/`minmax()`/`repeat()` incl. auto-fill/fit, sparse auto-placement, alignment, `inline-grid`) | Done, unit-tested (28 tests in `grid.rs`). No `dense` (parsed, placement stays sparse), no subgrid, no `grid-template-areas`, spanning content divided evenly (not the full §7.2 dance); see `docs/LAYOUT_HARDENING_EVALUATION.md` §4 |
| `display: table/list-item` | Falls back to block (documented approximation); no table layout in M3/M9 |
| RTL / bidi | NOT implemented: `direction` is not a property in M3, layout is always LTR (documented gap) |
| `position: sticky` | Accepted by validation, treated as `relative` (documented approximation) |
| `visibility: collapse` | Treated as `hidden` (documented) |
| Negative margins | Clamped to 0 at resolution (documented subset); sibling collapse uses max of non-negative margins only |

### API notes (deviations from the plan, all intentional)

- The plan names the box type `LayoutBox`; the crate's type is
  `LayoutNode`, re-exported as `pub type LayoutBox = LayoutNode`.
- `LayoutNode` gained two fields beyond the plan: `clip:
  Option<LayoutRect>` (overflow clip rect) and `creates_bfc: bool`
  (flow-root/flex margin barrier), plus `relative_offset:
  LayoutPoint` (see below).
- `layout_node` takes a `LayoutConstraints` struct instead of two
  separate width/height parameters (same information, one argument).
- Relative offsets are **recorded during layout and applied in a
  final top-down pass** (`apply_relative_shifts`), not shifted inline:
  shifting inline moved the in-flow position siblings were laid out
  against (a relative box's next sibling drifted by the offset) and
  dragged fixed-position descendants along with the ancestor. The
  final pass shifts subtrees except fixed-position ones.
- Margin collapse uses a **recursive effective margin**
  (`collapsed_top_margin` / `collapsed_bottom_margin`): the margin
  that collapses out of a box is the max of its own margin and its
  first/last in-flow block child's, while no border/padding barrier
  intervenes. A one-level transfer double-counts when the chain runs
  html → body → p (8px + 20px instead of max(8, 20) = 20px); the
  recursive form is what the tests pin. Percentage margins in deep
  chains resolve against the outermost containing-block width
  (documented approximation).
- The root element's collapsed top margin offsets the initial
  containing block's origin in `layout_document` (the root has no
  parent to apply its margin).
- Whitespace-only anonymous blocks between block-level boxes are
  dropped in `build.rs` (`wrap_inline_runs`): they otherwise blocked
  margin collapsing. Runs that also contain real inline content are
  kept (the space inside is significant).
- `preferred_widths` for flex containers: row sums items (+ gaps),
  column takes the widest item; absolutely-positioned children do not
  contribute. (Previously measured as block — the max child.)
- `StyleMap` lookups during tree build go through a pointer index
  built once per pass (`StyleIndex` in `build.rs`): `StyleMap::get`
  is a linear scan, which made tree build O(n²). This is a
  layout-crate-local change; the M2 `StyleMap` itself is untouched.

## 3. Tests

- `veyra-layout` unit tests: **29 passed** (geometry, lengths, text,
  block, inline, display:none, positioning, overflow, flexbox,
  engine caching, flex shrink-to-fit). Deterministic
  `FixedMeasurer(0.5)` (8px/char at 16px) unless noted.
- `veyra-engine-api` layout integration tests
  (`crates/veyra-engine-api/tests/layout.rs`): **4 passed**
  (geometry from `<style>` + inline styles, display:none absent,
  second clean layout reuses cached styles — style version and
  layout count unchanged, mutation + dirty flags recompute).
- Full suite after M3: **140 tests, 0 failures** (106 M2 baseline +
  1 new veyra-style test + 29 layout unit + 4 engine integration).
  With `--features real-text`: **30/30** in `veyra-layout` (29 + the
  gated `real_measurer_shapes_dejavu`).
- `cargo build` (default + `real-text`): **zero warnings**.

## 4. Fuzzing (2026-11-06, debug build)

| Fuzzer | Iterations | Panics | Slowest iteration |
|---|---|---|---|
| `veyra layout-fuzz` (parse → style → layout) | 2,000 | **0** | 17,017 µs (#1548) |
| `veyra css-fuzz` (re-run) | 1,000 | **0** | 12,866 µs (#203) |
| `veyra fuzz` (HTML, re-run) | 1,000 | **0** | 1,977 µs (#578) |

No `layout-crashes/` output was produced (no panics).

## 5. Benchmarks (`veyra bench`, release, median of 7, 3 warmups)

Layout section (times `layout_document` incl. tree build):

| Bench | Input bytes | Median | Layout nodes |
|---|---|---|---|
| layout-100 | 1,103 | 0.93 ms | 114 |
| layout-1000 | 10,424 | 9.49 ms | 1,122 |
| layout-10000 | 104,264 | 105.81 ms | 11,202 |
| layout-deep (200 nested) | 6,262 | 2.76 ms | 203 |
| layout-wide (1,000 siblings) | 62,946 | 17.06 ms | 2,002 |
| layout-inline (5,000 words) | 43,977 | 3.89 ms | 4 |
| layout-block (article markup) | 67,014 | 69.18 ms | 7,202 |

These are the final verification numbers (release, median of 7, 3
warmups). An earlier run in the same session gave 0.92 / 10.35 /
107.18 / 2.81 / 17.48 / 3.78 / 70.57 ms for the same cases — the
differences are run-to-run variance on the shared sandbox VM, not
code changes.

Reading the numbers:

- Roughly linear in node count (~9–10 µs/node for block-heavy
  documents). The remaining per-node cost is dominated by
  `ComputedStyle` hashing/cloning: one `ComputedStyle` clone costs
  ~12 µs in a microbenchmark (52 properties, `HashMap` + `String`
  clones), and the tree build clones a style per element.
  **M11 update (2026-11-07):** that cost is now gone — the tree
  build shares styles via `Rc<ComputedStyle>` (no clone per
  element; one full clone round on layout-10000 was 58.08 ms,
  now 0.10 ms). Layout-10000 is 198.52 → 66.24 ms and
  layout-block 126.10 → 40.00 ms in the M11 bench
  (`docs/PERFORMANCE_EVALUATION.md` §3.6); the per-node cost
  on layout-10000 is now ~5.9 µs, and the layout pass itself
  (49.28 ms of the 64.31 ms profiler total) is the dominant
  remainder. The `layout-deep` O(depth²) note below still
  stands.
- **Inline layout was 13× faster after one fix:** the first
  measurement had layout-inline at **50.04 ms** because every inline
  atom cloned a whole `ComputedStyle`. Atoms now store only the font
  family string (the only style datum the inline pass reads);
  layout-inline is **3.78 ms** for the same 5,000 words. The
  10,000-node case improved 171.24 → 107.18 ms from the same change.
- `layout-deep` did **not** improve (2.81 ms, ~14 µs/node — the worst
  per-node in the suite): margin-collapse effective-margin walks and
  `compute_overflow`'s subtree unions are O(depth²) in the worst
  case for deeply nested trees. Known scaling note, not optimised in
  M3 (the plan says: design for incremental reflow, no premature
  optimisation).
- Style computation (M2, unchanged) is still the slowest pipeline
  stage at 94.31 ms / 204 elements / 800 rules in this run (107.53 ms
  in the M2 run — the difference is run-to-run variance); layout never
  recomputes styles — `LayoutEngine` consumes the `StyleMap` once
  per pass and caches on doc pointer + style version + viewport.
  **M11 update (2026-11-07):** style compute is no longer the
  slowest stage — it is 190.53 → 19.52 ms (9.76×) after
  allocation-free pseudos, `MatchContext`, and compiled sheets
  + rule index (`docs/PERFORMANCE_EVALUATION.md` §3).

## 6. Bugs found by M3 tests (fixed)

1. **M2 validation rejected unitless zero** (`margin:0`, `padding:0`,
   `width:0`): `is_length_or_pct` accepted only `Length` /
   `Percentage`, but the CSS parser produces `Number(0)` for `0`
   and CSS Values 4 §5.1.1 says unitless zero is a valid `<length>`.
   Fixed in `veyra-style/src/properties.rs` (one line). This is a
   drive-by correctness fix found by M3 tests, not a cascade/matching
   change: `margin:0` on `<body>` is the most common CSS in existence
   and it silently did nothing.
2. **Flex column main size** summed all lines and added inter-line
   gaps; for column flex the container's main size is the LONGEST
   line, and gaps belong between items within a line. Fixed in
   `flex.rs` (column `gap:10px` test went 50 → 60px).
3. **Auto margins on definite-width blocks** did not centre: the
   leftover was only given to auto margins for shrink-to-fit boxes.
   Per spec, a definite width + two auto margins splits the leftover.
   Fixed in `layout.rs`.
4. **Relative shift applied inline** moved following siblings and
   fixed descendants (see §2). Fixed with the deferred final pass.
5. **Fixed-position boxes used the positioned ancestor's padding box**
   as containing block when the shift ran inline (same root cause
   as 4).
6. **Whitespace-only anonymous blocks** blocked margin collapsing
   (see §2).

## 7. What is NOT in M3 (do not claim otherwise)

No paint, rasterization, compositor, GPU, browser UI, networking, or
JS. No grid/table layout (block fallback). No incremental reflow
beyond the dirty-flag cache (a full tree rebuild per dirty layout).
No per-node style invalidation (document-load granularity, inherited
from M2). No scrolling/scrollbars. No `overflow-wrap`, no CJK/emoji
line-break rules, no bidi/RTL. `z-index` is stored only — there is no
painting order yet. Text measurement defaults to the estimator unless
`--features real-text` is enabled.
