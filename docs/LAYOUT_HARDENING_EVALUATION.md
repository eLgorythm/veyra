# Layout Hardening Evaluation (Milestone 9, 2026-11-07)

M9 closes the four documented flexbox gaps from M3 (iterative
freezing, `flex-flow`, real baselines, `align-content: normal`),
fixes a fuzzer-found §9.4 line-cross bug, and implements CSS Grid
from scratch (own code, no Taffy — the M3 decision stands, see
`ENGINE_DECISIONS.md` §18). Everything below is measured in this
repo on 2026-11-07; nothing is claimed from another engine (no
browser oracle exists in this sandbox — correctness is proven with
hand-computed, spec-derived expected geometries, each cited in its
test comment).

## 1. Results

| Check | Result |
|---|---|
| `cargo test` (workspace, default) | **376 passed, 0 failed** (baseline 322 + 54 new) |
| `cargo test --no-default-features -p veyra-engine-api -p veyra-layout` | **131 passed, 0 failed** |
| `cargo test --features real-text -p veyra-paint` | **40 passed, 0 failed** |
| `cargo build` | **0 warnings** |
| `veyra layout-fuzz --iterations 2000` (release) | **0 panics**, slowest 21,081 µs (#1509) |
| Regression fuzz (release, 100 iter each) | js-fuzz 0 panics (200 iters, slowest 35,512 µs #57), composite-fuzz 0 panics (slowest 100,956 µs #13), resource-fuzz 0 panics (200 iters, slowest 7,490 µs #41), image-fuzz 0 panics (200 iters, slowest 136 µs #0), net-fuzz 0 panics (slowest 2,579 µs #94) |
| `veyra layout` smoke (flex nav + grid hero) | Geometry dump matches hand-computed expectations exactly; composite PNG decoded independently, 7/7 pixel checks match |
| `veyra bench` layout section (release, median of 7) | See §5 — note the honest slowdown vs M3 |

New tests (54): 28 grid (`crates/veyra-layout/src/grid.rs`),
22 flex (`crates/veyra-layout/src/layout.rs`, incl. the two
§9.4 regression tests below), 3 engine integration
(`crates/veyra-engine-api/tests/layout.rs`: grid hero, flex nav,
JS `className` block → grid re-layout through the dirty chain),
1 style (`grid_properties_m9`: `flex-flow` + `grid-column`/`row`
expansion, track-list validation).

## 2. Flexbox gaps closed (M9 plan Part A)

| Gap (M3) | Fix | Spec | Tests |
|---|---|---|---|
| One-pass flexible lengths | Iterative freezing: distribute, freeze the smallest-violation item at its clamp, redistribute until all frozen (§9.7 steps 5/6, factor-sum < 1 distributes only that fraction) | Flexbox §9.7 | `m9_flex_freeze_max_width_mid_distribution`, `m9_flex_freeze_min_width_while_shrinking`, `m9_flex_zero_basis_item_with_grow`, `m9_flex_mixed_grow_shrink_with_clamps`, `m9_flex_two_freezes_in_one_line`, `m9_flex_grow_factor_sum_below_one` |
| `flex-flow` shorthand not parsed | Parsed + expanded in veyra-style (`flex-direction` + `flex-wrap` longhands); invalid drops the whole declaration | Flexbox §9.2 | `m9_flex_flex_flow_shorthand` + `grid_properties_m9` |
| Baseline "≈" (approximate) | Real first baselines via probe layouts (incl. the M3 probe-skip bug for definite-cross items, now fixed); synthesized baseline = bottom margin edge | Flexbox §9.4 step 9 | `m9_flex_baseline_alignment_real`, `m9_flex_baseline_no_text_item_synthesized`, `m9_flex_align_self_baseline_overrides` |
| `align-content: normal` → stretch (unverified) | Verified: `normal` behaves as `stretch` for single-line (line = container cross size, §9.4 step 12) and multi-line (free space distributed to lines) | Flexbox §9.4 | `m9_flex_align_content_normal_single_line`, `m9_flex_align_content_normal_multi_line_stretches` |
| Auto margins ignored | Auto margins absorb free space before `justify-content` (§9.2); written back into the child's box model | Flexbox §9.2 | `m9_flex_auto_margin_single`, `m9_flex_auto_margins_both_sides_center`, `m9_flex_auto_margin_beats_justify_content`, `m9_flex_auto_margin_column` |
| (fuzzer-found, not in the plan) Line cross size wrong for baseline lines | See §3 | Flexbox §9.4 step 8 | `m9_flex_baseline_line_cross_size`, `m9_flex_line_cross_is_outer_size` |

Also covered by the corpus: nested flex, `min-width: auto`
clamping on long unbreakable content, wrap + `align-content:
space-between`, negative `order`, differing `flex-shrink`
factors, column stretch to container width, line breaking on
hypothetical sizes. `flex-basis: content` is treated as `auto`
(max-content — the same value in this engine); `min-height:
auto` on column items is 0 (min-content height is not measured
in M9). Both are documented gaps, not silent equivalences.

## 3. Fuzzer-found bug: §9.4 line cross size (fixed in M9)

`layout-fuzz` seed `0x4c41594f20261106`, iterations 55 / 412 /
436 / 688 (4 cases, same root cause): `flex item overflows
container on cross axis: 51.2 > 38.4`. Minimal case
(`layout-fuzz-…-412.html`): a row flex container,
`align-items: baseline`, item A = 32px text (height 38.4,
baseline 25.6, descent 12.8), item B = two 16px lines (height
38.4, first baseline 12.8, descent 25.6). The old code set the
line cross size to the tallest item (38.4px); §9.4 requires a
baseline line to be **baseline + largest descent** =
25.6 + 25.6 = **51.2px**, so B (placed at y = 12.8) ended at
51.2 and overflowed the line and the container.

Fix (`crates/veyra-layout/src/flex.rs`, `hypo_*` helpers +
line-cross phase + placement loop):

- Line cross sizes are now **outer sizes** (margins + border/
  padding + content). The old code used content + margins only
  (and content alone for definite cross sizes) — wrong for any
  item with padding/border, in every alignment, not just
  baseline. Stretch content, `flex-end`, and `center` offsets
  were updated consistently (they subtract margins *and*
  border/padding from the line cross size now).
- A line with baseline-aligned items gets `max baseline offset
  + max descent`, computed from **hypothetical (pre-stretch)**
  sizes; other lines get the largest hypothetical outer cross
  size.
- The line baseline used in placement is the same hypothetical
  value the line cross size was computed from. The old code
  recomputed it from *stretched* sizes, so a stretched item's
  synthesized baseline (its stretched bottom edge) inflated the
  line baseline and misplaced baseline-aligned siblings.

No existing test broke from the outer-size change (all 374
pre-existing tests still pass — the old expectations never
covered a padded/bordered flex item's cross size). The 4 crash
repro files were removed after the fix; the same seed run now
passes all 2,000 iterations.

## 4. Grid coverage (M9 plan Part B)

Implemented (`crates/veyra-layout/src/grid.rs`, ~1,200 lines
incl. 28 tests):

- Explicit/implicit tracks: definite lengths, `%`, `auto`,
  `fr`, `minmax()`, `repeat(n)` and `repeat(auto-fill /
  auto-fit)` against a definite container size (auto-fit
  collapses empty tracks).
- Sizing pass: definite → content-sized `auto` (via
  `preferred_widths`) → `fr` distribution (minmax minima kept).
- Auto-placement **sparse** (§8.5) in `row` and `column` flow,
  explicit line numbers (incl. negatives), `span N`,
  `order`-modified document order; definite placement that
  collides moves to the next free line.
- Alignment: `justify-items`/`align-items` (default stretch),
  `justify-self`/`align-self`, `justify-content`/
  `align-content` (incl. stretch growing tracks), auto margins
  absorbing free space in the grid area.
- Container sizing (definite sizes tracks; auto shrink-to-fits /
  sizes from content) and `display: inline-grid` as an atomic
  inline box. `display: grid` no longer falls back to block.

Not implemented (honest gaps):

- `dense` is parsed but placement stays sparse (accepted, never
  claimed as dense packing — pinned by
  `grid_dense_parsed_but_placement_stays_sparse`).
- Subgrid; `grid-template-areas`; masonry.
- Spanning-item content is divided evenly across spanned tracks
  (not the full §7.2 maximisation dance) — pinned by a test.
- `fr` tracks size to `auto` when the container size is
  indefinite.
- `justify-self: baseline` is treated as `start` (only
  `align-self: baseline` shifts items).
- `min-height: auto` on grid items is 0 (min-content height is
  not measured in M9).
- Negative line numbers that fall before the first explicit line
  clamp to line 1 (no implicit tracks are created on the
  negative side).
- Table layout still falls back to block (unchanged from M3).

## 5. Benchmarks (release, median of 7, `veyra bench`)

| Bench | Input bytes | Median | Layout nodes |
|---|---|---|---|
| layout-100 | 1,103 | 1.39 ms | 114 |
| layout-1000 | 10,424 | 14.72 ms | 1,122 |
| layout-10000 | 104,264 | 143.87 ms | 11,202 |
| layout-deep (200 nested divs) | 6,262 | 3.59 ms | 203 |
| layout-wide (1,000 siblings) | 62,946 | 22.23 ms | 2,002 |
| layout-inline (5,000 words) | 43,977 | 4.27 ms | 4 |
| layout-block (article markup) | 67,014 | 91.77 ms | 7,202 |
| layout-flex100 (100 items, wrap) | 6,987 | 2.11 ms | 203 |
| layout-grid10x10 | 3,944 | 3.95 ms | 203 |
| layout-flex-in-grid | 1,991 | 1.81 ms | 84 |

**Honest slowdown vs M3:** every shared bench is ~1.3–1.5×
slower than the M3 numbers on the same inputs (e.g.
layout-1000 9.49 → 14.72 ms, layout-10000 105.81 → 143.87
ms, layout-block 69.18 → 91.77 ms). The medians are of 7 runs
each, and the gap is consistent across all seven shared
benches, so this is not run-to-run VM variance. Likely cause
(inference, not profiled): baseline probes clone a subtree and
run a probe layout per flex item (`clone_for_measure` in
`flex.rs`), plus the extra grid/flex passes in tree build.
M9 is a correctness milestone; the slowdown is recorded here
rather than hidden. Profiling and any fix belong to a later
performance pass.

**M11 update (2026-11-07):** the inference above was wrong
in its main clause, and the profile proved it. Probe counters
added in M11 (`veyra_layout::probe_stats`) show **0 probes
run on every block fixture** (layout-100/1000/10000/deep/
wide/inline/block) and on layout-flex100 — the baseline
probe cannot be the slowdown there. The real cost was
`ComputedStyle` cloning in the tree build (~16,100 clones
on layout-10000, one full clone round 58.08 ms); M11 fixed
it with `Rc<ComputedStyle>` sharing (tree build 231.49 →
15.03 ms in the profiler; layout-10000 bench 198.52 →
66.24 ms, layout-block 126.10 → 40.00 ms — now FASTER than
the M3 numbers, not slower). The M3-vs-M9 gap is also
partly VM noise (measured ~1.5× between runs on identical
code). The layout pass itself (49.28 ms of layout-10000)
is now the dominant cost; see `docs/PERFORMANCE_EVALUATION.md`
§§2.3, 3.4–3.6, §6 #1.

## 6. Invariant checker (what the fuzzer proves)

`crates/veyra-cli/src/layout_fuzz.rs` asserts, on every
iteration, properties that hold for *any* input: finite
geometry, non-negative content sizes, flex items never starting
before the container's content box on the main axis
(non-reverse) and on the cross axis for `flex-start` /
`stretch` / `normal` / `baseline`, and staying inside it when
they fit. Grid items are deliberately NOT containment-checked:
a track may be wider than the container and an item's automatic
minimum size may make it wider than its area (CSS Grid §10.5 +
§6.4) — fuzzing caught exactly this case and the engine was
right. Layout is also checked deterministic (same input →
same checksum).

## 7. What is still missing (after M9)

Table layout (block fallback, unchanged); RTL/bidi; scrolling
and scrollbars; `position: sticky` (still `relative`);
incremental reflow beyond the dirty-flag cache; margin
collapsing subset (no empty-block/self-collapsing); no
`overflow-wrap`, no CJK/emoji line-break rules; inline-box
padding/border not split across lines; `flex-basis: content`
≡ `auto`; `min-height: auto` on column flex items and on grid
items is 0; `dense`, subgrid, `grid-template-areas`; the §7.2
spanning-content approximation (§4).

## 8. Deviations from the M9 plan

1. **§9.4 line-cross fix (mine, §3).** Not in the plan's
   A1–A5 list — it was found by `layout-fuzz` during M9
   verification. It also fixed the latent outer-size omission
   (padding/border) in line cross sizes for *all* alignments,
   with the stretch/flex-end/center formulas updated
   consistently. No existing test broke; two regression tests
   were added.
2. **No old test expectation needed correction.** The plan
   allowed correcting a one-pass expectation with a spec
   derivation; none was needed — the iterative-freezing change
   kept all pre-existing tests green.
3. **Layout is ~1.3–1.5× slower than M3** on the shared benches
   (§5). The plan did not set a performance bar; the slowdown
   is recorded, not hidden.
4. No new dependencies were added in M9. No API contract
   changes beyond the plan (grid `PropertyId`s, `grid.rs`,
   `flex-flow` expansion — all as planned).
