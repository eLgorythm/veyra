# Veyra Milestone 11 — Implementation Plan (Performance Pass)

Status: DONE (2026-11-07). Verified baseline before M11:
`cargo test` **410/410 green** (M1–M10). Final verification:
`cargo test` **412/412** (410 + 2 M11 hash tests),
`--no-default-features` (engine-api, js, layout) 139/139,
`--features real-text` paint 40/40, `cargo build` 0 warnings,
layout-fuzz release 2,000 iters 0 panics, regression fuzz
js/resource/image/net/composite @100–300 0 panics,
`veyra bench` release median of 7 run 3× after the fixes.
All plan targets met: style-compute 190.53 → 19.52 ms
(9.76×), layout-1000 5.05 ms (≤ ~10), layout-10000 66.24 ms
(≤ ~120), layout-block 40.00 ms (≤ ~75). Full numbers:
`docs/PERFORMANCE_EVALUATION.md` §3.6; per-fix record §3.
**Do not rewrite M1–M10. Do not add features. Do not start shells.**
M11 is what El ordered (2026-11-07, "Gas, lanjut performance pass")
and what `docs/ROADMAP.md` + `docs/ENGINE_DECISIONS.md` §19 name
as the next step: two honestly recorded slowdowns are still open —
the M9 layout slowdown (~1.3–1.6× vs M3) and the M2 style-compute
cost (107.53 ms / 204 elements / 800 rules, no rule indexing).

Read first: `crates/veyra-style/src/cascade.rs` (whole file —
`collect_from_rules`, the per-element rule scan),
`crates/veyra-style/src/matching.rs` (`matches_selector_list`),
`crates/veyra-layout/src/flex.rs` (probe sites ~lines 826 and 915,
`clone_for_measure`, the line-284 comment on when a baseline probe
is needed), `crates/veyra-cli/src/bench.rs` (the bench fixtures —
**FROZEN, do not change them**; changing a fixture invalidates the
before/after comparison), `docs/BENCHMARKS.md` (the before numbers),
`docs/LAYOUT_HARDENING_EVALUATION.md` §5 (the M9 slowdown note),
`docs/CSS_EVALUATION.md` (the M2 style-compute baseline).

## Audit findings (verified 2026-11-07, do not re-assume)

- **Baseline: 410/410 green.** `cargo build` zero warnings.
- **Layout slowdown is real and measured (M9, my own runs):**
  layout-1000 9.49 ms (M3) → **11.94 ms**; layout-10000 105.81 ms
  → **172.61 ms**; layout-block 69.18 ms → **94.99 ms**.
  Finisher's M9 run agreed on direction (14.72 / 143.87 / 91.77 ms
  — VM variance across runs, same direction). Suspect (inference,
  NOT profiled — M11 must prove it): baseline probes clone a
  subtree and run a probe layout per flex item
  (`clone_for_measure` in flex.rs).
- **Style-compute cost is real and measured (M2 baseline):**
  **107.53 ms / 204 elements / 800 rules** (`bench_css("style-
  compute", …)` in bench.rs:404; BENCHMARKS.md:62). A later M6
  run showed 208.13 ms on the same fixture — VM variance, same
  order of magnitude. Code-level cause confirmed:
  `collect_from_rules` (cascade.rs:57) iterates **ALL rules for
  every element** (`for rule in rules` +
  `matches_selector_list`) — O(elements × rules), no indexing.
  Per matched declaration it also runs `expand_shorthand` +
  `PropertyId::from_name` + `validate_value` **per element**,
  i.e. the same rule's declarations are re-expanded and
  re-validated for every element they match.
- **Flex probe sites (code, flex.rs):** `clone_for_measure(child)`
  at ~line 826 (cross probe) and ~line 915 (baseline probe),
  each followed by a full probe layout of the cloned subtree.
  The line-284 comment says a baseline probe is needed for every
  item on a line "when any [item is baseline-aligned]" — verify
  whether the probes run unconditionally or only on baseline
  lines; the answer decides the fix.
- **Profiling tools:** no `flamegraph`/`criterion` in
  `~/.cargo/bin` (checked during audit). `perf` availability was
  not confirmed — the implementer checks `which perf` first.
  The minimum viable profiler is the existing bench harness
  (median of 7, release) plus `std::time::Instant` timing around
  phases inside `Engine` (style-compute vs layout vs paint).
  **No fix without a measurement proving it is the hotspot.**

## Part A — Profile first (mandatory, do this before any fix)

1. Re-run `veyra bench` (release, median 7) and record the
   pre-M11 table verbatim in `docs/PERFORMANCE_EVALUATION.md`
   §1 (layout section, style-compute, page-cold/warm, module
   section, composite section). These are the before numbers.
2. Add phase timing to the bench (temporary instrumentation is
   fine, but a permanent `--profile` or debug timing output in
   `Engine` is better — record the choice): for the layout and
   style-compute fixtures, split the total into style-compute /
   layout / paint / other. For the flex fixtures, count probe
   layouts per pass (a counter, not a guess): how many
   `clone_for_measure` calls and probe layouts run per
   `layout-flex100` and `layout-1000` bench, and how much time
   they take.
3. If `perf` is available, take one `perf record` profile of the
   layout-10000 bench and record the top 5 symbols by time.
   If it is not available, the Instant + counter data is the
   profile — say so, do not pretend a flamegraph exists.
4. Write the hotspot ranking into `PERFORMANCE_EVALUATION.md`
   §2 with numbers. **Parts B–D may only touch the top-ranked
   hotspots.** A hotspot that is not in the top 3 by measured
   time is out of scope for M11.

## Part B — Style computation (rule indexing + hoist repeated work)

- **Rule index (the main fix):** bucket rules by the key of the
  rightmost compound selector — id (`#x`), class (`.x`), tag
  (`div`), universal/other (fallback bucket). Per element, only
  the candidate buckets are tried (element's id, its classes,
  its tag, plus the universal bucket). Indexing is a **pre-
  filter only**: it must never change which declarations match,
  their specificity, or their order — the cascade logic after
  matching is untouched. `@media` / `@supports` rules keep
  their existing condition handling (index the inner rules with
  their condition attached; a rule whose condition does not
  apply is still skipped). Prove equivalence: dump the computed
  styles of every element of the bench fixture before and after
  (a test or a CLI dump that hashes the full computed-style
  tree) — the hash must be **identical**.
- **Hoist per-rule work to parse time:** shorthand expansion,
  `PropertyId::from_name`, and `validate_value` currently run
  per matched declaration per element. Move them to stylesheet
  parse time (expand + validate once per rule, cache the
  expanded declarations on the rule). The per-element path then
  only copies already-validated declarations. Prove equivalence
  with the same style-dump hash.
- **Selector matching cost:** if the profile shows
  `matches_selector_list` itself is hot even after indexing,
  optimize the hot path (e.g. fast reject on the rightmost
  compound before walking ancestors) — only with a measurement
  showing it matters, and only with the equivalence hash green.
- **Target (success bar, not a promise):** style-compute bench
  improves measurably — aim ≥3× on the 800-rule fixture
  (107.53 ms → ~35 ms or better) with an identical style hash.
  If the measured improvement is smaller, report the real
  number; do not tune the fixture to hit the target.

## Part C — Layout slowdown (flex probes first, then what the profile says)

- **Probe cost (suspect #1):** measure first (Part A §2).
  Fixes to evaluate, in order, each with a before/after bench:
  (a) **Skip probes that cannot change the result** — if the
  probe runs on non-baseline lines, gate it to lines that
  actually contain a baseline-aligned item (and, for the cross
  probe, to the cases where the hypothetical cross size is
  actually needed); (b) **Probe without cloning** — measure the
  live child with a scratch layout context instead of cloning
  the subtree (only if the layout code can do this without
  mutating the child — prove it with the geometry hash);
  (c) **Cache the probe per item per pass** — an item's
  hypothetical size does not change within one layout pass, so
  a probe done for line-cross must be reused in the placement
  phase instead of probed twice.
  Apply the fixes that the profile justifies; drop the ones it
  does not. Each fix must keep the geometry hash identical (see
  Verification).
- **Grid / other layout costs (suspect #2):** only if the
  profile ranks them in the top 3 — e.g. repeated track-sizing
  passes in `grid.rs`, or repeated subtree walks. Same rules:
  measure, fix, prove with the geometry hash.
- **Target (success bar, not a promise):** layout benches move
  back toward M3 — aim layout-1000 ≤ ~10 ms, layout-10000
  ≤ ~120 ms, layout-block ≤ ~75 ms. If the gap is inherent
  (the baseline probe is real work that M3 never did), report
  the honest residual gap and the reason — do not hide it by
  changing fixtures or dropping correctness.

## Part D — Other hot paths (only if the profile proves them)

- If the phase timing ranks paint/composite, page-cold/warm, or
  the module graph in the top 3, fix the top-ranked one the same
  way (measure → fix → prove with the relevant equivalence
  check). If none ranks in the top 3, Part D is empty — say so.
- **Explicitly out of scope:** parallel layout (no threads —
  the engine is synchronous, per ENGINE_DECISIONS), changing
  bench fixtures, changing test expectations, any new feature.

## Equivalence proofs (the correctness contract of M11)

M11 changes performance, never results. Prove it three ways:
1. **Style hash:** computed-style dump of the bench fixture
   (and of a flex+grid page) is byte-identical before/after.
   Implement as a test (hash the dump in the test, assert it
   equals the pre-M11 hash recorded in the test) — the hash is
   recorded from the pre-M11 code, not invented.
2. **Geometry hash:** `veyra layout` dump of the bench
   fixtures (layout-1000/10000/block/flex100/grid10x10 inputs)
   is byte-identical before/after. Same test pattern.
3. **Full test suite + fuzz:** `cargo test` all green (410 +
   new), layout-fuzz 2,000 iterations release 0 panics,
   js-fuzz 100, resource/image/net/composite fuzz 100 each.
   **No test expectation may be changed to accommodate a
   performance fix.** If a fix changes any geometry or computed
   style, the fix is wrong — revert it and record why.

## Benchmarks (real numbers only, same machine, median of 7, release)

- Before/after table in `docs/BENCHMARKS.md` (style-compute,
  layout-100/1000/10000/deep/wide/inline/block/flex100/grid10x10/
  flex-in-grid, page-cold/warm, module section, composite
  section) with the pre-M11 numbers from Part A §1 and the
  post-M11 numbers. Report the ratio per bench.
- Add a bench for the style-compute fixture at a second scale
  (e.g. 200 rules) only if it helps show the scaling — the
  800-rule fixture stays the primary comparison.

## Docs to update (in the same work)

- New `docs/PERFORMANCE_EVALUATION.md`: §1 before table, §2
  hotspot ranking with numbers, §3 what was changed and why
  (per fix, with its own before/after), §4 equivalence proofs
  (hashes), §5 residual gaps + what was deliberately NOT done
  (with the reason), §6 next performance targets.
- `docs/BENCHMARKS.md`: before/after table.
- `docs/ARCHITECTURE.md`: rule index design + probe caching
  (where they live, invariants).
- `docs/ROADMAP.md`: M11 done + name the next milestone
  (genuinely open: responsive layout, DevTools, shells if the
  environment allows, or the next performance target from §6).
- `docs/ENGINE_DECISIONS.md`: append §20 (indexing as
  pre-filter, probe policy, the no-parallel-layout stance
  re-affirmed).
- `docs/CSS_EVALUATION.md` / `docs/LAYOUT_EVALUATION.md`:
  update the performance notes (style-compute / layout
  slowdown) with the new numbers.
- `README.md`: M11 status line.

## Verification before reporting

`cargo build` (zero warnings), `cargo test` (all green, old 410 +
new), `cargo test --no-default-features -p veyra-engine-api
-p veyra-js -p veyra-layout` (still green),
`cargo test --features real-text -p veyra-paint` (still green),
`veyra layout-fuzz --iterations 2000` (**release**, 0 panics),
regression fuzz js/resource/image/net/composite @100,
`veyra bench` (release, median 7, full before/after table),
equivalence hashes green. Report ONLY measured numbers. If a
target was missed, say by how much and why — never claim it.
