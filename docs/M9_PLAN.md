# Veyra Milestone 9 — Implementation Plan (Layout Hardening: Flexbox + Grid)

Status: in progress (2026-11-07). Verified baseline before M9:
`cargo test` **322/322 green** (M1–M8), `cargo build` zero warnings.
**Do not rewrite M1–M8. Do not start shells. Do not implement table
layout, RTL/bidi, scrolling, or `position: sticky`.**
M9 is what El ordered (2026-11-07, "Gas, lanjut hardening layout
flexbox/grid") and what `docs/ROADMAP.md` names as the next engine
step ("Flexbox/grid hardening"). The reason is concrete: since M8,
real pages with subresources actually render — and every modern page
lays out with flexbox or grid, so the layout holes are now the
visible bottleneck.

Read first: `crates/veyra-layout/src/flex.rs` (the whole file —
583 lines, the M3 foundation), `crates/veyra-layout/src/layout.rs`
(dispatch at 372, `layout_node` at 170),
`crates/veyra-layout/src/build.rs` (display mapping 30–39,
anonymous-box rules 145–186),
`crates/veyra-layout/src/lengths.rs` (`preferred_widths`,
`resolve_length`),
`crates/veyra-style/src/properties.rs` (shorthand expansion, esp.
`flex` 269 and `gap` 494–506; validation 653, 734–735),
`docs/LAYOUT_EVALUATION.md` §2 (coverage table) and §4 (the four
real bugs M3 verification found — read them so the same classes do
not recur), `docs/COMPATIBILITY.md` rows Flexbox (Partial) and Grid
(Not implemented).

## Audit findings (verified 2026-11-07, do not re-assume)

- **Flexbox EXISTS (M3 foundation, not a stub):** row/column (+
  reverse), wrap/wrap-reverse, order, flex-grow/shrink/basis,
  min/max clamping, justify-content, align-items (incl. stretch
  and baseline≈), align-self, align-content, gap. 583 lines in
  `flex.rs`, unit-tested.
- **Flexbox known gaps (all documented in `flex.rs:1–8` and
  COMPATIBILITY):** (1) flexible lengths resolved in **one pass,
  no iterative freezing** (CSS Flexbox §9.7); (2) **`flex-flow`
  shorthand not parsed**; (3) `align-content: normal` treated as
  stretch; (4) baseline alignment is **approximate** ("baseline≈").
- **Grid does NOT exist:** `display: grid` falls back to block and
  `inline-grid` to `InlineBlock` (`build.rs:34–39`). There are NO
  grid `PropertyId`s in veyra-style (no `grid-template-columns`,
  no `grid-auto-flow`, no `grid-column/row`). `gap`/`row-gap`/
  `column-gap` exist and are shared with flex.
- **Dispatch:** `layout.rs:372` calls `layout_flex` for
  `Display::Flex | Display::InlineFlex`. Grid needs a new dispatch
  branch and a new `Display::Grid` path in `build.rs`.
- **Own implementation, no Taffy:** M3 evaluated Taffy and did NOT
  use it (`ENGINE_DECISIONS.md` §3). That decision stands for
  grid too — write `grid.rs` by hand. Do not add Taffy.
- **No browser oracle is available in this sandbox** (and using
  Chromium/WebKit as a test oracle would still need a browser
  binary that is not installed). Correctness is proven with
  **hand-computed, spec-derived expected geometries** (CSS Flexbox
  §9 and CSS Grid §7–§8 worked examples, computed by hand and
  written into the tests) plus invariant fuzzing — never by
  comparing against an unverified claim. Every test expectation
  must be derivable from the spec section cited in its comment.

## Part A — Flexbox hardening (fix the documented gaps, prove them)

### A1. Iterative freezing — CSS Flexbox §9.7 "Resolve the Flexible Lengths"
Replace the one-pass distribution in `flex.rs` with the spec
algorithm: (a) compute hypothetical main sizes; (b) distribute
free space by grow/shrink factors; (c) **freeze** items that hit
their min/max (or zero) and redistribute the remaining space
among the unfrozen; repeat until no more freezing or all frozen.
Cases the one-pass version gets wrong (each gets a hand-computed
test): an item hitting `max-width` mid-distribution while a
sibling still has grow left; an item hitting `min-width` while
shrinking; a zero-basis item with grow; mixed grow/shrink with
clamps on both sides. The test comments cite §9.7 step numbers.
Keep the existing public behavior for all currently-passing
tests — do not weaken them; if a current test encoded the
one-pass result, it was wrong and must be corrected with the
spec derivation written in its comment (record it as a deviation).

### A2. `flex-flow` shorthand
Parse + expand `flex-flow: <flex-direction> || <flex-wrap>` in
veyra-style (follow the `gap`/`flex` shorthand pattern in
`properties.rs`: expansion before validation, `flex-direction`
and `flex-wrap` longhands). Invalid combinations are dropped
per CSS error handling (the whole declaration is dropped, not
half-applied). Test: `flex-flow: column wrap`, `flex-flow:
wrap`, `flex-flow: row-reverse nowrap`, invalid `flex-flow:
banana`.

### A3. Baseline alignment, for real
Replace "baseline≈" with a real first-baseline: for a flex item,
its baseline is the baseline of its first in-flow line box (text
via the measurer's baseline — check what `TextMeasurer` exposes;
if it exposes no baseline, derive it from font metrics the
layout already uses and document the derivation) or, for an item
whose first child is a block with text, that block's first
baseline; items with no text baseline fall back to the
synthesized baseline (bottom margin edge) per spec §9.4.
`align-items: baseline` and `align-self: baseline` must align
items of different font sizes on one line. Hand-computed test:
two items, 16px and 32px text, `align-items: baseline` — their
text baselines share one y. Document what is still approximate.

### A4. Auto margins in flex (CSS Flexbox §9.7, "Resolve the
Flexible Lengths" is not the place — auto margins absorb free
space BEFORE `justify-content`, §9.2/§9.7 note)
If any item on a line has an auto margin on the main axis, free
space is distributed to auto margins (equally among them) and
`justify-content` is ignored for that line. Current behavior:
check what `flex.rs` does today (likely ignores auto margins) —
fix it and add hand-computed tests (single auto margin pushes
an item right; two auto margins centre it; auto margin +
`justify-content: center` → margin wins).

### A5. `align-content: normal`
Per spec, `align-content: normal` behaves as `stretch` in a flex
container — verify the current "treated as stretch" is actually
correct in all cases (single-line vs multi-line) and either
confirm it with a test or fix the difference. Do not leave it as
an unverified comment.

### A6. Flex correctness corpus + invariant fuzz
- A `tests/flex.rs` corpus in veyra-layout (or the existing flex
  test module, extended): at least 20 hand-computed cases
  covering A1–A5 plus: nested flex (column inside row),
  `flex-basis: content` if the style layer supports it (check;
  if not, record as a gap, do not silently treat it as `auto`),
  `min-width: auto` clamping on items with long unbreakable
  content, wrap + `align-content: space-between`, `order` with
  negative values, `flex-shrink` with different factors.
- Invariant fuzz (`layout-fuzz`, extended): for random flex
  trees, assert — items stay inside the container's content box
  on the cross axis (when not overflowing by content), the sum
  of item main sizes + gaps ≤ container main size when no item
  is frozen at its max and free space ≥ 0, no NaN/infinite
  geometry, and layout is deterministic (same input → same
  output). **Release, 2,000 iterations, 0 panics.**

## Part B — Grid layout (new, own implementation)

New file `crates/veyra-layout/src/grid.rs` (plus dispatch in
`layout.rs` and display mapping in `build.rs`). Scope is the
CSS Grid core — NOT subgrid, NOT `grid-template-areas`, NOT
masonry, NOT table layout.

### B1. Properties (veyra-style — new `PropertyId`s + validation)
- `grid-template-columns`, `grid-template-rows`: track lists of
  `<length> | <percentage> | fr | auto | minmax(min, max) |
  repeat()` (see B2).
- `grid-auto-columns`, `grid-auto-rows`: single track sizes (used
  for implicit tracks).
- `grid-auto-flow`: `row | column | row dense | column dense` —
  **`dense` is parsed but NOT executed in M9** (auto-placement
  stays sparse; a `dense` value is accepted and recorded, and
  placement behaves as sparse — document this honestly, do not
  claim dense packing).
- `grid-column`, `grid-row`: shorthands expanding to
  `grid-column-start/end`, `grid-row-start/end` (values: line
  numbers incl. negatives, `span N`, `auto`).
- Reuse existing: `gap`/`row-gap`/`column-gap`,
  `justify-items`/`align-items`, `justify-content`/
  `align-content`, `justify-self`/`align-self` (add
  `justify-items`/`justify-self` `PropertyId`s if missing —
  check; `AlignItems`/`AlignContent`/`JustifyContent` already
  exist).
- Validation: track lists reject unknown keywords; `fr` only
  valid inside track lists (a bare `width: 1fr` is invalid and
  dropped by normal validation).

### B2. Track sizing (CSS Grid §7.2 — the algorithm, simplified honestly)
- `repeat(n, ...)` with a fixed count; `repeat(auto-fill, ...)`
  and `repeat(auto-fit, ...)` resolved against the definite
  container size (auto-fit collapses empty tracks — implement
  it; if it proves too invasive, record the deviation and treat
  auto-fit as auto-fill, never silently).
- `minmax(min, max)` with min ∈ {length, %, auto} and max ∈
  {length, %, fr, auto}.
- Sizing pass: (1) resolve definite lengths/%; (2) size `auto`
  tracks from item content (max-content via `preferred_widths`);
  (3) distribute remaining space to `fr` tracks proportionally
  (fr tracks with a `minmax` minimum keep at least the minimum);
  (4) clamp by min/max. **One documented simplification:** the
  full §7.2 maximisation/minimisation dance for content-sized
  tracks spanning multiple tracks is NOT implemented — a spanning
  item's content contributes to its tracks by even division (the
  spec's §7.2 step for spanning items is approximated; document
  it as such with a test that pins the approximation).
- Implicit tracks: created by auto-placement or explicit
  placement beyond the explicit grid, sized from
  `grid-auto-columns/rows` (default `auto`).

### B3. Placement (CSS Grid §8.5 auto-placement, sparse)
- Explicit placement: `grid-column: <start> / <end>` with line
  numbers (negative = from the end), `span N`, `auto`.
- Auto-placement: cursor algorithm in `row` flow (default) and
  `column` flow; items placed in `order`-modified document order
  (grid items respect `order` like flex items — check the
  anonymous-box builder already sorts by order or add it);
  sparse only (see B1).
- Definite placement that collides with an occupied cell moves
  to the next free line in the flow direction (spec §8.5).
- `display: contents` on a grid item's child is NOT in M9.

### B4. Alignment in grid
- `justify-items`/`align-items` (default `stretch` — items
  stretch to their area unless they have definite size/auto
  margins), `justify-self`/`align-self` per item,
  `justify-content`/`align-content` distributing free space of
  the whole grid (start/center/end/space-between/space-around/
  space-evenly/stretch for content — `stretch` for grid content
  grows tracks; implement start/center/end/space-between/
  space-around/space-evenly, and `stretch` if it falls out of
  the sizing pass, else document).
- Auto margins on grid items absorb free space like in flex
  (same rule, test it once for grid).

### B5. Container sizing + inline-grid
- A grid container with definite size sizes tracks to it; with
  auto size it shrink-to-fits / sizes from content (max of track
  contents + gaps), following the same indefinite-size path the
  block/flex containers use (check `layout.rs` for how flex
  handles indefinite main size and mirror it — do not invent a
  third sizing path).
- `display: inline-grid` becomes an inline-level grid (atomic
  inline box, like `InlineFlex` in `build.rs:71–76`); `display:
  grid` is block-level. Remove the block fallback for grid in
  `build.rs:34–39` (grid only — table/list-item keep the
  documented fallback).

### B6. Grid correctness corpus + tests
- `tests/grid.rs` (or the grid test module): at least 20
  hand-computed cases: 2-column `1fr 1fr`, `repeat(3, 1fr)`,
  fixed + fr mix, `minmax(100px, 1fr)`, explicit span
  (`grid-column: 1 / 3`), negative lines, auto-placement order
  with a spanning item, implicit rows from `grid-auto-rows`,
  gap in both axes, `justify-content: center` on the grid,
  `align-self: end`, nested grid inside flex item and flex
  inside grid item, `auto` track sized by content, `repeat(
  auto-fill, minmax(100px, 1fr))` on a 450px container.
- Each expectation hand-computed with the spec section cited in
  its comment.

## Part C — Integration, fuzz, bench, CLI

- **Engine:** no new Engine API is required — grid/flex flow
  through the existing `layout()` path. Add engine integration
  tests (`tests/layout.rs`, extended): a page with a grid hero
  layout + a flex nav renders with the expected geometry via
  `Engine::layout_tree()` (or the existing accessor — check it),
  and a JS-mutated `display` change (block → grid via
  `className`) re-layouts correctly through the dirty chain.
- **Fuzz:** `layout-fuzz` extended with grid trees (random
  templates, placements, gaps) + flex invariant checks (A6):
  **release, 2,000 iterations, 0 panics.** Re-run `js-fuzz` 100,
  `composite-fuzz` 100, `resource-fuzz` 100 as regression.
- **Benches:** extend `veyra bench` with a layout section
  (release, median of 7): flex-heavy page (100 items, wrap),
  grid-heavy page (10×10 tracks), nested flex-in-grid page.
  Real numbers only.
- **CLI:** `veyra layout` unchanged (it already dumps geometry —
  grid geometry must appear correctly there; verify with a
  hand-written grid page).

## Docs to update (in the same work)

- New `docs/LAYOUT_HARDENING_EVALUATION.md`: flex gaps closed
  (A1–A5, each with the spec section + test count), grid coverage
  table (what is implemented, what is approximated, what is
  missing), corpus numbers, fuzz/bench numbers, known gaps
  (dense, subgrid, areas, table, the spanning-content
  approximation in B2).
- `docs/LAYOUT_EVALUATION.md`: update §2 (flex rows → hardened,
  grid row → implemented with the scope note), §gaps (remove the
  closed items, keep the rest).
- `docs/COMPATIBILITY.md`: Flexbox → Partial (hardened, list the
  remaining gaps); Grid → Partial (core implemented, list the
  missing pieces exactly).
- `docs/ENGINE_DECISIONS.md`: append §18 (grid own-implementation
  decision, Taffy stays out; the spanning-content approximation;
  dense accepted-but-sparse).
- `docs/ROADMAP.md`: M9 checked with date + numbers; name the
  next milestone (the implementer's recommendation in the
  evaluation doc — the M8 recommendation was this milestone, so
  the next one is genuinely open: modules, responsive layout,
  DevTools, or shells if the environment allows).
- `docs/BENCHMARKS.md`: layout bench numbers (real only).
- `README.md`: M9 status line.

## Verification before reporting

`cargo build` (zero warnings), `cargo test` (all green, old 322 +
new), `cargo test --no-default-features -p veyra-engine-api
-p veyra-layout` (layout tests green without default features),
`cargo test --features real-text -p veyra-paint` (still green),
`veyra layout-fuzz --iterations 2000` (**release**),
`veyra bench` (release, layout section), `veyra layout` smoke on
a hand-written page (flex nav + grid hero — verify the geometry
dump matches the hand-computed expectations), and a pixel check:
composite a grid page and decode the PNG independently (grid
areas in their expected positions, no overlap). Report ONLY
measured numbers. If something is not implemented, say so in the
docs and the final message — never claim it.
