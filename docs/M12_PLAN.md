# Veyra Milestone 12 — Implementation Plan (Layout-Pass Decomposition + Responsive Layout)

Status: **DONE (2026-11-07).** Verified baseline before M12:
`cargo test` **412/412 green** (M1–M11), `cargo build` zero warnings.
Final: `cargo test` **442/442 green** (412 + 30 new), `cargo build`
zero warnings, layout-fuzz 2,000 iterations 0 panics (release).
Fase A: per-phase timers, bench table unchanged within VM variance.
Fase B: `@media` evaluation + `Engine::resize` + `innerWidth`/
`innerHeight`. Fase C: resize bench + 3 sensor-proven optimizations
(pre-size, FxHash, grid probe skip) — media per-resize 7.56 →
4.56 ms (−40%), style-compute 19.57 → 17.36 ms (−11%),
grid10x10 1.73 → 0.96 ms (−46%). Evidence:
`docs/PERFORMANCE_EVALUATION.md` §§7–8,
`docs/RESPONSIVE_EVALUATION.md`, `docs/BENCHMARKS.md`.
**Do not rewrite M1–M11. Do not start shells. Do not add features
outside this plan.** M12 is what El ordered (2026-11-07): combine
the two open next steps — layout-pass decomposition (M11 §6 target
#1: the layout pass is now 77% of layout-10000) and responsive
layout (@media queries) — in one milestone, executed in a strict
disciplined order: **A) instrument first, B) inject the feature,
C) reflow-test + optimize only what the sensors prove slow.**
This is observability-driven development: the sensors from A are
the instrument that validates B and directs C.

Read first: `crates/veyra-layout/src/probe_stats.rs` (the M11
counter API — `ProbeStats`, `probe_stats()`, `reset_probe_stats()`,
`record_probe_clone` / `record_probe_layout`),
`crates/veyra-layout/src/layout.rs` + `flex.rs` + `grid.rs` +
`inline.rs` (the layout pass phases — know where block formatting,
line breaking, and margin collapsing live before instrumenting),
`crates/veyra-css/src/parser.rs:161` + `stylesheet.rs:65`
(`CssRule::Media { condition, rules }` — @media parsing already
exists), `crates/veyra-style/src/cascade.rs:52`
(`media_applies` — the M2 subset, see Audit),
`crates/veyra-engine-api/src/lib.rs` (~lines 225–260, 958–1000:
`layout(w, h)`, the dirty-flag hooks `mark_styles_dirty` /
`mark_layout_dirty` / `mark_paint_dirty` / `mark_compositor_dirty`,
the layout-tree cache rule), `docs/PERFORMANCE_EVALUATION.md`
§2/§6 (the 77% figure, the layout-pass decomposition target),
`docs/BENCHMARKS.md` (the M11 after-numbers — the Phase A
invariants), `crates/veyra-cli/src/bench.rs` (fixtures **FROZEN**).

## Audit findings (verified 2026-11-07, do not re-assume)

- **Baseline: 412/412 green.** `cargo build` zero warnings.
- **@media parsing already exists.** The CSS parser already
  produces `CssRule::Media { condition, rules }` (parser.rs:161)
  and the cascade walks into it. What does NOT exist is
  **evaluation of width/height conditions**: `media_applies`
  (cascade.rs:52) returns true only for empty / `all` /
  `screen` (case-insensitive, trimmed); any other condition is
  skipped. So Fase B is NOT "parse @media" — it is "evaluate
  media conditions against a Viewport + re-evaluate on resize".
  Do not re-implement the parser.
- **The Engine already takes a viewport, but styles are
  viewport-blind.** `layout(w, h)` sets
  `layout_engine.viewport` and the layout tree is cached and
  rebuilt only when the document, style version, viewport, or
  dirty flag changed. BUT style computation (`computed_styles`,
  lazy-compiled in M11) never sees the viewport, and a viewport
  change does not mark styles dirty — so today a resize changes
  geometry (percentages, wrapping) but can never change WHICH
  @media rules apply. That is the Fase B gap.
- **Invalidation hooks already exist** (`mark_styles_dirty`,
  `mark_layout_dirty`, `mark_paint_dirty`,
  `mark_compositor_dirty`). Fase B adds a proper resize path on
  top of them — it does not invent a second invalidation system.
- **probe_stats.rs is small**: `ProbeStats` + `probe_stats()`
  + `reset_probe_stats()` + probe clone/layout counters. Fase A
  extends it with per-phase counters; it does not replace it.
- **M11 after-numbers (the Phase A invariants):**
  style-compute ~19.52 ms, layout-1000 5.05 ms, layout-10000
  66.24 ms, layout-block 40.00 ms, layout-flex100 1.11 ms,
  layout-grid10x10 1.73 ms (median 7, release). My own M11
  verification run agreed within VM variance (style-compute
  27.94 ms, layout-1000 5.21 ms, layout-10000 66.92 ms,
  layout-block 39.93 ms). Phase A must reproduce numbers in
  this range; Phase B/C must not regress them beyond the bounds
  in §C.

## Fase A — Dekomposisi (pasang sensor dulu; JANGAN sentuh logika)

**Rule: no logic changes in Fase A. Only counters + timing.**
- Extend `probe_stats.rs` with per-phase counters + accumulated
  time (µs, via `Instant`) for the layout pass phases, at
  minimum: **block formatting** (block layout), **inline line
  breaking** (text/inline layout), **margin collapsing**,
  **flex**, **grid**, and **tree build** (already measured
  separately in M11 — keep it as its own counter so the pass
  share stays comparable). Counters are cumulative per
  `Engine::layout` call and reset by `reset_probe_stats()`.
  Expose them via `probe_stats()` (same API shape as M11) and
  add a `veyra bench --profile` (or a `probe` CLI subcommand —
  the implementer's choice, recorded in the docs) that prints
  the per-phase table for a bench fixture.
- **Invariant (the Fase A success bar):** the full bench table
  after Fase A is unchanged from the M11 after-numbers within
  normal VM variance (same order of magnitude per bench; any
  bench moving >10% vs the M11 table must be explained — a
  counter that costs 10% is a broken counter, not a result).
  Record the Fase A bench table in `PERFORMANCE_EVALUATION.md`
  (new §7) and in `BENCHMARKS.md`.
- **Deliverable:** a high-resolution metric — e.g. "inline
  line-breaking is X ms of the 66 ms layout-10000" — written
  into `PERFORMANCE_EVALUATION.md` §7 with the per-phase table
  for layout-1000/10000/block/flex100/grid10x10. No fix is
  allowed to be justified by a feeling; only by this table.

## Fase B — Injeksi fitur (responsive / media queries)

### B1. Media condition evaluation (veyra-css + veyra-style)
- Extend `media_applies` (or its replacement) to evaluate, in
  addition to the M2 subset: **`max-width` / `min-width` /
  `max-height` / `min-height`** (px values; `em`/`rem` inside
  media conditions are NOT in scope — record as a gap),
  **`orientation: portrait | landscape`**, and the combinators
  **`and`**, **`,` (or)**, **`not`**, **`only`** (media type
  `screen`/`all` still the only types that apply; `print` never
  applies in this engine — document it). Nested `@media`
  (a media rule inside a media rule) applies if BOTH conditions
  hold. Malformed conditions fail closed (the rule does not
  apply) and are recorded — never crash, never silently apply.
- Thread a **`Viewport { width: f32, height: f32 }`** (CSS px)
  into style computation: `StyleEngine` / `compute_map` take
  the viewport; `media_applies` takes it too. The compiled
  sheets + rule index from M11 must keep working: media
  evaluation happens at compile time per viewport (recompile
  when the viewport changes) OR at match time — the
  implementer chooses, but the choice must be recorded with
  its cost (recompile-per-resize vs match-time evaluation),
  and the style-hash equivalence test must stay green.
- **Out of scope for B1:** `resolution`, `hover`, `pointer`,
  `prefers-color-scheme`, `prefers-reduced-motion`, `em`/`rem`
  units in conditions, `@media` inside `@supports` and vice
  versa beyond what already parses, `aspect-ratio`. Each is a
  documented gap, not a silent omission.

### B2. Resize path (veyra-engine-api)
- Add **`Engine::resize(viewport_width, viewport_height)`**
  (or the equivalent the implementer proves fits — record it):
  sets the viewport, marks layout dirty (geometry always
  depends on viewport), and marks styles dirty **only if the
  active document has media-dependent rules** (track a flag:
  does any stylesheet contain a width/height/orientation
  condition? — if none, a resize must NOT pay for a style
  recompute; prove it with a bench: resize on a page without
  media rules costs ~a layout pass only). Downstream
  (paint/compositor) follows the existing dirty chain — no new
  invalidation system.
- `layout(w, h)` keeps its current contract (it is the same
  path `resize` feeds into); `paint()` / `composite()` must
  pick up the new layout without extra work from the caller.
  A resize to the SAME viewport is a no-op (no recompute —
  test it).
- **JS:** `window.innerWidth` / `innerHeight` (if the bindings
  already expose them — check; if not, exposing them is part
  of B2 and must be recorded) must reflect the current
  viewport after a resize. `resize`/`orientationchange` events
  are NOT in scope (no `load`/`DOMContentLoaded` event system
  exists yet — record as a gap).

### B3. Tests for B (all must pass)
- veyra-css: parse `@media screen and (max-width: 600px)`,
  `min-width`, `and` chains, `,` lists, `not`, `only`,
  `orientation`, nested media, malformed conditions.
- veyra-style: a rule inside `max-width: 600px` applies at
  500px and not at 700px; `min-width` the inverse; `and`
  requires both; `,` requires either; `not` inverts;
  `orientation` flips with the viewport; nested media needs
  both; a malformed condition never applies.
- veyra-engine-api: `resize` changes the applied styles AND
  the geometry (a page that is 2-column at 800px and 1-column
  at 400px — the classic responsive test, hand-computed
  geometry at both widths); resize without media rules does
  not recompute styles (prove with a counter or by asserting
  the style version is unchanged); resize to the same viewport
  is a no-op; paint after resize shows the new layout (pixel
  check on a composite PNG at two widths).
- No M1–M11 test may be weakened. The M11 style/geometry hash
  tests must stay green (their fixtures have no media rules,
  so their hashes must be **byte-identical** — a media feature
  that changes a hash on a media-free page is a bug).

## Fase C — Uji reflow & optimasi tepat sasaran

- **Reflow bench:** add a `resize` bench (release, median 7):
  navigate to a media-heavy page (a fixture with several
  `@media` breakpoints), then resize 800→400→800→1200 (or a
  sweep of widths) and measure per-resize cost + the per-phase
  table from Fase A. Record it in `BENCHMARKS.md` and
  `PERFORMANCE_EVALUATION.md` §8.
- **Optimize ONLY what the sensors prove slow.** For each
  optimization: cite the per-phase numbers before/after, keep
  the style/geometry hashes identical (the B3 hash tests +
  a resize-hash test: same viewport → same geometry, at every
  width in the sweep), and record the fix in
  `PERFORMANCE_EVALUATION.md` §8. If the sensors show no phase
  is worth optimizing (everything is already fast), Fase C is
  "no optimization justified" — say so with the numbers, do
  not invent work.
- **Regression bounds (the merge criteria):** after Fase C,
  the non-resize bench table must be within ~10% of the M11
  after-numbers (same VM variance band as M11's own runs);
  the resize bench must be reported honestly with its own
  numbers (no bound is promised in advance — the point of the
  sensors is to discover the cost, not to hit a pre-written
  number). If a bound is missed, report by how much and why.

## Verification before reporting

`cargo build` (zero warnings), `cargo test` (all green, old 412 +
new), `cargo test --no-default-features -p veyra-engine-api
-p veyra-js -p veyra-layout` (still green),
`cargo test --features real-text -p veyra-paint` (still green),
`veyra layout-fuzz --iterations 2000` (**release**, 0 panics),
regression fuzz js/resource/image/net/composite @100,
`veyra bench` (release, median 7 — full table incl. the resize
bench), Fase A bench table reproduced (unchanged within
variance), style/geometry hashes green (incl. the resize-hash
test). Report ONLY measured numbers.

## Docs to update (in the same work)

- `docs/PERFORMANCE_EVALUATION.md`: §7 (Fase A: per-phase
  table + the unchanged bench table), §8 (Fase C: reflow bench
  + per-optimization before/after + residual gaps).
- New `docs/RESPONSIVE_EVALUATION.md`: media condition
  coverage table (what is evaluated, what is not), resize-path
  design, dirty-flag rules, test/bench numbers, known gaps.
- `docs/BENCHMARKS.md`: Fase A table + resize bench.
- `docs/ARCHITECTURE.md`: Viewport threading + resize path +
  per-phase counters.
- `docs/ROADMAP.md`: M12 done + name the next milestone
  (genuinely open: DevTools Phase 6, shells if the environment
  allows, or the next performance target from §8).
- `docs/ENGINE_DECISIONS.md`: append §21 (media evaluation
  design, resize dirty rules, the observability-first order).
- `docs/COMPATIBILITY.md`: media queries row (exact coverage).
- `docs/CSS_EVALUATION.md`: update the @media row.
- `README.md`: M12 status line.
