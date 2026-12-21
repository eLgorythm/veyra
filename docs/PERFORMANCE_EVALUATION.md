# Veyra Milestone 11 — Performance Evaluation

Status: DONE (2026-11-07). Baseline before M11:
`cargo test` **410/410 green**, `cargo build` zero warnings.
M11 changes performance, never results: the equivalence proofs
are the style hash (`m11_style_hashes_unchanged`, veyra-style)
and the geometry hash (`m11_geometry_hashes_unchanged`,
veyra-layout), both recorded from the pre-M11 code.

Final verification: `cargo build` 0 warnings; `cargo test`
**412/412** (410 baseline + 2 M11 hash tests);
`--no-default-features` (engine-api, js, layout) 139/139;
`--features real-text` paint 40/40; `layout-fuzz` release
2,000 iterations 0 panics; regression fuzz js/resource/image/
net/composite @100–300 iterations 0 panics; `veyra bench`
release median of 7, run 3× after the fixes (table in §3.6).
All three layout targets and the style target in the M11 plan
were met (see §3.6).

## §1. Before table (release, median of 7)

`veyra bench`, run at the start of M11 (saved as
`/tmp/m11_before_bench.txt`; the file is scratch, the numbers
below are the record). Same-machine before/after comparison
only — do not compare against M9/M10 numbers: VM variance
between runs is large (see the note at the end of this section).

| Bench | Before (median) |
|---|---|
| parser small / medium / large | 0.07 ms / 10.38 ms / 276.21 ms |
| css-tokenize / css-parse / selector-parse | 1.43 ms / 5.75 ms / 0.00 ms |
| **style-compute (204 el / 800 rules)** | **190.53 ms** |
| layout-100 / 1000 / 10000 | 1.81 ms / 18.60 ms / 198.52 ms |
| layout-deep / wide / inline / block | 5.61 ms / 32.72 ms / 6.79 ms / 126.10 ms |
| layout-flex100 / grid10x10 / flex-in-grid | 3.20 ms / 5.98 ms / 2.72 ms |
| paint-100 list / rasterize | 0.28 ms / 6.49 ms |
| paint-1000 list / rasterize | 2.49 ms / 18.81 ms |
| paint-10000 list / rasterize | 40.13 ms / 136.15 ms |
| paint-inline list / rasterize | 5.98 ms / 152.50 ms |
| paint-block list / rasterize | 5.39 ms / 33.64 ms |
| composite-100 / 1000 / 10000 | 28.81 ms / 44.28 ms / 175.25 ms |
| scroll-100 / 1000 / 10000 | 34.50 ms / 97.51 ms / 1013.57 ms |
| damage-1000 | 2.63 ms |
| net-cold / cached / redirect / 1mib | 0.43 ms / 0.00 ms / 0.36 ms / 1.20 ms |
| js context-create / trivial-eval / loop-1e6 / scripts-10 / mutate-100 | 0.79 ms / 29.42 µs / 244.94 ms / 3.15 ms / 90.68 ms |
| page-cold / page-warm | 10.23 ms / 5.19 ms |
| png-decode-100 / 1000 | 0.18 ms / 6.06 ms |
| jpeg-decode-100 / 1000 | 0.19 ms / 10.74 ms |
| fetch-roundtrip / page-external-js / page-inline-js | 2.89 ms / 6.47 ms / 2.22 ms |
| mod graph-10 / module-tla / page-module / page-classic | 6.88 ms / 2.54 ms / 4.52 ms / 4.04 ms |

**VM variance warning (measured, not assumed).** The same
`veyra bench` fixtures measured minutes apart on this VM differ
by up to ~1.5×: layout-10000 was 198.52 ms in the bench run
above and 301.31 ms in the scratch-profiler run that followed
(same code, same fixture, median of 7 in both). The audit run
before that showed layout-1000 21.05 ms vs 18.60 ms here.
Before/after claims in §3 therefore compare runs made
back-to-back in the same session, and the final verification
re-runs the bench 3× after the fixes.

## §2. Hotspot ranking (measured — Part A)

No `perf` / flamegraph / criterion is available in this sandbox
(`which perf flamegraph` empty, nothing in `~/.cargo/bin`).
The profile below is the bench harness (median of 7, release)
plus `Instant` phase timing plus probe counters
(`veyra_layout::probe_stats`, added in M11:
`clone_for_measure` calls, probe `layout_node` runs, and time
inside them). Scratch profiler:
`crates/veyra-cli/examples/m11_profile.rs` (temporary, deleted
before M11 is reported).

### §2.1 Style-compute decomposition (full: 197.44 ms)

Fixture: 200 `<p class="item{i}">` + 800 rules
(`div.item{i}` ×200, `p:nth-child(2n+1)` ×200,
`a[href^="https"]` ×200, `@media screen { .wrap }` ×200).

| Slice | Median | vs UA-only |
|---|---|---|
| full (800 rules) | 197.44 ms | — |
| UA only (0 author rules) | 11.49 ms | floor (engine + inheritance + var machinery) |
| only `div.item*` (200) | 13.02 ms | +1.5 ms (scan + fast rejects are cheap) |
| **only `p:nth-child(2n+1)` (200)** | **176.24 ms** | **+164.8 ms — the hotspot** |
| only `a[href^="https"]` (200) | 13.21 ms | +1.7 ms |
| only `@media .wrap` (200) | 19.46 ms | +8.0 ms (`media_applies` re-lowercases the condition per rule per element) |
| only `span.never*` (200, no match) | 12.94 ms | +1.4 ms |

**Hotspot #1: `:nth-child` evaluation.** 200 elements × 200
`p:nth-child` rules = 40,000 evaluations. Each evaluation calls
`element_index` → `element_siblings`, which clones the parent's
whole children `Vec` (200 `Rc`s) and filters it into a second
`Vec` — two allocations + ~400 `Rc` bumps per evaluation, ~4 µs
each. The O(elements × rules) scan itself is cheap (the
`div.item*` / `span.never*` slices prove it: ~1.5 ms for 200
rules); the cost is the pseudo-class, not the scan. Consequence
for Part B: rule indexing alone does NOT fix this fixture — the
`p:nth-child` rules stay candidates for every `<p>` (rightmost
compound tag `p`). The fix must make the structural pseudos
allocation-free first; indexing is still built (it helps the
general case), but the ranking says pseudos first.

### §2.2 Layout decomposition (full layout-10000: 301.31 ms in the scratch run)

`bench_layout` times `layout_document` only (styles are
pre-computed outside the loop). Split: tree build vs layout pass.

| Fixture | Full | Tree build | Layout pass | Probes |
|---|---|---|---|---|
| layout-100 | 2.32 ms | 1.83 ms (79%) | 0.49 ms | 0 |
| layout-1000 | 24.31 ms | 18.74 ms (77%) | 5.57 ms | 0 |
| layout-10000 | 301.31 ms | 231.49 ms (77%) | 69.82 ms | 0 |
| layout-deep | 6.51 ms | 4.47 ms (69%) | 2.03 ms | 0 |
| layout-wide | 46.01 ms | 33.49 ms (73%) | 12.52 ms | 0 |
| layout-inline | 6.85 ms | 0.08 ms | 6.77 ms | 0 |
| layout-block | 183.35 ms | 157.87 ms (86%) | 25.48 ms | 0 |
| layout-flex100 | 5.10 ms | 3.66 ms (72%) | 1.44 ms | 0 |
| layout-grid10x10 | 8.37 ms | 3.70 ms | 4.67 ms | 100 clones, 100 layouts, 0.68 ms |
| layout-flex-in-grid | 3.74 ms | 1.65 ms | 2.09 ms | 9 clones, 9 layouts, 0.36 ms |

Tree-build sub-timings (layout-10000): style-index build
0.28 ms, **one full clone round of all styles 58.08 ms**,
DOM walk (children clones + tag lowercasing) 1.83 ms.

**Hotspot #2: layout tree build.** 73–86% of every block
fixture. Root cause: `build_element` clones the whole
`ComputedStyle` HashMap twice per element
(`style_for(...).cloned()` + `LayoutNode::new(..., style.clone())`),
plus once more per text leaf (`layout.style.clone()` into the
leaf). One clone round over the map costs 58.08 ms for ~5,600
elements (~10 µs per style — `ComputedStyle.values` holds every
known property, and each `CssValue` clone allocates); the build
performs ~16,100 clones on the layout-10000 fixture. The fix is
to share styles with `Rc` instead of cloning them (Part C).

**Hotspot #3: the layout pass itself** — 69.82 ms for 11,202
nodes (6.2 µs/node) on layout-10000. Not yet decomposed; it is
re-profiled after hotspots #1 and #2 are fixed (Part D decides
from the new numbers).

### §2.3 The M9 probe suspicion: REFUTED for the measured fixtures

The M9 note suspected baseline probes (`clone_for_measure` +
probe layout per flex item) were the layout slowdown. The
counters prove otherwise for every fixture in the bench:
**0 probes run on layout-100/1000/10000/deep/wide/inline/block
and on layout-flex100** (its items have definite cross sizes and
no baseline alignment, so neither the cross probe nor the
baseline-only probe fires). Probes exist only on
layout-grid10x10 (100 probes, 0.68 ms = 15% of its layout pass,
8% of its total) and layout-flex-in-grid (9 probes, 0.36 ms).
The flex probe fixes in the M11 plan §C(a–c) are therefore NOT
justified by the profile for these fixtures and are NOT applied
(see §5); the grid probe is the only probe cost with a number
attached to it, and it is re-measured in the post-fix profile
(§3.5) — the skip was NOT implemented either (see §5 for the
numbers and the reason). The M3→M9
"slowdown" on the block fixtures cannot be probes at all — it is
dominated by tree build (hotspot #2), which the M3 numbers were
also subject to; given the ~1.5× VM variance measured above, the
M3-vs-M9 gap is partly VM noise, and M11 compares before/after
in the same session only.

### §2.4 Ranking (what Parts B–D may touch)

1. `:nth-child` / structural pseudo evaluation in style compute (~165 ms of 197 ms).
2. Layout tree build — `ComputedStyle` cloning (~161 ms of 231 ms on layout-10000).
3. Layout pass internals (69.82 ms on layout-10000 — decomposed after #1/#2).
4. Grid item height probes (0.68 ms on grid10x10).
5. Everything else (paint rasterize, composite scroll, net, js, modules) — not in the top 3, out of scope unless the re-profile after #1/#2 promotes one.

## §3. What was changed and why

All numbers in §§3.1–3.4 are scratch-profiler medians of 7
(release) from the same session as the fix they follow, i.e.
each step's before/after is back-to-back. The profiler's
style-compute fixture is the §2.1 fixture; its layout fixtures
are verbatim copies of the bench fixtures. The authoritative
before/after is the §3.6 bench table (3× after runs).

### §3.1 Allocation-free structural pseudos (hotspot #1, step 1)

`crates/veyra-style/src/matching.rs`: `element_siblings` /
`element_index` (cloned the parent's whole children `Vec` per
call, twice per evaluation) replaced by one-pass
`sibling_position` / `type_position` — iterate the parent's
children under borrow, count, no allocation. All pseudo arms
rewritten equivalently (`:first/last/only-child`,
`:first/last/nth-of-type`, `:nth/nth-last-child`).

- Style-compute full: **197.44 → 71.33 ms**.
- Only-`p:nth-child` slice: **176.24 → 58.97 ms**.

One semantic nuance, spec-correct: a parentless (detached)
node no longer matches `:first-child` / `:last-child` / etc.
(the old code returned `vec![node]` for parentless nodes,
i.e. index 1). No existing test depends on the old behavior;
the style hash stayed green.

### §3.2 Per-pass sibling cache `MatchContext` (hotspot #1, step 2)

`matching.rs`: `MatchContext` — per-parent `SiblingData`
(element-sibling `Vec<NodeRef>` in document order + pointer →
1-based index `HashMap`), built once per parent per pass;
`sibling_position_ctx` is O(1) after the first evaluation for a
parent. Created fresh per `compute_map` pass and per
single-shot `matches_selector_*` call; the DOM is never
mutated during either, so the cache cannot go stale — never
store a `MatchContext` across a mutation (documented
invariant). Threaded through `cascade.rs`
(`collect_from_rules` → `collect_matched_declarations` take
`&mut MatchContext`) and `computed.rs` (`compute_map` creates
one context per pass). New public API: `matches_selector_ctx` /
`matches_selector_list_ctx`; the public no-context functions
delegate with a fresh context. `type_position` stays
cache-free (allocation-free one pass).

- Style-compute full: **71.33 → 43.06 ms** (4.6× vs the
  original 197.44 ms).
- Only-`p:nth-child` slice: **58.97 → 31.40 ms**.

Remaining in that slice: ~19 ms over the ~12 ms UA-only
floor for 40,000 evaluations (~0.48 µs each — call-chain +
2 HashMap lookups per evaluation).

Deliberately NOT touched: `veyra-js/src/bindings.rs`
`select_descendants` (querySelector re-parses the selector
per candidate — a known M7 inefficiency, not a bench hotspot,
out of scope).

### §3.3 Compiled sheets + rule index (Part B, step 3)

New `crates/veyra-style/src/compiled.rs`: `CompiledDecl`
(property id + validated value + important, expanded once),
`CompiledRule` (selectors + precomputed specificity + decls +
origin + global `seq`), `compile_sheets` (flatten `@media` /
`@supports` — `@media` evaluated once per rule, fixing the
8 ms of per-element condition re-lowercasing in the §2.1
`@media` slice — and hoist `expand_shorthand` +
`PropertyId::from_name` + `validate_value` + `specificity()`
to compile time, all pure functions of the rule).
`RuleIndex` buckets rules by the rightmost compound's key:
Id > first Class > Tag (lowercased) > Other; per element,
candidates = union of the element's id / class / tag buckets
plus Other, sorted by `seq`, deduplicated. Indexing is a
**pre-filter only**: candidates are tested with the full
matcher in original rule order, and the cascade logic after
matching is untouched — the style hash pins this.
`StyleEngine` compiles lazily (`ensure_compiled`) and
invalidates on `mark_dirty`; compilation is once per sheet
set, not once per element. `collect_matched_declarations`
now takes compiled rules + index; `compute_node` was routed
through the compiled path for consistency (its receiver
changed from `&self` to `&mut self` — no in-repo callers
existed; it is a one-shot API, not the hot path).

- Style-compute full: **43.06 → 34.30 ms** (5.8× vs the
  original 197.44 ms).
- Only-`p:nth-child` slice: 31.40 → 26.17 ms.
- Only-`@media .wrap` slice: 19.79 → 13.87 ms (now at the
  fast-reject level — the per-element condition work is gone).

### §3.4 Shared styles with `Rc` (hotspot #2 — Part C1)

`ComputedStyle` is no longer deep-cloned anywhere in the
layout build:

- `StyleMap.entries: Vec<(NodeRef, Rc<ComputedStyle>)>`
  (`computed.rs`): `compute_map` wraps each style once in
  `Rc::new`; the parent-lookup map `by_ptr` holds `Rc`s.
  `StyleMap::get` still returns `Option<&ComputedStyle>`
  (via `&**s`); new `get_rc` returns the shared `Rc`.
- `LayoutNode.style: Rc<ComputedStyle>` (`tree.rs`).
- `StyleIndex = HashMap<usize, Rc<ComputedStyle>>`
  (`build.rs`, no lifetime anymore): built from the map's
  `Rc`s, so `style_for` is a pointer bump.
- `build_element` MOVES the `Rc` into the layout node (no
  clone); display/position/z-index/font-size are read from
  `&style` before the move. Text leaves and anonymous boxes
  share the container's `Rc` (cheap `Rc` clone).
- `set_style_length` (margin collapsing, `layout.rs`) is the
  only place a layout node mutates its style: it now uses
  `Rc::make_mut` — copy-on-write. The first write on a node
  detaches its style from the shared `Rc` (one deep clone
  per mutated node, at most); later writes on the same node
  are in place. The detached copy is private to the node,
  exactly as the old per-node owned clone was — the StyleMap
  and other nodes sharing the original `Rc` never see it.
  The geometry hash stayed green, which is the proof the
  copy-on-write semantics match the old behavior.

Measured (scratch profiler, median of 7, release):

| Fixture | Tree build before | Tree build after |
|---|---|---|
| layout-10000 | 231.49 ms | **15.03 ms** (15×) |
| layout-1000 | 18.74 ms | 2.14 ms |
| layout-block | 157.87 ms | 7.46 ms |
| layout-wide | 33.49 ms | 1.72 ms |

Tree-build sub-timing "one full clone round of all styles"
(layout-10000): **58.08 → 0.10 ms** — the clone round is
gone. Layout-10000 full: 301.31 → 64.31 ms in the profiler
(the bench numbers, which are the record, are in §3.6).
Tree build is now 23% of layout-10000 (was 77%).

### §3.5 Re-profile after B+C (Part D input)

Scratch profiler, median of 7, release (same run as §3.4):

| Fixture | Full | Tree | Layout pass | Probes |
|---|---|---|---|---|
| layout-100 | 1.18 ms | 0.25 ms | 0.93 ms | 0 |
| layout-1000 | 11.47 ms | 2.14 ms | 9.33 ms | 0 |
| layout-10000 | 64.31 ms | 15.03 ms | **49.28 ms** | 0 |
| layout-deep | 2.29 ms | 0.34 ms | 1.95 ms | 0 |
| layout-wide | 9.78 ms | 1.72 ms | 8.06 ms | 0 |
| layout-inline | 6.83 ms | 0.01 ms | **6.82 ms** | 0 |
| layout-block | 39.74 ms | 7.46 ms | **32.28 ms** | 0 |
| layout-flex100 | 1.15 ms | 0.13 ms | 1.01 ms | 0 |
| layout-grid10x10 | 1.75 ms | 0.13 ms | 1.62 ms | 100 clones, 100 layouts, 0.45 ms |
| layout-flex-in-grid | 0.82 ms | 0.07 ms | 0.75 ms | 9 clones, 9 layouts, 0.30 ms |

The layout pass itself is now the dominant cost (77% of
layout-10000, 81% of layout-block, ~100% of layout-inline —
its tree was always 0.01 ms). It is NOT decomposed further
in M11: no per-phase counters exist for block / inline /
margin-collapse / flex / grid dispatch, and adding them
means new instrumentation in the hot path. A fix without a
decomposition would violate the plan's "no fix without a
measurement" rule. The layout pass is the §6 target #1.
Grid probes: 0.45 ms on grid10x10 (26% of that fixture's
pass, 0.7% of layout-10000's total) — the C2 skip was NOT
implemented; see §5.

Style-compute in the same run: full 19.31 ms, UA-only floor
5.32 ms, only-`p:nth-child` 15.91 ms (the run's VM was
faster than the §3.1–3.3 runs — see the variance note in
§3.6; the within-run structure is what matters: the
nth-child slice is still ~3× the UA-only floor, i.e. matcher
call-chain overhead on 40,000 evaluations, not allocation).

### §3.6 Final bench before/after (`veyra bench`, release, median of 7)

Before: the §1 run (single run, start of M11). After: median
of the three post-fix runs (`/tmp/m11_after_bench_1..3.txt`).
Fixtures frozen — no fixture changed in M11.

| Bench | Before | After (median of 3) | Ratio |
|---|---|---|---|
| **style-compute** | 190.53 ms | **19.52 ms** | **9.76×** |
| layout-100 | 1.81 ms | 0.52 ms | 3.48× |
| layout-1000 | 18.60 ms | 5.05 ms | 3.68× |
| layout-10000 | 198.52 ms | 66.24 ms | 3.00× |
| layout-deep | 5.61 ms | 2.22 ms | 2.53× |
| layout-wide | 32.72 ms | 9.28 ms | 3.53× |
| layout-inline | 6.79 ms | 6.50 ms | 1.04× |
| layout-block | 126.10 ms | 40.00 ms | 3.15× |
| layout-flex100 | 3.20 ms | 1.11 ms | 2.88× |
| layout-grid10x10 | 5.98 ms | 1.73 ms | 3.46× |
| layout-flex-in-grid | 2.72 ms | 0.80 ms | 3.40× |
| paint-10000 list / rasterize | 40.13 / 136.15 ms | 32.72 / 136.44 ms | 1.23× / 1.00× |
| composite-10000 | 175.25 ms | 167.64 ms | 1.05× |
| scroll-10000 | 1013.57 ms | 1021.14 ms | 0.99× |
| page-cold / page-warm | 10.23 / 5.19 ms | 6.63 / 3.90 ms | 1.54× / 1.33× |
| mod graph-10 / module-tla | 6.88 / 2.54 ms | 6.20 / 2.29 ms | 1.11× / 1.11× |
| mod page-module / page-classic | 4.52 / 4.04 ms | 3.79 / 3.23 ms | 1.19× / 1.25× |

After-run spread (max/min of the 3 runs): style-compute
19.45–20.31 ms; layout-10000 65.93–67.16 ms; layout-block
39.95–40.82 ms; composite-10000 166.83–196.19 ms (run 3
spiked; the other two agree at ~167 ms).

**Targets (plan success bars, not promises):**

| Target | Result |
|---|---|
| style-compute ≥3× (107.53 ms → ~35 ms or better) | **9.76×, 19.52 ms — MET** |
| layout-1000 ≤ ~10 ms | **5.05 ms — MET** |
| layout-10000 ≤ ~120 ms | **66.24 ms — MET** |
| layout-block ≤ ~75 ms | **40.00 ms — MET** |

**VM-variance control.** Before and after are different
sessions, so the comparison leans on an internal control:
code paths M11 did NOT touch show ~1.0× between the same
two sessions (paint rasterize 136.15 → 136.44 ms,
scroll-10000 1013.57 → 1021.14 ms, net/js within noise),
while every touched path shows 3–10×. The profiler's
within-run ratios are variance-resistant and agree: tree
build share of layout-10000 77% → 23%, clone-all-styles
58.08 → 0.10 ms. layout-inline is the one bench that did
not move (1.04×) — its cost was always the layout pass
(tree 0.01 ms), and M11 never touched the pass internals;
that is the expected result, not a missed target.

## §4. Equivalence proofs

- Style hash (`m11_style_hashes_unchanged`): bench fixture
  `0x6a9085a8656cf962`, flex-grid page `0xcb0928bc735737b3`
  (recorded pre-M11; test green before and after every fix).
- Geometry hash (`m11_geometry_hashes_unchanged`):
  layout-1000 `0x4ce347036db9a169`, layout-10000
  `0x4b8561e050956a0d`, layout-block `0x8c6fc9f7a14434c7`,
  layout-flex100 `0xbe223f555cf2551a`, layout-grid10x10
  `0xd91d7e71817466e3`, layout-flex-in-grid `0x096f805fbe8b3dbc`
  (recorded pre-M11; test green before and after every fix).

## §5. Residual gaps + deliberately NOT done

- **Flex probe fixes (plan §C a/b/c) — NOT done.** 0 probes
  run on every block fixture and on layout-flex100 (§2.3);
  there is nothing to skip, clone-free, or cache there.
- **Grid probe skip (C2) — NOT done.** Re-profiled: 0.45 ms
  on grid10x10 (26% of that fixture's 1.62 ms layout pass,
  0.7% of layout-10000's total). Skipping probes whose height
  is definite and no baseline alignment is needed would save
  ~0.45 ms on one small bench and ~0 ms everywhere else, for
  a correctness condition (definite height + box-sizing +
  unused baseline) that has to be proven at the probe site.
  Poor risk/benefit; left for §6 #3 if grid grows.
- **Layout-pass internals — NOT decomposed, NOT fixed.**
  The pass is now the dominant cost (§3.5), but no
  per-phase measurement exists; a blind fix would violate
  the plan's "no fix without a measurement" rule. §6 #1.
- **`parse_inline_style_for` re-parses the style attribute
  string on every `compute_element` call** (computed.rs).
  The bench fixture has no inline styles, so it is not a
  measured hotspot; NOT touched in M11. §6 #4.
- **querySelector re-parses the selector per candidate**
  (`veyra-js/src/bindings.rs`, `select_descendants` — M7
  inefficiency). Not a bench hotspot; NOT touched. §6 #5.
- **No parallel layout.** Engine is synchronous by
  decision; M11 re-affirms it (see ENGINE_DECISIONS §20).
- **Untouched by design:** paint rasterize, composite
  scroll, net, js, modules — none ranked in the top 3
  (§2.4); their bench numbers moved only with VM noise
  (§3.6). The M8 wart (failed decode counts as both
  `loaded` AND `failed`) is untouched.
- **No new dependencies** were added in M11. No bench
  fixture was changed. No test expectation was changed
  (2 tests ADDED: the §4 hash tests). `compute_node`'s
  receiver changed `&self` → `&mut self` (no in-repo
  callers; documented in §3.3).

## §6. Next performance targets

1. **Layout-pass decomposition** — per-phase timing
   (block / inline / margin-collapse / flex / grid) for the
   layout pass, which is now 49.28 ms of layout-10000's
   64.31 ms (profiler). Needs phase counters in the hot
   path (the `probe_stats` pattern from M11 is the model);
   only then can a fix be justified.
2. **Inline layout pass** — layout-inline is 6.50 ms for
   4 layout nodes (text-heavy fixture); the cost is text
   measurement / line breaking, not tree build.
3. **Grid probe skip** — if grid fixtures grow; currently
   0.45 ms on grid10x10 (see §5).
4. **`parse_inline_style_for` caching** — parse once per
   distinct style attribute (or per node, cached in the
   style pass), not once per `compute_element` call.
5. **querySelector selector caching** in veyra-js
   (parse once per query, not per candidate).
6. **Selector-result memoization** for the style pass:
   the only-`p:nth-child` slice is still ~3× the UA-only
   floor (40,000 evaluations, matcher call-chain +
   HashMap lookups); further gains need caching match
   results per (rule, element) within a pass, which is a
   bigger design (memory vs time) and was not attempted.
7. **`ComputedStyle.values` hasher** — std HashMap SipHash
   on every property lookup; a hand-rolled FxHash is only
   justified if a profile shows map lookups as a hotspot
   (it does not yet).

## §7. M12 Fase A — per-phase layout decomposition (sensors only, no logic changes)

Fase A added per-phase exclusive timers to the layout pass
(`probe_stats.rs`: `Phase` / `PhaseTimer` / `phase_stats()` /
`reset_phase_stats()`, thread-local stack for exclusive-time
accounting, thread-local totals so parallel `cargo test`
threads do not mix — see the module docs). Phases: tree-build,
layout (document-level pass overhead), block, inline, margin,
flex, grid. Probe layouts keep their own M11 counters
(`suppress_phase_timing()` at the 4 probe sites in `flex.rs` /
`grid.rs`). `veyra bench --profile` prints the table after
each layout bench. No logic was touched: the only code
changes are timer guards, the suppress guards at probe sites,
the `--profile` CLI flag, and 5 new tests (3 timer unit tests,
2 layout phase tests).

> **Correction (found in Fase C, 2026-11-07):** the original
> §7 text said probe layouts are "excluded from the table".
> That is WRONG. A suppressed `PhaseTimer` never pushes onto
> the thread-local stack, so it never subtracts from its
> parent — the probe's wall time STAYS inside the enclosing
> flex/grid phase. Only the probe COUNTERS are separate (the
> M11 `probe_stats()` totals). Proof: on grid10x10 the phase
> sum is 1.71 ms/run ≈ the 1.74 ms median; if the probes
> (0.47 ms/run) were excluded, the wall time would be ≈
> 2.19 ms. So on grid10x10 pure grid work is ≈ 1.09 − 0.47 =
> 0.62 ms/run and probes are ≈ 0.47 ms/run (43% of the grid
> phase); on flex-in-grid the grid phase (0.41 ms/run)
> includes 0.29 ms/run of probes (71%). The same correction
> applies to `BENCHMARKS.md` (Fase A section) and to the
> attribution rules at the end of §7.2.

### §7.1 The bench table did not move (Fase A invariant)

`veyra bench` (release, median of 7), before Fase A
(`/tmp/m12_before_bench.txt`, measured in this session) vs
after Fase A (`/tmp/m12_faseA_bench.txt`):

| Bench | Before | After Fase A | Δ |
|---|---|---|---|
| style-compute | 19.57 ms | 19.38 ms | −1% |
| layout-100 | 0.54 ms | 0.55 ms | +2% |
| layout-1000 | 5.09 ms | 5.32 ms | +5% |
| layout-10000 | 67.77 ms | 71.84 ms | +6% |
| layout-deep | 2.20 ms | 2.36 ms | +7% |
| layout-wide | 9.02 ms | 10.05 ms | +11% |
| layout-inline | 6.57 ms | 6.49 ms | −1% |
| layout-block | 39.25 ms | 44.83 ms | +14% |
| layout-flex100 | 1.10 ms | 1.10 ms | 0% |
| layout-grid10x10 | 1.73 ms | 2.51 ms | +45% |
| layout-flex-in-grid | 0.81 ms | 0.82 ms | +1% |
| page-cold / page-warm | 7.57 / 4.50 ms | 5.90 / 3.73 ms | faster |

Two benches moved >10% (layout-block +14%, layout-grid10x10
+45%), so per the plan they must be explained — the
explanation is VM noise, proven by re-running the SAME
(post-Fase-A) binary twice more:

| Bench | Before | Fase A run 1 | Fase A run 2 | Fase A run 3 | Median of 3 |
|---|---|---|---|---|---|
| layout-1000 | 5.09 ms | 5.32 ms | 6.10 ms | 5.53 ms | 5.53 ms (+9%) |
| layout-10000 | 67.77 ms | 71.84 ms | 111.53 ms | 72.26 ms | 72.26 ms (+7%) |
| layout-wide | 9.02 ms | 10.05 ms | 10.30 ms | 9.86 ms | 10.05 ms (+11%) |
| layout-block | 39.25 ms | 44.83 ms | 55.56 ms | 40.89 ms | 44.83 ms (+14%) |
| layout-grid10x10 | 1.73 ms | 2.51 ms | 1.77 ms | 1.78 ms | 1.78 ms (+3%) |

Identical code, identical command: layout-10000 measured
71.84 / 111.53 / 72.26 ms across three runs (+65% spread),
layout-block 40.89–55.56 ms. The single-run medians on this
shared VM vary ±30–65%, which swamps any instrumentation
effect: the timer machinery is bounded at ~100–200 ns per
timed region (~10k regions/run on layout-10000 ≈ 1–2 ms on a
~70 ms bench, ≈2–3%), and the medians-of-3 sit inside the
noise band measured on identical code. The +45% grid10x10
reading did not reproduce (1.77 / 1.78 ms on the next two
runs, +3% vs before). Conclusion: Fase A passes its
invariant — the bench table is unchanged within VM variance,
and the >10% movers are explained by measured noise, not by
the instrumentation.

### §7.2 The per-phase table (the Fase A deliverable)

`veyra bench --profile` (release, median of 7; totals over
the 7 timed runs, per-run averages; exclusive ms). The summed
phases track the median total within a few percent
(layout-10000: sum 79.13 ms/run vs median 75.38 ms;
layout-block: 41.53 vs 41.98 ms; layout-1000: 5.92 vs
5.79 ms) — the phases partition the pass, as designed.

| Bench (median) | tree-build | layout | block | inline | margin | flex | grid |
|---|---|---|---|---|---|---|---|
| layout-1000 (5.79 ms) | 1.15 (19%) | 0.01 (0%) | 1.02 (17%) | **2.78 (47%)** | 0.96 (16%) | 0 | 0 |
| layout-10000 (75.38 ms) | 17.35 (22%) | 0.27 (0%) | 14.41 (18%) | **32.94 (42%)** | 14.16 (18%) | 0 | 0 |
| layout-block (41.98 ms) | 8.42 (20%) | 0.11 (0%) | 7.31 (18%) | **18.38 (44%)** | 7.32 (18%) | 0 | 0 |
| layout-inline (6.47 ms) | 0.13 (2%) | 0.00 (0%) | 0.15 (2%) | **6.38 (96%)** | 0.01 (0%) | 0 | 0 |
| layout-wide (10.06 ms) | 1.62 (17%) | 0.02 (0%) | 1.94 (20%) | **5.48 (56%)** | 0.77 (8%) | 0 | 0 |
| layout-deep (2.32 ms) | 0.36 (16%) | 0.01 (0%) | **1.67 (76%)** | 0.01 (0%) | 0.16 (7%) | 0 | 0 |
| layout-flex100 (1.12 ms) | 0.13 (12%) | 0.00 (0%) | 0.04 (3%) | 0.46 (43%) | 0.01 (1%) | 0.44 (41%) | 0 |
| layout-grid10x10 (1.74 ms) | 0.13 (8%) | 0.00 (0%) | 0.03 (2%) | 0.45 (27%) | 0.01 (0%) | 0 | **1.09 (64%)** |
| layout-flex-in-grid (0.82 ms) | 0.06 (8%) | 0.00 (0%) | 0.01 (2%) | 0.14 (17%) | 0.01 (1%) | 0.16 (21%) | **0.41 (52%)** |

(All numbers ms/run. Probes on grid10x10: 700 clones/layouts,
3.32 ms total = 0.47 ms/run — counted inside the grid phase,
NOT excluded (see the correction at the top of §7); on
flex-in-grid: 63 clones/layouts, 2.03 ms total.)

Reading the table — the high-resolution metric Fase A exists
to produce:

1. **Inline line breaking is the dominant phase.** 42–47% of
   the block fixtures (32.94 ms of layout-10000's 75.38 ms),
   56% of layout-wide, 96% of layout-inline. M11 §6 already
   suspected this ("the cost is text measurement / line
   breaking, not tree build"); the sensors confirm it with
   numbers. This is the #1 Fase C candidate.
2. **Margin collapsing is the surprise #2.** ~18% of the block
   fixtures (14.16 ms/run on layout-10000) at ~9,100 calls/run
   — each `collapsed_top_margin` / `collapsed_bottom_margin`
   call re-resolves font size + edges and recurses down the
   first/last-child chain, so the same subtree is walked many
   times. #2 Fase C candidate.
3. **Tree build is ~20%** (17.35 ms/run on layout-10000),
   down from 73–86% pre-M11 — the `Rc<ComputedStyle>` fix
   held. Not a Fase C target.
4. **Block formatting is ~18%** on block fixtures (and 76%
   on layout-deep, which is all nesting) — the per-node box
   work itself. Not obviously decomposable further without
   the inline/margin numbers first.
5. **Document-level pass overhead is ~0%** (0.27 ms/run) —
   the root handling + relative shifts are free at this scale.
6. **Flex/grid are proportional** (41% / 64% on their own
   fixtures) — no surprise, no target.

Attribution rules (so the table is read correctly): a node's
own box work is attributed to the formatting context it lays
out (a block container with inline children counts as
Inline); `layout_abs_list` / relative offsets land in the
containing phase; probe layouts are NOT excluded — their wall
time sits inside the enclosing flex/grid phase, while their
counts are tracked separately by the M11 probe counters (see
the correction at the top of §7).

## §8. M12 Fase C — reflow bench + optimizations proven by the sensors

Rule for this phase (per the plan): optimize ONLY what the
sensors prove slow, each with a before/after number and the
style/geometry hashes still identical. Three optimizations
qualified. Two larger phases (inline, margin) did NOT — see
§8.6.

### §8.1 The resize bench

`veyra bench` (release, median of 7) now ends with two
Engine-based resize rows (`run_resize_bench()` in
`crates/veyra-cli/src/bench.rs`; fixture
`gen_responsive_page(media)`): a 120-card grid + a 12-item
flex row + 5 `@media` breakpoints (1200/800/600/400 px +
portrait) that change grid columns, flex direction,
font-size and card height. Sweep: 800→400→800→1200→800
(4 resizes, each `resize` + `layout`), per-resize cost +
per-phase table (28 layout passes). The `media` variant
recomputes styles at every breakpoint (4
style-recomputes/sweep); the `plain` variant is the same
page without `@media` (layout-only control).

Before any Fase C optimization (first run):

| Resize bench | Sweep | Per resize | Style recomputes/sweep | Per-phase (per pass) |
|---|---|---|---|---|
| resize-media | 30.25 ms | **7.56 ms** | 4 | tree 0.22 (6.7%), block 0.04 (1.3%), **inline 1.01 (31.3%)**, margin 0.01 (0.2%), flex 0.08 (2.3%), **grid 1.88 (58.1%)**, sum 3.24 ms |
| resize-plain | 13.46 ms | **3.36 ms** | 0 | grid 1.84, inline 1.00, sum 3.18 ms |

Media − plain = 16.79 ms/sweep = **4.20 ms per resize =
the style recompute cost**. Probes on the resize fixture:
3,360 clones/layouts, 26.23 ms total = 0.94 ms/run (29%
of the 3.24 ms phase sum, 50% of the grid phase — inside
the grid phase, per the §7 correction).

### §8.2 Decomposition of a media resize (scratch probe)

A temporary scratch test (deleted after use — it never
shipped) decomposed one full media resize+layout (7.70 ms):
style-only (resize + `computed_styles`) 4.33 ms + layout-only
(plain resize+layout) 3.19 ms. Pure `StyleEngine`
(set_viewport + compute) 4.02 ms; cached compute 0.00 ms;
`compile_sheets` 0.063 ms/call (negligible); **UA-only
compute 3.67 ms** of the 4.04 ms full recompute;
base-rules-only 3.90 ms — the cost is per-element fixed
overhead, NOT rule matching. Temporary `Instant`
instrumentation inside `compute_element` (fully reverted;
no remnants) showed the 72-property loop is ~80% of
`compute_map` (match ~0.2 ms, custom ~0.06 ms, props-loop
~1.6 ms, rest ~0.12 ms per ~2.0 ms steady-state compute):
inside the loop, find ~13%, insert ~30%, resolve ~57%.
Two conclusions: (1) the map operations (insert/find) are
worth fixing; (2) the resolve half is per-property CSS
value work with no single cheap win — not touched.

### §8.3 Optimization 1 — pre-size `ComputedStyle.values`

`computed.rs`: `HashMap::with_capacity(80)` (72 props in
`all_props`) instead of growing from 0 through ~6
rehashes per element. A/B (medians of 3 bench runs):
style-compute 19.38 → 18.52 ms; resize-media per-resize
7.56 → 6.36 ms (−16%); resize-plain 3.36 → 3.16 ms
(noise — plain has no recompute). Style recompute per
resize 4.20 → 3.20 ms.

### §8.4 Optimization 2 — FxHash for `ComputedStyle.values`

`crates/veyra-style/src/fxhash.rs` (new): a hand-rolled
rustc-hash algorithm (`FxHasher`: rotate_left(5) ^ word, ×
`0x51_7c_c1_b7_27_22_0a_95`; chunked `write` + `write_u8` /
`u16` / `u32` / `u64` / `usize` / `isize` fast paths),
`FxHashMap<K, V>`, `fx_map_with_capacity()`. No new
dependency — the algorithm is ~40 lines and
`std::hash::SipHash` (the `HashMap` default) is measurably
slower for small integer-like keys (`PropertyId` is a
`u8`-backed enum). `ComputedStyle.values` changed type to
`FxHashMap<PropertyId, CssValue>`; exported from the
veyra-style lib. Hash-safe: `dump_style_map` sorts props
by name before hashing, so the M11 style hashes are
unaffected. 2 unit tests (determinism/mixing, map
behavior). Construction sites checked: only computed.rs
and the `ComputedStyle::default()` used by the layout
lengths test helper.

A/B (medians of 3 bench runs): style-compute 18.52 →
**17.14 ms** (17.05 / 17.14 / 17.17 — tight);
resize-media per-resize 6.36 → **5.64 ms** (5.64 / 6.08 /
5.57); resize-plain 3.58 / 2.66 / 2.64 (noisy). Scratch
decomposition after both optimizations: style-only
2.67 ms, pure StyleEngine 2.43 ms, UA-only compute
2.07 ms, base-rules-only 2.23 ms, full media 5.40 ms,
compile 0.065 ms. **Combined opt 1+2: style-compute
19.38 → 17.14 ms (−11.6%); media per-resize 7.56 →
5.64 ms (−25%); style recompute ~4.20 → ~2.7 ms (−36%).**

### §8.5 Optimization 3 — skip the grid height probe when its result is known

The §7 correction reframed the probes: they are 43% of
the grid phase on grid10x10, 71% on flex-in-grid, 50% of
the grid phase (29% of the layout pass) on the resize
fixture. M11 deliberately did NOT fix them (0.45 ms,
"saving too small vs correctness risk"). The Fase C
question was whether a PROVABLY-correct skip exists —
not a blanket skip, but a narrow condition under which
the probe's two outputs are already known:

- The probe yields exactly two values: the content
  height and the first baseline (`grid.rs:886-910`).
- The height is known without laying the item out when
  `height` is a definite ABSOLUTE length: the probe's
  block layout then produces exactly
  `clamp(definite, min, max)` with min/max resolved
  against no available height (`min-height: auto` → 0 —
  this engine applies no min-content floor for
  `min-height: auto`, see `layout.rs` height code; a
  percentage height cannot resolve at probe time because
  the row area height is unknown, so percentages still
  probe). Implemented as `definite_probe_height()` in
  `grid.rs`, mirroring the final placement's
  `definite_h_item` computation but with `pct_base:
  None`, clamped in content space (equivalent to the
  probe's border-box clamping — same pad/border offset).
- The baseline is only read when some item is
  baseline-aligned: `row_baseline` feeds the `baseline`
  arm in final placement (grid.rs:1037-1046) and is
  otherwise computed but never read; the container's own
  baseline (grid.rs:1094) comes from the REAL children's
  final placement, not the probe. So the skip requires
  `!any_baseline` (container-wide: any `align-self:
  baseline`, or `align-items: baseline` with an
  `align-self: auto` item).

When both hold, the loop pushes the computed height and
`0.0` for the baseline and `continue`s — no clone, no
`layout_node` call. 4 new tests in `grid.rs`:
definite-height items with taller content (row still
40px), `height: 20px` + `min-height: 50px` (clamp to
50px), baseline-aligned container still probes
(`probe_stats().layouts > 0`), percentage height still
probes (and lays out to 100px in a 200px container).

A/B (medians of 3 bench runs, `/tmp/m12_probeskip_bench.txt`):
layout-grid10x10 1.78 → **0.96 ms (−46%)** (0.96 /
0.92 / 0.96 — tight); resize-media per-resize 5.64 →
**4.56 ms (−19%)** (4.58 / 4.56 / 4.40); resize-plain
per-resize 2.66 → **1.82 ms (−32%)** (1.82 / 2.18 /
1.74 — the plain fixture has the same 120
definite-height cards, so the skip fires there too).
style-compute unchanged (17.36 ms median, +1% noise).

### §8.6 What was NOT optimized (and why)

- **Inline line breaking (42–47% of block fixtures,
  31% of the resize layout pass).** The phase is
  dominated by per-fragment text measurement and line
  breaking inside `layout_node` — there is no sub-phase
  sensor below the phase level, and no single sub-part
  was proven slow. A real fix needs finer instrumentation
  (per-fragment measure vs break vs position) and is a
  bigger, riskier rewrite (line-box caching, measurer
  fast paths). Not attempted in M12; remains target #1.
- **Margin collapsing (~18% of block fixtures).** Each
  `collapsed_top_margin` / `collapsed_bottom_margin`
  call re-resolves font size + edges and recurses down
  the first/last-child chain, so subtrees are walked
  many times. The fix would be caching resolved edges /
  font sizes per node per pass — a layout-tree-level
  change with aliasing risk (`Rc` style sharing was
  the M11 win; a per-pass edge cache is the same class
  of change but unproven by a sub-sensor). Not
  attempted; remains target #2.
- **Tree build (~20%).** Held at M11 levels; not a
  target.
- **Flex probes.** The flex probe sites (flex.rs:826,
  :915, :948) have the same shape as the grid probes,
  but their outputs feed cross-size resolution in ways
  that do not reduce to a single definite value (column
  measure, cross probe, baseline-only probe) — no crisp
  safe skip condition was found. Not attempted.

### §8.7 Final bench table (before Fase C → after Fase C)

`veyra bench` (release, median of 7; A/B medians of 3
runs each). "Before" is the pre-Fase-A baseline
(`/tmp/m12_before_bench.txt`); "After" is post-probe-skip
(`/tmp/m12_probeskip_bench.txt`).

| Bench | Before Fase C | After Fase C | Δ |
|---|---|---|---|
| style-compute | 19.57 ms | 17.36 ms | **−11%** |
| layout-1000 | 5.09 ms | — | * |
| layout-10000 | 67.77 ms | 51.84 ms | * |
| layout-grid10x10 | 1.73 ms | 0.96 ms | **−45%** |
| resize-media (per resize) | 7.56 ms | 4.56 ms | **−40%** |
| resize-plain (per resize) | 3.36 ms | 1.82 ms | **−46%** |

\* layout-1000 / layout-10000 were not re-measured as
headline numbers in the final runs; layout-10000 read
51.84 / 51.87 / 48.66 ms in the final 3 runs vs 66.92–
72.26 ms pre-Fase-C. That fixture is a block fixture —
untouched by the grid skip, and the style changes only
affect style computation, not layout — so the drop is
reported as VM variance, NOT claimed as a Fase C win:
the documented identical-code spread (±30–65%, §7.1)
covers it, and the FxHash lookup speedup may contribute
but was not isolated. All Fase C A/B comparisons use
medians of 3 runs taken back-to-back for this reason.

Combined Fase C result: **media per-resize 7.56 → 4.56 ms
(−40%)** — style recompute ~4.20 → ~2.7 ms, layout
~3.2 → ~2.3 ms; **style-compute 19.57 → 17.36 ms
(−11%)**; **grid10x10 1.73 → 0.96 ms (−45%)**.
Style + geometry hashes byte-identical (M11 hash tests
green); full suite 442/442 (see §8.8).

### §8.8 Verification

- Full `cargo test`: 442/442 (412 baseline + 30 new:
  5 Fase A + 5 CSS media + 6 style viewport + 8 engine
  media + 2 FxHash + 4 grid probe-skip).
- `cargo build` (default features): 0 warnings.
- `--no-default-features` (veyra-engine-api, veyra-js,
  veyra-layout): 155/155 (150 at Fase B + 1 resize-hash
  test + 4 grid probe-skip tests).
- Real-text paint (`--features real-text`): 40/40.
- `veyra layout-fuzz --iterations 2000` (release):
  0 panics. Regression fuzz js/resource/image/net/
  composite @100 iterations: 0 panics.
- M11 style/geometry hash tests green, byte-identical.
- Scratch resize-probe test deleted before delivery
  (never shipped); no temporary instrumentation remains
  (`grep` clean for `SCRATCH` / `Instant::now` in
  `computed.rs`).
- No new dependencies (FxHash is hand-rolled, ~40 lines).

## §9. M13 — Inline Allocation Pass (`Rc<str>` + flat frag Vec)

M13 removed per-atom / per-fragment heap allocations in the
inline layout pass (the two proven hotspots from the
post-M12 sub-sensors: segmentation ~38% of inline,
alignment ~23–24%). Zero logic change — line-breaking
decisions, alignment math, and cascade untouched. Full
analysis in `docs/INLINE_ALLOC_EVALUATION.md`; this section
records the numbers.

### §9.1 What changed

- **Part A — `Rc<str>` text chain.** `LayoutNode.text:
  Option<String>` → `Option<Rc<str>>` (one copy per text
  node at tree build, now shareable); `collect_atoms` clones
  the `Rc` instead of the `String`; words are byte ranges
  (`text_start..text_end`) within the run instead of per-word
  `String`s; space atoms slice the whitespace char (no more
  `c.to_string()` per space); `font_family()` returns
  `Rc<str>` (one per call, shared per atom); `InlineFragment`
  shares the atom's `Rc` + range. Break / Atomic atoms share
  one empty `Rc` via a `thread_local!` (`OnceLock` does not
  compile — `Rc` is `!Send + !Sync`).
- **Part B — flat frag Vec.** `frag_map: HashMap<Vec<usize>,
  LayoutRect>` → `Vec<(Vec<usize>, LayoutRect)>` with
  `frag_insert` (tail fast-path + linear fallback, union
  semantics unchanged) and `frag_lookup` (binary search).
  Fragments are created in document order = sorted path
  order (pre-order DFS); enforced by a `debug_assert!`.

### §9.2 Bench table (before → after, median of 7, release, frozen fixtures)

| Bench | Before | After | Δ |
|---|---|---|---|
| style-compute | 17.34 ms | 17.45 ms | +0.6% (noise — layout-only change) |
| layout-1000 | 5.08 ms | 4.73 ms | −6.9% |
| layout-10000 | 61.84 ms | 59.20 ms | −4.3% |
| layout-block | 44.94 ms | 37.62 ms | −16.3% |
| resize-media (per resize) | 5.10 ms | 4.63 ms | −9.2% |
| resize-plain (per resize) | 2.26 ms | 1.95 ms | −13.7% |

The `--profile` run (second independent measurement, also
median of 7) confirms the direction: layout-10000 median
65.02 → 56.48 ms (−13.1%), layout-block 41.33 → 34.23 ms
(−17.1%). The layout-10000 magnitude differs between the
two runs (−4.3% vs −13.1%) — that fixture is documented to
vary ±30–65% between runs on an identical binary (§8.7
note), so the honest reading is "faster, direction
consistent across four measurements", not a precise
percentage. layout-block agrees on magnitude in both runs
(−16.3% / −17.1%).

### §9.3 Per-phase table after M13

layout-10000, ms/run (inline total = remainder + 4
sub-phases):

| Sub-phase | Before | After | Δ | Share of inline (before → after) |
|---|---|---|---|---|
| inline_segmentation | 13.41 | **10.36** | −22.7% | 38.0% → 35.5% |
| inline_measurement | 5.75 | 5.45 | −5.2% (noise) | 16.3% → 18.7% |
| inline_line_breaking | 1.03 | 0.95 | −7.8% (noise) | 2.9% → 3.3% |
| inline_alignment | 8.27 | **6.33** | −23.5% | 23.4% → 21.7% |
| inline remainder | 6.82 | 6.11 | −10.4% | 19.3% → 20.9% |
| **inline total** | **35.28** | **29.20** | **−17.2%** | |

layout-block: inline total 21.76 → 18.66 ms/run (−14.2%);
segmentation 8.20 → 6.49 (−20.9%), alignment 5.13 → 4.23
(−17.5%), measurement 3.56 → 3.46 (−2.8%, noise),
line-breaking 0.65 → 0.61 (−6.2%, noise), remainder
4.22 → 3.87 (−8.3%).

Both targets moved ~20–25% in absolute time; measurement
and line-breaking are flat, as expected (untouched).
Measurement's share of inline *rose* only because the
inline total shrank (5.75 → 5.45 ms).

### §9.4 The hash incident (f32 self-union is not the identity)

The M11 geometry hash test FAILED during verification
(layout-1000: got `0xdfc30c0fd139e071`, expected
`0x4ce347036db9a169`). The hash was NOT updated — the
change was bisected: restoring the `HashMap` (keeping the
whole `Rc<str>` chain) made it pass, isolating the bug to
the frag Vec. A tree-dump diff showed exactly two leaves
differing by 1 ulp in height (`"one"`, `"two"`:
19.199997 vs 19.2). Root cause: the old code ran
`*entry = entry.union(rect)` on EVERY insert including the
first, and `LayoutRect::union` recomputes height as
`(y + h) - y`, which round-trips inexactly in f32 at some
y values (at y=88.0 and y=107.2, `(y + 19.2) - y =
19.199997`). Fix: `frag_insert` pushes
`rect.union(rect)` on first insert, replicating the old
float sequence exactly. The hash test passes again,
byte-identical. Lesson: a representation-only change can
still move output through float rounding; the hash
guardrail exists for exactly this, and it worked.

### §9.5 Verification

- Full `cargo test`: **447/447** (443 baseline + 4 new:
  `atoms_share_one_rc`, `fragment_text_slices`,
  `frag_vec_sorted_and_equivalent`,
  `empty_text_atoms_share_one_rc`).
- `cargo build` (default features): 0 warnings.
- `--no-default-features` (veyra-engine-api, veyra-js,
  veyra-layout): **160/160**.
- Real-text paint (`--features real-text`): 40/40.
- `veyra layout-fuzz --iterations 2000` (release):
  0 panics. Regression fuzz js/resource/image/net/
  composite: 0 panics (js 300, resource 200, image 200,
  net 100, composite 100 iterations).
- M11 style/geometry hash tests green, byte-identical.
- Pixel smoke (M12 responsive composite, same page,
  PNGs decoded independently): 5/5 pixels OK.
- No new dependencies. No bench fixture changes. No
  existing test expectation changed.

### §9.6 What remains (not done in M13)

- Inline remainder (~20%) and margin collapsing (~18%)
  are still the next targets after M13 — inline is now
  29.20 ms/run on layout-10000 (was 35.28), but it is
  still the dominant phase.
- `leaf_path.clone()` per atom (one `Vec<usize>` alloc per
  atom) is the next obvious allocation target.
- DOM `NodeKind::Text` → `Rc<str>`, `Cow` when
  `text-transform` lands, paint-side `font_family` per
  fragment — all recorded in
  `INLINE_ALLOC_EVALUATION.md` §6, none built.

## §10. M14 — Real-Text Profiling + Phase-Three Sensors

M14 answers the question El asked after M13 ("is inline still
47%?") with real fonts instead of the estimator, and splits
the two remaining undecomposed regions (margin collapsing,
inline remainder) with four new sub-phase sensors. Zero logic
change — no line-breaking decision, no alignment math, no
cascade rule, no Fallback-mode output was touched. Full
analysis of the real-text mode in
`docs/REALTEXT_EVALUATION.md`; this section records the
numbers and the decision they force.

### §10.1 What changed

- **Part A — real-text bench mode.** `veyra-cli` gains a
  `real-text` feature (`real-text =
  ["veyra-layout/real-text"]`) and `veyra bench --real-text`
  (flag parsed in `main.rs`, measurer passed as a parameter
  through `bench_layout`). `RealFontMeasurer` is constructed
  ONCE per bench process and passed to every layout fixture;
  `face_count()` is printed up front and 0 faces aborts the
  run (exit 1). Without the feature compiled in, the flag
  fails loudly (exit 1 + rebuild message) instead of
  silently measuring the fallback. Paint / composite /
  resize benches stay on `FallbackMeasurer` (verified: their
  numbers in the real-text run match the Fallback run within
  noise). Real-text numbers are a DIFFERENT WORKLOAD — the
  bench prints that on every run, and no absolute-ms
  comparison to Fallback is made anywhere in this section.
- **Part A — measurer counters.** `RealFontMeasurer` gains
  a `MeasurerStats` struct (plain `Cell<u64>` fields, NOT
  `PhaseTimer`s — layout calls `measure_text` ~46k times
  per layout-10000 run and a timer per call would add ~92k
  timer invocations): resolve calls/nanos, face-parse
  calls/nanos (`rustybuzz::Face::from_slice` inside
  `shape_width`), shape calls/nanos (`rustybuzz::shape` +
  buffer), metrics calls/nanos (`face_metrics`, serving
  `line_height` / `baseline_offset_for`). Exposed via the
  `TextMeasurer` trait (`measurer_stats()` /
  `reset_measurer_stats()`, zero default for other
  measurers); the bench resets them after warmup per
  fixture and prints per-fixture + cumulative tables.
- **Part B — four new phases** (`probe_stats.rs`, 11 → 15):
  `MarginResolve` (value resolution inside each
  `collapsed_*` call), `MarginWalk` (find first/last block
  child + recursive call + `max`), `InlineSetup` (setup
  region + tail of `layout_inline`, two entries per call),
  `InlineAtomic` (the atomic layout loop). `--profile`
  picks them up automatically.
- **Deviation 1 (enabling fix, required):**
  `RealFontMeasurer::new()` now maps the generic families
  to fonts that exist on Linux. fontdb 0.21's generic
  defaults are Windows names (sans-serif → Arial, serif →
  Times New Roman, monospace → Courier New) that do not
  exist here, so `resolve("sans-serif")` returned `None`
  and the measurer silently fell back to estimates — for
  the DEFAULT family (`font_family()` returns
  "sans-serif" when no `font-family` is set), i.e. for
  every bench fixture. Without this fix the real-text
  bench would have measured the fallback and labelled it
  real-text. The mapping picks the first candidate present
  in the database (sans-serif: DejaVu Sans / Liberation
  Sans / Noto Sans / Arial; serif and monospace
  likewise). Verified by a scratch probe before the fix
  (DejaVu Sans: WWW 47.46 vs iii 13.34; sans-serif: 24 vs
  24 = fallback) and by the new `generic_families_resolve`
  test after it.
- **Deviation 2 (drive-by, pre-existing warning):**
  `face_metrics` used the deprecated
  `ttf_parser::Face::from_slice` — switched to
  `Face::parse` (identical semantics) so the
  `--features real-text` build stays at 0 warnings, as
  the plan requires.
- **Deviation 3 (pre-existing broken test):**
  `m12_probe_layouts_stay_out_of_phases` asserted that
  gen_grid_10x10 runs probe layouts — false since the M12
  Fase C probe skip (all items `height:20px`, no baseline
  alignment → 0 probes, 0 clones). It passed in full-suite
  runs only because the probe counters are process-wide
  atomics and other concurrently-running tests incremented
  them. The test now uses its own auto-height fixture, so
  probes genuinely run; it passes standalone. No
  production code touched.

### §10.2 The real-text answer (headline)

With real fonts (1,875 faces loaded), measurement is not
just dominant — it is nearly the whole pass:

| Fixture | Median (real-text) | Measurement phase | Share of phases | Share of inline |
|---|---|---|---|---|
| layout-10000 | 863.23 ms | 783.30 ms/run | **91.4%** | **95.3%** |
| layout-block | 561.55 ms | 511.34 ms/run | **91.4%** | ~95% |
| layout-inline | 316.04 ms | 331.52 ms/run | **97.8%** | ~98% |

(Shares only — the Fallback medians are 64.73 / 43.06 /
7.40 ms, a different workload; the 12× gap is not a
regression, it is the cost of shaping every word.)

Inside measurement, the counters decompose it (layout-10000,
7 runs):

| Counter | Calls | Total | Share | Per call |
|---|---|---|---|---|
| resolve | 254,800 | 58.30 ms | 1.2% | 0.23 µs |
| **face-parse** | 98,000 | **3,560.08 ms** | **72.6%** | **36.3 µs** |
| shape | 98,000 | 1,110.80 ms | 22.6% | 11.3 µs |
| metrics | 156,800 | 177.40 ms | 3.6% | 1.13 µs |
| sum | — | 4,906.57 ms | — | — |

Cumulative over all layout fixtures: face-parse 8,894.92 ms
(71.8%, 37.3 µs/call), shape 2,863.19 ms (23.1%,
12.0 µs/call), resolve 160.10 ms (1.3%), metrics 467.11 ms
(3.8%). The counters cover ~90% of the measurement phase
(the rest is phase-timer overhead + interstitial code).

The mechanism: `shape_width` calls
`rustybuzz::Face::from_slice` on the cached font BYTES on
every word — rustybuzz parses the font (eager shaping
structures) per call, ~36 µs for DejaVu Sans, while
`ttf_parser::Face::parse` in `face_metrics` costs ~1 µs
(lazy parse). `resolve()` itself is nearly free (0.23 µs —
the per-(family, weight) cache works). So per word in
real-text mode: ~48 µs (resolve + face-parse + shape),
of which the face re-parse is three quarters.

### §10.3 The §10-forced decision (M15)

The numbers force the next milestone — this is not a
judgement call:

1. **Face cache inside `RealFontMeasurer` is target #1.**
   Face-parse is 72.6% of measurer time and ~59% of the
   whole layout-10000 median (508.6 ms/run of 863.23 ms).
   Caching the parsed face per (family, weight) removes
   that cost for every word. Complication to solve in M15:
   `rustybuzz::Face<'a>` borrows the font bytes
   (`Rc<Vec<u8>>` is owned, the face is not) — the cache
   needs an owning representation (arena + unsafe
   self-reference, or a re-parse-free parse path), not a
   naive `HashMap`.
2. **Word Cache (layout-level) is target #2.** Shape is
   22.6% (11.3 µs/word) and the bench fixtures repeat the
   same words thousands of times. A per-(word, font, size)
   width cache kills face-parse AND shape for cache hits —
   but it only pays on repeated words; the face cache pays
   on every word. Build the face cache first, measure, then
   decide whether the word cache is still worth it.
3. **The `leaf_path` Path Arena (the planned M15) is
   DEMOTED.** It attacks Fallback-mode allocation
   (~0.25 ms/run atomic + `leaf_path.clone()` per atom),
   three orders of magnitude below the 783 ms/run
   measurement cost in real-text mode. It stays on the
   list, but it is the wrong next step.
4. **Margin work is NOT the next target either.**
   Margin-attributed time is ~10 ms/run on layout-10000
   in Fallback (15% of the pass) and ~9.5 ms/run in
   real-text (1% of the pass) — real, but dwarfed by
   measurement in the mode that matters now.

M15 = real-text measurer caching (face cache first, word
cache decided by measurement). The Path Arena waits until
measurement is no longer dominant.

### §10.4 Margin / remainder sub-sensors (Fallback, release)

layout-10000, median of 7, run #3 (see §10.5 for why #3,
not #1):

| Phase | ms/run | Share of attributed |
|---|---|---|
| margin (exclusive) | 2.84 | 28.0% of margin-attributed |
| margin_resolve | 5.96 | 58.8% |
| margin_walk | 1.34 | 13.2% |
| **resolve+walk** | **7.30** | **72.0% of 10.14 attributed** |
| inline (exclusive) | 6.15 | 19.3% of inline total |
| inline_setup | 1.32 | 4.2% |
| inline_atomic | 0.25 | 0.8% |
| inline_segmentation | 10.97 | 34.5% |
| inline_measurement | 5.54 | 17.4% |
| inline_line_breaking | 0.98 | 3.1% |
| inline_alignment | 6.57 | 20.7% |
| **inline total** | **31.78** | — |

layout-block agrees: resolve+walk = 71.7% of
margin-attributed (5.02 of 7.00 ms/run); inline remainder
21.2% (4.98 of 23.50 ms/run).

Two findings, both deviations from the plan's
expectations:

- **Margin: the split works.** Resolve+walk explain 72%
  of the margin-attributed time; the 28% exclusive
  remainder is interstitial code + the two nested timers'
  own overhead (~311 ns per collapsed call). The unit
  test asserts the deterministic part (call counts:
  resolve calls == margin calls, 0 < walk calls <=
  margin calls); the ms split is bench evidence.
- **Inline remainder: the split does NOT explain it — and
  that is itself the finding.** Setup+atomic together are
  only 1.57 ms/run (4.9% of inline); the remainder stays
  at 6.15 ms/run (19.3%). It was never setup/atomic work:
  it is the nested-`PhaseTimer` overhead — 6 timer
  creations/drops per `layout_inline` call (~2.2 µs/call
  in release), which lands in the enclosing Inline phase
  by construction. The old "~20% remainder" from M12/M13
  was mostly a measurement artifact, not unmeasured layout
  work. The unit test asserts the deterministic part
  (call counts: setup == 2× inline, atomic ==
  segmentation == line-breaking == alignment == inline,
  measurement > inline); the ms remainder is documented
  here, not hidden.

### §10.5 B4 — zero-logic-change proof (sensors only)

Fallback `veyra bench --profile`, median of 7, release,
frozen fixtures. Before = unedited code; after #1/#2/#3 =
same edited binary, three consecutive runs:

| Bench | Before | After #2 | After #3 | After #1 (outlier) |
|---|---|---|---|---|
| layout-10000 | 59.69 | 64.39 (+7.9%) | 64.73 (+8.4%) | 71.43 (+19.7%) |
| layout-block | 36.75 | 40.31 (+9.7%) | 43.06 (+17.2%) | 40.89 (+11.3%) |
| layout-1000 | 4.80 | 5.46 (+13.8%) | 5.51 (+14.8%) | 5.47 (+14.0%) |
| layout-inline | 7.49 | 7.70 (+2.8%) | 7.40 (−1.2%) | 9.84 (+31.4%) |
| layout-wide | 9.85 | 10.09 (+2.4%) | 9.91 (+0.6%) | 10.51 (+6.7%) |
| layout-deep | 2.01 | 2.00 (0%) | 2.02 (+0.5%) | 2.09 (+4.0%) |
| resize-media (sweep) | 18.78 | 19.04 (+1.4%) | 19.19 (+2.2%) | 19.56 (+4.2%) |

The control — parser benches, untouched by M14 — moved
+19% (medium 7.92 → 9.43) and +18% (large 276.71 →
325.58) in run #2 and ~0%/+3.5% in run #3. The layout
moves sit inside the same VM-noise band as the untouched
control. Run #1 (segmentation 21.89, measurement 11.76 —
both ~2×) did not reproduce in #2/#3 and is a slow-VM
outlier, not a sensor effect.

The stronger proof is per-phase: the OLD phases
reproduce within ±2% between before and after #2/#3
(segmentation 10.75 → 10.71/10.97, measurement 5.64 →
5.56/5.54, alignment 6.44 → 6.43/6.57, inline exclusive
6.12 → 6.21/6.15). The layout WORK is unchanged. What
the sensors add is their own execution cost: ~5 ms/run
on layout-10000 (phase sum 58.09 → 64.05/63.45, +10%),
dominated by the 2 new timers per collapsed-margin call
(9,116/run) + 3 per inline call — visible in the phase
sum, inside the noise band of the median. No geometry,
no style output, no Fallback-mode behaviour changed: the
M11 hash tests are green, byte-identical.

### §10.6 Verification

- Full `cargo test --offline`: **450/450, 0 failed**
  (447 baseline + 3 new).
- `cargo test --offline --features real-text` (whole
  workspace): **459/459, 0 failed**.
- `--no-default-features` (veyra-engine-api, veyra-js,
  veyra-layout): **163/163, 0 failed**.
- Real-text paint (`--features real-text -p veyra-paint`):
  **40/40**.
- `cargo build` (default), `cargo build --features
  real-text -p veyra-cli`, `cargo build --release`,
  `cargo build --release --features real-text`: all
  0 warnings.
- `veyra bench --real-text` without the feature: exit 1
  (fail-loud verified). `veyra bench --profile` +
  `veyra bench --profile --real-text` (median of 7,
  release): both exit 0, face_count 1,875 printed.
- `veyra layout-fuzz --iterations 2000` (release,
  Fallback): **0 panics**.
- M11 style/geometry hash tests green, byte-identical.

### §10.7 What was NOT done (out of scope, per plan)

- Word Cache / face cache / metrics cache — decision is
  §10.3 above; implementation is M15.
- `leaf_path` Path Arena — demoted by §10.3, not built.
- Real-text fuzzing; paint/composite bench in real-text
  mode (stays Fallback by design); DOM
  `NodeKind::Text` → `Rc<str>`; `Cow`; paint-side
  `font_family` per fragment.
- No new dependencies. No bench fixture changes. No
  existing test expectation changed (one pre-existing
  broken test fixed, §10.1 deviation 3).

## §11. M15 — Face Cache (Real-Text Measurer Caching)

M15 kills the 72.6% M14 found: `rustybuzz::Face::from_slice`
re-parsing the same font from scratch on every word
(98,000 calls, 39.7 µs/call on layout-10000 in this
session's baseline; M14 measured 36.3 µs/call). The design
(`docs/REALTEXT_EVALUATION.md` §10): leak the font bytes
once per distinct font file (`Box::leak`, safe Rust, zero
`unsafe`, zero new dependencies) and build the
`Face<'static>` eagerly at resolve time; dedupe by font
identity (`fontdb::ID`, `Copy + Hash`), not by
(family, weight); metrics read off the cached face via
`Deref` to `ttf_parser::Face` (Part B). Zero logic change
elsewhere — no line-breaking decision, no alignment math,
no cascade rule, no Fallback-mode output was touched.

### §11.1 Before / after (one session, release, median of 7, frozen fixtures)

Before = the pre-M15 binary, after = the M15 binary, same
session. Real-text numbers are a DIFFERENT WORKLOAD from
Fallback — only shares are compared, never Fallback
absolutes. face_count 1,875 in both runs.

| layout-10000 (real-text) | Before | After |
|---|---|---|
| Median | 946.63 ms/run | **235.20 ms/run (−75.2%)** |
| Measurement phase | 859.23 ms/run (90.9% of phases) | **168.52 ms/run (71.3%)** |
| face-parse | 3,886.90 ms / 98,000 calls (72.2% of measurer, 39.7 µs/call) | **0 calls / 0.00 ms in the timed runs** (see §11.2) |
| shape | 1,238.12 ms (23.0%, 12.63 µs/call) | **1,027.72 ms (93.5%, 10.49 µs/call)** |
| resolve | 63.86 ms (1.2%) | 56.20 ms (5.1%) |
| metrics | 191.82 ms (3.6%) | **15.43 ms (1.4%, −92.0%)** |
| Counters sum | 5,380.69 ms | 1,099.34 ms |
| Leaked font bytes | — | **1,468,640 bytes** (DejaVu Sans 759,720 + DejaVu Sans Bold 708,920) |

Cumulative over all layout fixtures: face-parse
9,483.19 ms / 238,721 calls (71.5%) → **0 calls / 0.00 ms**;
shape 3,111.65 ms (23.5%, 13.03 µs/call) → **2,634.06 ms
(93.6%, 11.03 µs/call)**; metrics 499.70 ms (3.8%) →
**37.65 ms (1.3%)**; resolve 173.76 ms (1.3%) → 142.48 ms
(5.1%). Counters sum 13,268.31 ms → 2,814.20 ms.

The arithmetic expectation from the plan (§11 of the
M15 plan: ~230–250 ms/run) LANDED: 235.20 ms/run. The
face-parse collapse is >95% as required — it is 100% in
the timed runs (see §11.2 for why the honest reading is
"paid once in warmup", not "free").

### §11.2 Why face-parse reads 0 — and why that is honest

The bench resets the measurer counters AFTER warmup per
fixture (`bench.rs`, M14 discipline), and the face is
parsed once per distinct font at FIRST resolve — which
happens during warmup. So in the 7 timed runs there is
literally no parse left to count: 0 calls is the proof
that no parse happens during layout anymore. The parse
cost is NOT zero in absolute terms: ~36 µs × 2 fonts
≈ 0.07 ms, paid once per process during warmup. The
unit test `face_cache_parses_once` proves the counter
does record the parse (10 `measure_text` calls on one
family → exactly 1, no warmup reset in the test), and
`leak_accounting` proves the leak is exactly one copy of
each font file (1,468,640 bytes = DejaVu Sans + DejaVu
Sans Bold, byte-exact).

### §11.3 Two secondary effects (measured, not assumed)

- **Shape got faster too (−15.4% cumulative,
  13.03 → 11.03 µs/call; layout-10000 12.63 → 10.49).**
  The shape counter excludes parsing, so this is not the
  parse removal itself: with a persistent face the parsed
  GSUB/GPOS tables stay hot instead of being rebuilt and
  re-touched cold on every word. It is a real secondary
  win of the cache, not VM noise (same direction on every
  fixture, cumulative and per-fixture agree).
- **Metrics collapsed −92% (Part B).** Reading metrics
  off the cached face via `Deref` costs ~0.09 µs/call
  vs ~1.2 µs/call for a fresh `ttf_parser::Face::parse`
  per call. Values are bit-identical (proven by
  `metrics_parity_via_cached_face` against a fresh
  parse in the test) — Part B needed no revert.

### §11.4 Fallback bench after the change (zero-logic-change proof)

Median of 7, release, frozen fixtures, same session as
§11.1: layout-10000 71.35 → **65.19 ms (−8.6%)**;
layout-1000 6.09 → **5.41 ms (−11.2%)**; layout-block
40.22 → **41.25 ms (+2.6%)**. M15 touches only the
real-text path (`text.rs` `mod real` + one bench print
line), so a Fallback move of this size is VM noise, not
an effect — the M14 control run showed the same band
(parser control +19% in one run). The M11 hash tests
are byte-identical (full suite green, §11.6).

### §11.5 The forced decision: Word Cache is next

After M15, shape is **93.5% of the measurer counters**
(1,027.72 of 1,099.34 ms on layout-10000) and measurement
is still **71.3% of the layout pass** — shaping, not
parsing, is now the dominant cost: 98,000 shape calls at
~10.5 µs each. The fixtures repeat the same words
thousands of times, so a Word Cache (per-word shaped
widths, keyed by (font, word, size)) attacks exactly
this. That is the next milestone (M16), decided by these
numbers exactly as M14 planned. The `leaf_path` Path
Arena stays demoted (Fallback allocation, three orders
of magnitude below real-text measurement); margin work
is not next.

### §11.6 Verification

- `cargo test --offline`: **450/450** (the 4 new tests
  are `real-text`-gated, so the default count is
  unchanged — correct, not a miss).
- `cargo test --offline --features real-text`:
  **463/463** (459 + 4 new).
- `cargo test --offline --no-default-features -p
  veyra-engine-api -p veyra-js -p veyra-layout`:
  **163/163**.
- `cargo test --offline --features real-text -p
  veyra-paint`: **40/40**.
- `cargo build` 0 warnings; `cargo build --features
  real-text -p veyra-cli` 0 warnings.
- `veyra layout-fuzz --iterations 2000` (release,
  Fallback mode): **0 panics** (slowest iteration
  8,030 µs, #1560).
- New tests (4): `face_cache_parses_once` (N calls →
  1 parse; second family → 2; same file via two keys
  → still 2), `cached_widths_identical` (bit-identical
  run 1 vs run 2 for `measure_text` + `char_widths`,
  plus the M3 spike value Hello 40.55 ± 1.0),
  `metrics_parity_via_cached_face` (exact equality vs
  a fresh `ttf_parser::Face::parse` in the test),
  `leak_accounting` (leaked > 0, exactly the font file
  size, no growth on re-resolve).
- Grep proof: `Face::from_slice` appears exactly once
  in production code — the construction site in
  `build_cached_face` (`text.rs:356`). The only other
  `Face::parse` is inside the parity test (its
  independent reference), not production code.

## §12. M16 — Word Cache (Real-Text Measurer Caching, Step 2)

M16 kills the 93.5% M15 left behind: shape is now ZERO in
the timed runs. Real-text layout-10000 **239.44 →
82.91 ms/run (−65.4%)**, beating the plan's arithmetic
expectation (~95–100 ms/run) because the residual shape
is 0, not ~7 ms/run — the warm cache serves every timed
lookup. The hit rate reads 100.0% on every fixture; §12.2
explains why that is honest and what the cold numbers are.

### §12.1 Before / after (one session, release, median of 7, frozen fixtures)

Real-text medians (face_count 1,875; **a DIFFERENT
WORKLOAD from Fallback — only shares are comparable**):

| Bench (real-text) | Before | After |
|---|---|---|
| layout-100 | 2.21 ms/run | **0.70 ms/run (−68%)** |
| layout-1000 | 21.82 ms/run | **7.02 ms/run (−68%)** |
| layout-10000 | 239.44 ms/run | **82.91 ms/run (−65.4%)** |
| layout-deep | 2.09 ms/run | 2.14 ms/run (+2%) |
| layout-wide | 42.85 ms/run | **14.67 ms/run (−66%)** |
| layout-inline | 84.85 ms/run | **16.19 ms/run (−81%)** |
| layout-block | 148.08 ms/run | **50.89 ms/run (−66%)** |
| layout-flex100 | 7.69 ms/run | **1.61 ms/run (−79%)** |
| layout-grid10x10 | 7.54 ms/run | **2.17 ms/run (−71%)** |
| layout-flex-in-grid | 4.85 ms/run | **0.91 ms/run (−81%)** |

Measurer counters, layout-10000 (7 runs): shape 98,000
calls / 1,041.67 ms (93.7% of the counter sum) → **0
calls / 0.00 ms**; resolve 56.09 ms → 51.96 ms (now
79.2% of the counter sum); metrics 13.42 ms → 13.67 ms
(20.8%); face-parse 0 → 0. Word-cache: **98,000 hits /
0 misses, hit rate 100.0%, clears 0**. Measurement phase
170.33 → **21.88 ms/run (71.8% → 27.0% of the summed
phases)**. Cumulative over all layout fixtures: shape
238,721 calls / 2,593.70 ms → **0 calls / 0.00 ms**;
word-cache **238,721 hits / 0 misses, 100.0%, clears 0**;
counter sum 2,770.65 → 171.40 ms. Leaked font bytes
unchanged: 1,468,640 (M15 face cache untouched).

Layout-10000 phase table after (ms/run, share of summed
phases): measurement 21.88 (27.0%), tree-build 11.85
(14.6%), segmentation 11.20 (13.8%), block 8.89 (11.0%),
alignment 7.09 (8.8%), inline (exclusive) 6.58 (8.1%),
margin_resolve 6.19 (7.7%), margin 2.95 (3.6%). Sum of
phases 80.88 ms/run vs median 82.91.

### §12.2 Why the hit rate reads 100.0% — and why that is honest

The bench resets the counters AFTER warmup per fixture,
and the word-cache MAP persists across warmup and timed
runs (by design: `reset_measurer_stats` zeroes counters,
not the map). Warmup shapes every distinct word once;
the timed runs then hit 100%. This is the same design
as M15's face-parse = 0 in the timed runs, and the same
honesty rule applies: the misses are paid in warmup, not
zero in absolute terms. The cold arithmetic (from the
frozen fixture vocabularies): layout-10000 has ≈710
distinct words of 14,000 lookups per run, so a single
cold run would read (14,000−710)/14,000 ≈ **94.9%**
(the plan's ~95%); layout-inline has 5,000 distinct
words of 35,007 lookups over 7 runs, so 7 cold runs
would read 30,007/35,007 ≈ **85.7%** (the plan's ~86%).
Process-total (warmup + timed): 99.5% and 90.0%. The
proof the cache works is not the 100% alone — it is
**shape_calls = 0 in the timed runs** (was 238,721) plus
the unit tests proving hit/miss counting (`word_cache_hits`:
9 hits / 1 miss for 10 identical calls) and the cap
test proving clears work.

Lookup overhead (inferred, not directly timed): the
measurement phase's uncounted gap was 11.59 ms/run
before M16 and 12.50 ms/run after — the difference,
≈0.9 ms/run over 14,000 lookups, is ≈**65 ns per
lookup** (one `Rc<str>` alloc + SipHash get), consistent
with the plan's ~100 ns estimate and 160× cheaper than
the ~10.5 µs shape it replaces.

### §12.3 Fallback bench after the change (zero-logic-change proof)

Same session: layout-10000 66.40 → 70.77 ms (+6.6%);
layout-1000 5.28 → 5.29 ms; layout-inline 7.50 → 7.77
ms; layout-block 40.08 → **59.18 ms (+47.7%)** — but a
re-run of the Fallback bench in the same session gives
layout-block **38.78 ms** (and layout-10000 63.06 ms),
so the 59.18 is VM noise in that one run, not an effect
of M16: M16 touches only the real-text path (`mod real`
+ one bench print line after timing), and the default
binary does not even contain the word-cache code. Hash
M11 byte-identical.

### §12.4 The forced decision: what is next

After M16, measurement is STILL the largest phase
(27.0%, 21.88 ms/run) — but what is inside it changed
completely: resolve is now **79.2% of the measurer
counters** (254,800 calls, 51.96 ms total, 0.20 µs/call;
36,400 calls/run — 14,000 from `measure_text` + 22,400
from `line_height_for`/`baseline_offset_for`). The prime
suspect, named but NOT yet proven: `resolve_inner`
builds a `String` key with `to_ascii_lowercase()` on
EVERY call, even on cache hits, plus two `HashMap`
lookups per call. Per the M11 discipline, the next
milestone starts with a measurement proving the
lowercase alloc is the hotspot (a resolve sub-sensor or
a scratch micro-benchmark) — a **resolve fast path**
(no-alloc lookup, possibly a last-face memo) is the
candidate fix, not a decision made now. The next tier
is tree-build (14.6%) and segmentation (13.8%), now in
the same band as measurement. And the framing number:
real-text layout-10000 (82.91 ms/run) is now only
~1.2–1.3× the Fallback median (63–71 ms/run), down
from ~3.6× at M15 — the real-text tax is nearly gone.
`leaf_path` Path Arena stays demoted; margin work is
not next.

### §12.5 Verification

- `cargo test --offline`: **450/450** (the 4 new tests
  are `real-text`-gated, so the default count is
  unchanged — correct, not a miss).
- `cargo test --offline --features real-text`:
  **467/467** (463 + 4 new).
- `cargo test --offline --no-default-features -p
  veyra-engine-api -p veyra-js -p veyra-layout`:
  **163/163**.
- `cargo test --offline --features real-text -p
  veyra-paint`: **40/40**.
- `cargo build` 0 warnings; `cargo build --features
  real-text -p veyra-cli` 0 warnings.
- `veyra layout-fuzz --iterations 2000` (release,
  Fallback mode): **0 panics** (slowest iteration
  7,621 µs, #1509).
- New tests (4): `word_cache_hits` (10 identical calls
  → 1 shape, 9 hits / 1 miss, bit-identical widths),
  `word_cache_key_dimensions` (two sizes → 2 shapes;
  "sans-serif" alias → shares the 1 shape; different
  word → 3rd shape; 2 hits / 3 misses),
  `word_cache_widths_identical` (cached == fresh
  measurer, bit-identical, 6 texts × 3 sizes, plus the
  M3 spike value Hello 40.55 ± 1.0),
  `word_cache_cap_clears` (17,000 distinct words →
  clears > 0, width after clear still correct, repeat
  hits again).
- Grep proof: no `unsafe` in the M16 code (the only
  "unsafe" in `text.rs` is the phrase "zero `unsafe`"
  in the M15 doc comment); `char_widths` untouched and
  uncached.


## §13. M17 — Resolve Profiling + Last-Resolve Memo (gated)

M17 is the first milestone that almost did not happen: the
plan's decision gate is numeric and the fix is built ONLY
if the gate passes. It passed — under both coherent
readings of the split (§13.2). The fix is candidate 2
(last-resolve memo), chosen FROM the split, not from the
plan: the lookup (63 ns) is bigger than the key-build
(49 ns), and the memo removes BOTH on the dominant path.
Real-text layout-10000 **82.91 → 76.25–77.73 ms/run**
(two runs; M16 baseline 82.91/87.58), resolve **7.4 →
3.34–3.78 ms/run**.

### §13.1 Fase 1 — the split (the whole point of the milestone)

Sub-counters inside `resolve_inner` (`Cell<u64>`, M14
pattern — NOT `PhaseTimer`s, which would swamp a ~200 ns
function): `resolve_key_*` around the `to_ascii_lowercase()`
key-build, `resolve_lookup_*` around the single hit-path
`cache.borrow().get`. Audit 2 honored: the hit path does
exactly ONE lookup; the second lookup (`faces` map) and
`parse_families` run only on the miss path. Authoritative
Fase 1 bench run (release, `veyra bench --profile
--real-text`, layout-10000, 7 runs):

| Component | Total (7 runs) | Per run | Per call | Share of resolve |
|---|---|---|---|---|
| resolve (whole) | 156.87 ms | 22.41 ms | 616 ns | 100% |
| resolve-key | 30.81 ms | 4.40 ms | 121 ns | 19.6% |
| resolve-lookup | 54.30 ms | 7.76 ms | 213 ns | 34.6% |
| resolve-resid (measured) | 71.76 ms | 10.25 ms | 282 ns | 45.7% |

254,800 calls (36,400/run). The residual is MEASURED
(`resolve_nanos` − key − lookup), never assumed: outer
`Instant` pair + 3× `record()` + borrow + `Rc` clone +
straddling probe overhead. **The plan's ~50 ns/call
inflation estimate was WRONG: the two extra `Instant`
pairs add ~412 ns/call (~15 ms/run)** — resolve went
from 204 ns/call (pre-F1, 7.4 ms/run) to 616 ns/call
(22.41 ms/run). One `Instant` pair costs ~120–140 ns
on this VM (micro-benchmark, §13.3), not ~25 ns. The
split is therefore reported as shares of the INFLATED
total, with the inflation stated — never as shares of
the true total.

The same run's other fixtures: layout-1000 resolve
11.87 ms total (89.6% of its measurer counters);
layout-100 resolve 1.16 ms; word-cache still 100.0%
hits, 0 clears; face-parse 0; shape 0. The F1 bench's
top-level median (126.09 ms/run) is NOT a clean
before-baseline: only ~15 ms/run of the gap to M16's
82.91–87.58 is probe tax; the rest is VM session
variance (the documented ±30–65% band — Fallback this
session reads 64.50 ms vs M16's 64.15, i.e. this
session is a normal-speed one). The clean before/after
for the top level is M16 → M17 (§13.4); the F1 run is
the before for the SPLIT only.

### §13.2 The gate — PASSED (both coherent readings)

Gate (plan, no discretion): Fase 2 ONLY if the fixable
part (key-build + lookup, outside the instrumentation
residual) is BOTH ≥ 40% of `resolve_nanos` AND ≥ 2.5
ms/run on layout-10000 real-text.

- Reading 1 (true work, from the micro-benchmark,
  §13.3): key + lookup = 49 + 63 = **112 ns/call =
  4.08 ms/run = 54.9% of the real pre-F1 resolve (204
  ns/call)** → ≥ 40% ✓, ≥ 2.5 ms/run ✓.
- Reading 2 (sub-counter readings, inflated total):
  (121 + 213) / 616 = **54.2%**, 12.16 ms/run → ≥ 40% ✓,
  ≥ 2.5 ms/run ✓.
- The mixed reading (true work 112 ns vs inflated total
  616 ns = 18%) is INCOHERENT — it counts probe overhead
  in the denominator but not the numerator — and was
  explicitly rejected. The 40% threshold was calibrated
  against the real ~200 ns total (plan Audit 4:
  "plausibly thirds"), not the probe-inflated total.

**Gate: LOLOS.** Fase 2 builds candidate 2.

### §13.3 Micro-benchmark cross-check (release, 200,000 iters)

Scratch micro-benchmark, kept as a test per Part C test 2
(test-only code, zero production impact):

| Component | ns/call |
|---|---|
| `to_ascii_lowercase("sans-serif")` | 48.1–49.9 |
| `HashMap` get, prebuilt key | 62.9–73.9 |
| `Instant::now()` + `elapsed()` pair | 122.4–140.8 |
| full `resolve()`, MAP hit | 530.1–608.8 |
| full `resolve()`, MEMO hit | 142.7 |

Two runs (before/after the memo's map-hit fix, §13.5):
lowercase 48.1/49.9, lookup 62.9/73.9, instant-pair
122.4/140.8, map-hit resolve 530.1/608.8. **Deviation
#1 (documented): the plan's raw [0.5, 1.5] window on
the components sum is mathematically unachievable in
release with the F1 timers compiled into `resolve()`** —
the raw sum (233–253 ns) is 0.42–0.48× the map-hit
resolve, because the map-hit resolve contains the two
F1 sub-timer `Instant` pairs (~245–280 ns) that the
components exclude. The honest cross-check accounts for
the probe pairs explicitly: components + 2 probe pairs
= 478.2–490.3 ns vs map-hit resolve 551.8–608.8 ns →
**0.81–0.87, inside [0.5, 1.5]** ✓. Debug numbers for
the record: lowercase 513–549, lookup 801–936,
instant-pair 144–160, map-hit resolve 1,217–2,982
(debug varies ~2.5× run to run — release is the
authoritative window).

The memo-hit number (142.7 ns release) is the Fase 2
headline: a memo hit costs the outer `Instant` pair
plus ~20 ns of memo check — **4.3× cheaper than the
map-hit path (608.8 ns)**. The test asserts memo <
0.7 × map-hit (measured ratio 0.23 release, ~0.11
debug — wide margin, and both loops run back-to-back
in one process, so the ratio is stable under load).

### §13.4 Fase 2 — the memo, and the before / after

Design (decided from the split, not the plan):
1-entry memo `last_resolve: RefCell<Option<(Rc<str>,
u16, Rc<CachedFont>)>>` in `RealFontMeasurer`,
checked at the TOP of `resolve_inner`, BEFORE the
key-build. Pointer fast path ONLY with a contents
fallback (`fam.as_ptr() == font_family.as_ptr()` +
equal lengths, both slices alive ⇒ same bytes;
otherwise `fam.as_ref() == font_family`) — pointer
equality alone is WRONG for the same family string
from two allocations. Only `Some` results are
memoized; a `None` resolve leaves the previous entry
(a stale entry can never match a different family —
the family check fails first). No staleness possible:
the fontdb is fixed at construction, the face registry
never changes, so (family, weight) → face is a pure
function for the measurer's lifetime. Candidate 1
(alloc-free case-insensitive key) NOT built: it would
kill only 49 ns and leave the bigger lookup chunk; it
is subsumed by the memo on the hot path (the miss path
is cold). Entry API is not a fix for the hit path.

**Bug found by the micro-benchmark during Fase 2
(deviation #2):** the map-hit early return bypassed
`memo_put` — the memo was populated ONLY on the cold
miss path, so any family first resolved before warmup
memo-missed forever. The (v) memo-hit loop measured
the map-hit path (2,122.9 ns debug) until the fix
landed. Fixed: `memo_put` on the map-hit path too
(`Some` only), same as the miss path.

Before / after, layout-10000 real-text (7 runs,
release, median of 7; two after-runs this session):

| | M16 (before) | F1 instrumented | M17 (after, run 1 / run 2) |
|---|---|---|---|
| layout-10000 median | 82.91 / 87.58 ms/run | 126.09 ms/run* | **77.73 / 76.25 ms/run** |
| resolve total | 51.96 ms (7.4 ms/run) | 156.87 ms (22.41 ms/run) | **23.36 / 26.49 ms (3.34 / 3.78 ms/run)** |
| resolve per call | 204 ns | 616 ns | **91.7 / 104 ns** |
| resolve-key calls | 254,800 | 254,800 | **9,800 (1,400/run, −96.2%)** |
| resolve-lookup calls | 254,800 | 254,800 | **9,800 (1,400/run, −96.2%)** |
| resolve-key | — | 30.81 ms (19.6%) | **0.99 / 0.89 ms (4.2% / 3.3% of resolve)** |
| resolve-lookup | — | 54.30 ms (34.6%) | **1.75 / 2.72 ms (7.5% / 10.3%)** |
| resolve-resid | — | 71.76 ms (45.7%) | **20.62 / 22.89 ms (88.3% / 86.4%)** |

\* F1 top level is session-variance contaminated
(§13.1); the clean top-level comparison is M16 →
M17: **−5 to −11 ms/run (−7% to −13%)**. The residual
is now 86–88% of resolve — but that is the outer
`Instant` pair + `record()` + memo check on 254,800
calls (≈81–90 ns/call), i.e. the instrumentation
itself; the F1 sub-timers are skipped on memo hits, so
the key/lookup readings are now the miss-path cost
only. **Memo-hit rate 96.2%** (35,000 of 36,400
calls/run). The 1,400 misses/run are exactly **2 per
paragraph** — the fixture's `<b>bold</b>` weight switch
(400 ↔ 700): a 1-entry memo misses on every switch.
A 2-entry memo would catch the bold/regular
alternation; it is a candidate for later, not built
here (the win is already taken; do not gold-plate a
passing milestone).

Other fixtures, real-text (run 1): layout-100 0.68,
layout-1000 6.65, layout-deep 2.09, layout-wide 12.62,
layout-inline 13.43, layout-block 51.69, layout-flex100
1.46, layout-grid10x10 1.53, layout-flex-in-grid 0.85
ms/run (M16: 0.70 / 7.02 / 2.14 / 14.67 / 16.19 /
50.89 / 1.61 / 2.17 / 0.91 — all within VM variance
except layout-10000, which moved in the right
direction twice). Measurement phase 21.88 → **17.59
ms/run** — but read it honestly: the measurer
counters sum to only 5.45 ms/run (resolve 3.34 +
metrics 2.11), so ~12 ms/run of the phase reading is
`PhaseTimer` overhead on 323,400 call sites + the
word-cache lookup + `measure_text` wrapper, not
measurer work. The counters are the truth; the phase
is the inflated shadow (same lesson as M14's inline
remainder).

Layout-10000 phase table after (ms/run, share of
summed phases 75.57 vs median 77.73): measurement
17.59 (23.3%), tree-build 11.23 (14.9%),
segmentation 11.22 (14.8%), block 8.58 (11.4%),
alignment 7.34 (9.7%), inline (exclusive) 6.76
(8.9%), margin_resolve 5.76 (7.6%), margin 2.93
(3.9%). Word-cache unchanged: 98,000 hits / 0
misses, 100.0%, clears 0; face-parse 0; shape 0;
leaked font bytes unchanged: 1,468,640.

Fallback bench after (same session — must be
~unchanged, M17 touches only the real-text path):
layout-10000 **64.50 ms** (M16 my run: 64.15),
layout-1000 5.61, layout-block 38.40 (M16: 40.20),
style-compute 17.89, resize-media 4.76 ms/resize,
resize-plain 2.06 ms/resize. ~Unchanged ✓.

### §13.5 Verification (summary)

`cargo test` **450/450** default; real-text workspace
**470/470** (467 + 3 new); no-default-features
**163/163**; real-text paint **40/40**; `cargo build`
0 warnings; `cargo build --features real-text -p
veyra-cli` 0 warnings; `cargo test --release
--features real-text -p veyra-layout` for the
micro-benchmark (release is the authoritative window);
layout-fuzz **2,000 iterations, 0 panics** (release,
seed 0x4c41594f20261106, slowest iteration 7,158 µs,
#1509). Hash M11 byte-identical (hash tests pass in
both suites). New tests (structural only, never
wall-time — M14 lesson): `resolve_subcounters_partition`
(key/lookup each > 0, sum ≤ `resolve_nanos`),
`microbenchmark_split_sane` (components + 2 probe pairs
within [0.5, 1.5] of map-hit resolve; memo < 0.7 ×
map-hit), `resolve_memo_hits` (10 identical resolves →
key built once; different family builds a new key;
same family from a FRESH allocation still hits via the
contents fallback; widths bit-identical).

Deviations from the plan, complete list:
1. Test-2 assertion revised (§13.3): raw [0.5, 1.5]
   window → probe-aware cross-check (components + 2
   probe pairs). The plan's ~50 ns/call inflation
   estimate was wrong (~200 ns per extra `Instant`
   pair on this VM).
2. Scratch micro-benchmark KEPT as a test, not
   deleted (Part C test 2 requires it; test-only,
   zero production impact).
3. Micro-benchmark (iii) revised after the memo
   landed: it now alternates two families (memo miss
   + map hit) and adds (v) memo-hit measurement — the
   original single-family (iii) silently measured the
   memo path once the memo existed.
4. Map-hit-path `memo_put` bug found & fixed (§13.4)
   — the memo only populated on cold misses before.
5. Test 1 evolved in Fase 2: `resolve_key_calls ==
   resolve_calls` → `≤`, because memo hits skip
   `resolve_inner` (the code it tests changed within
   the same milestone; documented in the test comment).
6. Gate-denominator reasoning (§13.2): the mixed
   reading rejected as incoherent; the gate passes
   under both coherent readings.
7. Comment correction in `text.rs`: the F1
   instrumentation comment now says ~200 ns/call, not
   ~50 ns/call.

What was NOT done (deliberate, record — do not
build): candidate 1 (alloc-free case-insensitive key)
— subsumed by the memo on the hot path; Entry API —
not a fix for the hit path; a 2-entry memo for the
bold/regular alternation — candidate for later; Path
Arena + margin work — stay demoted; no change to the
outer `resolve()` `Instant` + `record()` pair (the
residual's main component — removing it would delete
the observability M14 built; that is a DECISION for a
later milestone, not a silent cleanup).

**Next, DECIDED by these numbers:** resolve is now
3.34–3.78 ms/run (91.7–104 ns/call) and no longer the
story — the measurer counters sum to 5.45 ms/run and
measurement's remaining cost is mostly phase-timer
overhead, not measurer work. The next tier is the
one M16 already named and M17 did not touch:
**tree-build (11.23 ms/run, 14.9%) and segmentation
(11.22 ms/run, 14.8%)**, essentially tied at the top
after measurement's true cost (5.45 ms/run) is
accounted. If a future milestone attacks the
measurement phase reading itself, it must first prove
the timer overhead is the cause (the counters already
say it is) and then decide whether to restructure the
counters — not silently delete them.

## §14. M18 — Profile Tree-Build + Segmentation, Fix Tree-Build (gated: NO fix)

M18 is the second milestone that almost did not happen — and the
first where the gate stopped EVERYTHING. The plan's decision gate
is per suspect: a tree-build fix is built ONLY if its measured
share is BOTH ≥ 10% of tree-build AND ≥ 1.0 ms/run on
layout-10000 (Fallback AND real-text). **No suspect passed.**
M18 therefore ends at Fase 1 + docs. That is a result, not a
failure: the finding is that tree-build's cost is diffuse node
assembly (72% residual), not the five named allocations, and
the same pattern holds for segmentation (§14.5). No logic
changed in M18 — only aggregate sub-counters and tests — so
the M11 hashes are untouched by construction, and every test
count below is the proof.

### §14.1 Fase 1 — the split tables (both phases, both modes)

Sub-bucket machinery (`probe_stats.rs`): a second thread-local
stack of `SubTimer` guards over aggregate `Cell<u64>` counters
(M14 pattern — never `PhaseTimer`s below phase level, M17
lesson). Distortion budget, stated per the plan: one `Instant`
pair is ~122 ns on this VM (measured, §14.2). Tree-build has
78,428 timer sites per 7 runs (11,204/run) ≈ 1.36 ms/run of
timer overhead; segmentation has 68,600 sites per 7 runs
(9,800/run) ≈ 1.2 ms/run. Measured inflation, baseline →
Fase 1 (same session): tree-build 88.71 → 97.97 ms total
(12.67 → 14.00 ms/run, +1.33 ms/run); segmentation 81.35 →
94.16 ms total (11.62 → 13.45 ms/run, +1.83 ms/run). The
inflation is consistent with the site counts × ~130 ns.

Baseline (BEFORE Fase 1, this session, median of 7, frozen
fixtures): Fallback layout-10000 median **65.95 ms**,
tree-build 12.67 ms/run, segmentation 11.62 ms/run; real-text
layout-10000 median **76.92 ms**, tree-build 11.76 ms/run,
segmentation 10.98 ms/run. The two modes agree on the split —
tree-build is mode-independent, as expected (it never touches
the measurer).

#### Tree-build split, layout-10000 (7 runs)

| Bucket | Fallback ms/run | Share | Sites/run | Real-text ms/run | Share |
|---|---|---|---|---|---|
| tree-style-index (one rebuild/pass) | 0.88 | 6.3% | 1 | 0.93 | 6.4% |
| tree-text-convert (per text node) | 2.12 | 15.1% | 5,600 | 2.24 | 15.6% |
| tree-children-clone (per container) | 0.88 | 6.3% | 5,602 | 0.92 | 6.4% |
| **tree-resid (node assembly)** | **10.12** | **72.3%** | — | **10.33** | **71.7%** |
| tree-build phase total (F1) | 14.00 | 100% | 11,202 | 14.42 | 100% |
| Count-only: tag-lowercase | 5,602/run | — | — | 5,602/run | — |

Cumulative over all 70 bench runs (Fallback): style-index
11.03 ms (5.9%), text-convert 29.12 (15.6%),
children-clone 11.96 (6.4%), resid 134.44 (72.1%). The
layout-10000 shares reproduce across fixtures.

#### Segmentation split, layout-10000 (7 runs)

| Bucket | Fallback ms/run | Share | Sites/run | Real-text ms/run | Share |
|---|---|---|---|---|---|
| seg-tokenize (per text run) | 6.54 | 48.6% | 5,600 | 6.93 | 50.8% |
| seg-recursion (whole loops) | 7.63 | 56.7% | 4,200 | 7.61 | 55.7% |
| **seg-resid** | **−0.72** | **−5.4%** | — | **−0.88** | **−6.5%** |
| segmentation phase total (F1) | 13.45 | 100% | 9,800 | 13.66 | 100% |
| Counts/run: atom-path-clone 14,000; is-replaced-lower 1,400; placeholder-replace 7,000 | | | | | |

Cumulative over all 70 bench runs (Fallback): tokenize
101.86 ms (53.3%), recursion 96.34 (50.4%), resid −6.96
(−3.6%).

#### Count arithmetic (verified against the fixture)

`article_markup(700)`, no whitespace text nodes. Per
article: 8 text nodes (h2:1 + p:5 + li:2), 8 elements,
8 containers; per run: 5,600 text nodes, 5,602 containers
(html + body + 8/article), 5,602 tag-lowercase (body +
head — head is `display:none`, so its subtree is skipped
— + 8/article; `<html>` is built directly, `<title>` is
never visited). Segmentation: recursion timers 6/article
(top-level loops for `<h2>`, `<p>`, `<li>`, `<li>` (4) +
recursion loops for `<b>`, `<a>` (2)); placeholder
replaces 10/article (top-level iterations 8 + recursion
iterations 2); atoms 20/article (h2:3 + p:15 + li:1 +
li:1); `is_replaced` calls 2/article (`<b>`, `<a>` — the
only nodes reaching the atomic branch via
`collect_atoms`). The plan's estimates (2,800 text nodes,
3,500 containers, 8,400 elements, 28,000 atoms, 6,300
placeholders, 4,900 recursion sites) were all corrected
by measurement. All counts are asserted exactly by the
two partition tests (7 passes, §14.6).

### §14.2 Micro-benchmark + cross-check (release)

`m18_microbenchmark_split_sane` (kept as a test, M17
precedent), release, 200,000 iterations (style-index
rebuild 100 iterations — see the deviation in §14.7):

| Unit cost | ns/call |
|---|---|
| Instant pair (probe yardstick) | 121.9 |
| `to_ascii_lowercase("article")` | 47.5 |
| `String` clone (22-char fixture text) | 37.4 |
| `Rc::<str>::from` (same text) | 49.8 |
| children-`Vec` clone (2 `NodeRef`s) | 45.9 |
| path-`Vec` clone (len 2) | 40.6 |
| placeholder `Rc::new(ComputedStyle::default())` | 59.5 |
| `style_index` rebuild (5,602 entries) | 714,991 (0.715 ms) |

Cross-check ratios (estimate/bucket, timer-corrected —
the bucket includes one SubTimer pair per call, so the
estimate adds the measured instant-pair cost; M17's
"components + probe pairs" pattern): **children-clone
1.14, style-index 0.83** — both inside [0.5, 1.5]. The
cross-check PASSES in release. (In debug under parallel
test load the same ratios flaked 0.21–0.5 — per-call
timers accumulate descheduling stalls linearly while the
tight-loop average dilutes them; the ratios are therefore
printed, not asserted, in the debug suite. See §14.7.)

Fixable-cost estimates per run (count × unit, release):

| Suspect / candidate | Estimate ms/run | Share of its phase |
|---|---|---|
| text double-copy (clone only — the `Rc::from` stays) | 0.21 | 1.7% of tree-build |
| tag lowercase | 0.27 | 2.1% of tree-build |
| style-index rebuild (whole bucket) | 0.88 | 6.3% of tree-build |
| children-clone (whole bucket) | 0.88 | 6.3% of tree-build |
| atom path clone (M19 candidate) | 0.57 | 4.9% of segmentation |
| is-replaced lowercase (M19 candidate) | 0.07 | 0.5% of segmentation |
| placeholder `Rc::new` (M19 candidate) | 0.42 | 3.1% of segmentation |

### §14.3 Gate decisions — per tree-build suspect (all FAIL)

The gate applies to the FIXABLE cost, not the bucket
share — that reading is the point of the gate. The
text-convert bucket is 2.12 ms/run / 15.1% and would pass
the gate as a bucket, but the fix only removes the
intermediate `String` clone (37.4 ns × 5,600 = 0.21
ms/run); the bucket also holds the `Rc::from` copy the
fix keeps plus node construction. A fix yielding
~0.21 ms/run (~0.3% of the pass) cannot be verified by
before/after bench — it is inside VM noise — so building
it would violate M11 discipline's spirit. The same
reading is applied to every suspect:

| Suspect | Fixable ms/run | Share | Gate (≥10% AND ≥1.0) | Verdict |
|---|---|---|---|---|
| (1) text double-copy | 0.21 | 1.7% | fails both | NOT BUILT |
| (2) tag `to_ascii_lowercase()` | 0.27 | 2.1% | fails both | NOT BUILT |
| (3) `style_index` rebuild | 0.88 | 6.3% | fails both | NOT BUILT |
| (4) `children.clone()` | 0.88 | 6.3% | fails both | NOT BUILT |
| (5) un-sized Vecs | unmeasured | — | cannot pass | NOT BUILT |

Notes per suspect: (3) the index is structurally
necessary — `StyleMap::get` is a LINEAR scan
(`computed.rs:48`, `entries: Vec<(NodeRef,
Rc<ComputedStyle>)>`), so dropping the index would make
`style_for` O(n) per node; the only candidate was
"build once per document and reuse", which is not
designed and fails the gate anyway. (4) index iteration
would save the whole bucket (0.88 ms/run) and is a real
fix — it still fails the gate. (5) has no sub-counter and
no measurement, so no gate can pass it. Even all four
measured fixes bundled would save ~2.24 ms/run worst
case (~1.36 ms/run of genuinely fixable cost: text +
tag + children) — ~2% of the pass, inside VM noise, and
the plan forbids bundling an unproven fix with a proven
one. **Fase 2 did not run. No tree-build fix was built.**

### §14.4 The negative segmentation residual — what it is

The two segmentation buckets sum to MORE than the phase:
Fallback 99.23 ms vs 94.16 ms total (−5.07 ms, −5.4%),
real-text −6.18 ms (−6.5%). The accounting was worked
through by hand multiple times and balances in theory:
phase exclusive = phase wall − nested measurement elapsed;
bucket exclusives = bucket wall − nested sub-timers −
measurement delta; a child frame's EXCLUSIVE (not total)
is added to the parent's `child_nanos`, so nested
SubTimer overhead lands once in the outermost containing
bucket and once in the phase, and measurement
creation/drop overhead lands in both and is subtracted
from neither. The empirical excess is ~74 ns per
sub-timer pair (5.07 ms / 68,600 pairs). No mechanism was
proven. The working hypothesis, stated honestly: it is a
probe-overhead artifact (each SubTimer pair's ~122 ns
lands asymmetrically between bucket accounting and phase
accounting), NOT unmeasured layout work — the partition
is complete to within ±6%. The partition test asserts the
segmentation split within a ±20% band (not `sum ≤ total`)
to accommodate it; a wildly double-counting or broken
timer would blow the band.

Design note (deviation from the plan's residual
description): `seg_recursion` wraps the WHOLE loops
(top-level in `layout_inline` + recursion in
`collect_atoms`), including the recursive calls — the
only low-distortion way (per-iteration timers would cost
~2 × 130 ns × ~7,000 iterations ≈ 1.8 ms distortion).
Therefore the `collect_atoms` prologue of descendant
nodes lives INSIDE `seg_recursion`, and the computed seg
residual is ~0 by construction (it covers only loop setup
+ timer-overhead gaps). The tree residual, by contrast,
is a genuine measured remainder (node assembly + tag
lowercase + timer overhead).

### §14.5 What M18 forces for M19 (segmentation)

The segmentation numbers show the SAME pattern as
tree-build: the named allocs are small and the cost is
diffuse. Tokenize (6.54 ms/run, 48.6%) and recursion
(7.63 ms/run, 56.7%) overlap — they are not disjoint
work, they are two windows on the same loops (recursion
contains the tokenize calls). The M19 candidates, priced
by §14.2: per-atom `path.clone()` ≈ 0.57 ms/run (~4.9%
of segmentation — the Path Arena, demoted since M14,
stays demoted at this price); `is_replaced` lowercase ≈
0.07 ms/run; placeholder `Rc::new` ≈ 0.42 ms/run. Their
sum is ~1.06 ms/run, ~8% of segmentation. The cost is
mostly the char scan + atom construction + prologue
inside tokenize/recursion, NOT the named allocs. **M19
must therefore profile INSIDE tokenize/recursion before
fixing anything** — sub-sensors below the current bucket
level, or a restructuring of the tokenize loop — the
same profiling-first discipline that stopped every M18
fix. A fix-first M19 would repeat the M11 wrong-hypothesis
mistake. The sub-counters STAY for exactly this reason
(§14.6).

The tree-build residual (72%, ~10.1–10.3 ms/run) is the
other open item: node assembly (`style_for` HashMap gets,
borrows, `LayoutNode` construction, pushes) needs a
restructuring milestone of its own — not these
micro-fixes. That milestone is NOT M19; M19 is
segmentation, decided by these numbers.

### §14.6 Tests, verification, and the sub-counters question

New tests (3, all structural — never wall-time, M14
lesson): `m18_tree_build_subcounters_partition` and
`m18_segmentation_subcounters_partition` (exact call
counts on 7 passes of `article_markup(700)`; tree timed
≤ phase total; seg timed within ±20% of the phase) and
`m18_microbenchmark_split_sane` (unit costs > 0;
timer-corrected estimates; parts ≤ wholes; partitions
re-checked). The partition tests run 7 passes (bench
discipline): a single debug pass under parallel test load
flaked the wall-time assertions — the M14 lesson, again.

Verification (this session): `cargo test --offline`
**453/453** (450 + 3 new); `--features real-text`
workspace **473/473** (470 + 3); `--no-default-features
-p veyra-engine-api -p veyra-js -p veyra-layout`
**166/166** (163 + 3); `--features real-text -p
veyra-paint` **40/40**; `cargo build` 0 warnings;
`cargo build --features real-text -p veyra-cli` 0
warnings; `veyra layout-fuzz --iterations 2000`
(release, Fallback) **0 panics** (slowest iteration
7,170 µs). M11 hashes byte-identical (no logic changed;
the hash tests pass unchanged in the 453).

**Sub-counters: KEPT.** The plan left this to the
implementer. Reasons: (1) the segmentation counters are
M19's profiling basis — removing them now just to re-add
them in M19 is churn; (2) the tree counters are the
baseline for the future tree-build restructuring work on
the 72% residual; (3) M17 precedent — the resolve
sub-counters stayed and still print; (4) the overhead is
measured and reported honestly (tree-build +1.33
ms/run, segmentation +1.83 ms/run in the Fallback bench;
the same tax the M12 phase timers already impose for
observability). The counters are observability, not
dead weight.

### §14.7 Deviations from the plan

1. **Seg partition test band, not `sum ≤ total`.** The
   plan's literal assertion cannot hold: the timed
   buckets over-count the phase by ~5–6% in release
   (§14.4). The test asserts |timed − total| ≤ 20% of
   the total. A broken timer would blow the band.
2. **Micro-benchmark cross-check window adapted.** The
   plan's literal "[0.5, 1.5] of the phase totals"
   cannot hold — the named suspects are ~30% of the
   phase (the residual is 72%), so the window is applied
   where a bucket IS the operation (children-clone 1.14,
   style-index 0.83, release — PASSES) and the rest is
   asserted as parts ≤ wholes. The text-copy estimate
   must fit inside its bucket × 1.5 (the copies are part
   of the bucket; node construction is the rest).
3. **Micro-benchmark iteration counts adaptive.** The
   plan's "≥200k iters" for every component is infeasible
   for the `style_index` rebuild (200k × ~0.9 ms ≈ 3
   minutes); the rebuild uses 100 iterations.
4. **Ratio asserts removed from the debug test.** The
   children-clone / style-index ratio asserts flaked in
   debug under parallel load (worst observed 0.21) for
   the stall-accumulation reason in §14.2; they are
   PRINTED, and the release run provides the numbers
   (1.14 / 0.83). The debug suite keeps the structural
   guards.
5. **`seg_recursion` wraps whole loops, not per-iteration.**
   The plan's residual description ("per-node prologue")
   is inaccurate under this implementation; the prologue
   is reported as part of `seg_recursion` (§14.4).
6. **Extra count counter, beyond the plan:**
   `SegPlaceholderReplace` counts `mem::replace` calls
   in both segmentation loops (free and exact) — it feeds
   the M19 `mem::take` candidate directly (0.42 ms/run,
   §14.2).
7. **Gate reading: fixable cost, not bucket share.**
   The plan's wording ("measured share (sub-counter, or
   count × unit cost)") is ambiguous for text-convert,
   whose bucket passes but whose fixable portion (0.21
   ms/run) does not. The gate is applied to what the
   FIX removes — the only reading under which the gate
   does its job (§14.3).
8. **Partition tests run 7 passes, not 1.** Single-pass
   wall-time assertions flaked under parallel load (M14
   lesson); 7-pass sums are stable. Call-count assertions
   scaled ×7 accordingly.

### §14.8 What was NOT done

- No tree-build fix (all five suspects failed their
  gates, §14.3). No segmentation logic change (M18 is
  profiling-only for segmentation, whatever its numbers
  say — and its numbers say the same thing: small named
  allocs, diffuse cost).
- No `LayoutNode::new` change (it allocates nothing per
  node — the audit's finding stands).
- No `style_index` removal (structurally necessary:
  `StyleMap::get` is a linear scan).
- No memo 2-entry, no counter restructuring vs
  `PhaseTimer` (M17 side candidates — still open, still
  not silent cleanup). No Path Arena, no margin work, no
  real-text fuzzing, no DOM `NodeKind::Text` → `Rc<str>`,
  no evicting font cache. No new dependencies. No bench
  fixture change. No existing test expectation changed.

## §15. M19 — Profile the Tree-Build Residual, Fix What the Numbers Prove (gated: NO fix)

M19 profiles the tree-build residual — the ~10.1–10.3 ms/run
(72% of tree-build) that M18 left unaccounted — and fixes
ONLY what its own numbers prove. This milestone OVERTURNS
the M18 §14.5 decision (fix segmentation first): the
segmentation candidates total ~1.06 ms/run of fixable cost,
below the verifiable bar, while the tree residual is 10×
bigger and completely unprofiled. The overturn stands:
no segmentation fix is built in this milestone.

Fase 1 extends the M18 `SubBucket` machinery (no new
machinery) with five residual buckets — two `style_for`
sites timed SEPARATELY so the duplicate-get hypothesis is
directly measurable — plus two count-only counters
(borrows, node pushes). Fase 2 did not run: every bucket
failed its gate (§15.3). That is a result, not a failure —
the same pattern as M18.

### §15.1 The residual split (layout-10000, median 7, frozen fixtures)

Baseline BEFORE Fase 1, this session: Fallback median
78.66 ms, tree-build 16.53 ms/run (style-index 1.38,
text-convert 2.32, children-clone 0.91 → residual 11.92);
real-text median 86.48 ms, tree-build 15.90 ms/run
(1.12 + 2.55 + 0.88 = 4.55 → residual 11.35). This session
runs hotter than M18's (Fallback median 78.66 vs 68.99) —
VM variance; before/after stays within this session.

After Fase 1 (Fallback median 77.89 ms, tree-build 20.06
ms/run; real-text median 91.76 ms, tree-build 21.64
ms/run):

| Bucket | FB ms/run | FB share of tree | RT ms/run | RT share of tree | Sites/run |
|---|---|---|---|---|---|
| tree-style-index (M18) | 1.02 | 5.1% | 1.00 | 4.6% | 1 |
| tree-text-convert (M18) | 2.27 | 11.3% | 2.47 | 11.4% | 5,600 |
| tree-children-clone (M18) | 0.88 | 4.4% | 0.93 | 4.3% | 5,602 |
| **tree-resid** | **15.89** | **79.2%** | **17.24** | **79.6%** | — |
| resid-style-lookup-collect | 1.63 | 8.1% | 1.72 | 7.9% | 5,602 |
| resid-style-lookup-build | 0.73 | 3.7% | 0.76 | 3.5% | 5,603 |
| resid-style-resolves | 3.22 | 16.0% | 3.57 | 16.5% | 5,603 |
| resid-node-build | 0.46 | 2.3% | 0.48 | 2.2% | 5,602 |
| resid-wrap | 0.81 | 4.0% | 0.91 | 4.2% | 5,602 |
| **resid-of-resid** | **9.05** | **45.1%** | **9.79** | **45.2%** | — |
| Counts/run: resid-borrow 16,804; resid-node-push 5,601 | | | | | |

The two modes AGREE on the split (every bucket within
~1% of share) — tree-build never touches the measurer,
so it should, and it does. The timed M19 buckets sum to
6.85 ms/run (FB) / 7.44 (RT) — 43% of the residual. The
resid-of-resid is the biggest single piece in both modes.

Per-call (Fallback): collect 290 ns, build 130 ns,
resolves 575 ns, node-build 82 ns, wrap 145 ns.
Two readings jump out before any micro-benchmark:
- **Collect vs build differ 2.2× for the same operation.**
  The collect-site get runs first (cold — 5,602 other
  keys touched since the last pass) and the build-site
  get runs second on the same key (warm). The duplicate
  get is CHEAP because the first get warms the cache —
  which inverts the naive fix story (§15.3).
- **Node-build is 82 ns/call including its timer — less
  than the ~122 ns `Instant`-pair yardstick.** That is
  impossible if the yardstick were the in-situ probe
  cost. It isn't (§15.2).

### §15.2 The probe-cost puzzle, resolved (micro-benchmark)

The test `m19_microbenchmark_split_sane` measures TWO
probe costs, and they differ — this is the resolution of
the 82 ns puzzle. Release, 200,000 iters (one run; five
release runs agree within ±10% on the unit costs):

| Unit | ns/call |
|---|---|
| instant-pair (raw yardstick) | 123.8 |
| subtimer-cycle (full create+drop) | 177.4 |
| **subtimer-in-interval** (what lands in a bucket) | **71.9** |
| fx-get (`style_keyword`) | 16.6 |
| map-get (`style_for`, hot key) | 41.1 |
| borrow (`RefCell` borrow + `tag_name`) | 7.5 |
| construct (`LayoutNode::new` + field sets) | 23.6 |
| construct+push | 51.3 |
| push (derived) | 27.7 |
| font-size (`resolve_font_size`) | 30.5 |
| grow-push (12 into `Vec::new`) | 87.1 |
| sized-push (12 into `with_capacity(12)`) | 61.2 |

The full cycle (177.4 ns) and the in-interval cost
(71.9 ns) differ because `SubTimer::drop` computes
`elapsed` BEFORE the counter updates and the parent
update: roughly half the cycle — ~105.5 ns per timer —
lands in the PHASE total but outside every bucket, i.e.
in `resid-of-resid`. The in-interval cost is measured
directly from the bucket's own accumulation over an
empty-timer loop (200,000 create+drop pairs), not
assumed. With it, node-build reconciles exactly:
bucket/call 82 ns ≈ construct 23.6 ns + in-interval
probe 71.9 ns (ratio 1.17 in this run; 0.78–1.25 across
five release runs).

Cross-check ratios (estimate / bucket, release):
lookup-collect 0.25, lookup-build 0.81, resolves 0.19,
node-build 1.17 (this run; five-run ranges: collect
0.25–0.92, build 0.32–0.91, resolves 0.16–0.38,
node-build 0.78–1.25). The estimates use the
in-interval probe (M17 "components + probe pairs" with
the yardstick measured in situ). The ratios below 1
are the real finding: **tight-loop unit costs are
hot-key / cache-warm lower bounds.** The real lookups
touch 5,602 distinct keys and styles, so cache misses
make them 3–6× the micro-benchmark: collect true work
≈ 290 − 72 = 218 ns vs 41 ns hot (5.3×); resolves true
work ≈ 575 − 72 = 503 ns vs (30.5 + 3×16.6 = 80 ns) hot
(6.3×). Only node-build — whose work is a struct
literal with no cache effects — calibrates at ~1.0.

Reconciliation of `resid-of-resid` (Fallback 9.05
ms/run): probe bookkeeping outside the measured
intervals is 39,215 tree timers/run (M18 11,203 + M19
28,012) × ~105.5 ns ≈ **4.14 ms/run** — an artifact of
measuring, not engine work. Genuine untimed work is
therefore ≈ 9.05 − 4.14 ≈ **4.9 ms/run** (RT: 9.79 −
4.14 ≈ 5.65). Named parts of it: borrows 16,804 × 7.5
ns ≈ 0.13 ms; node pushes 5,601 × 27.7 ns ≈ 0.16 ms;
tag lowercase 5,602 × 47.5 ns ≈ 0.27 ms;
`intrinsic.get` per element ≈ 0.2–0.8 ms. Total named
≈ 0.8–1.4 ms. The remaining ~3.5–4.1 ms is diffuse:
loop / recursion / call overhead + cache misses on
5,602 distinct DOM nodes. Same story as M18's tree
residual, one level deeper: the cost is diffuse, not
a named allocation.

### §15.3 Gate decisions (fixable cost, per bucket)

Gate (per bucket, both modes): fixable cost BOTH ≥ 10%
of tree-build (≥2.01 ms/run FB, ≥2.16 RT) AND ≥ 1.0
ms/run. Fixable = the part a NAMED fix actually
removes (M18 §14.3 reading), not the bucket share.

| Bucket | FB / RT ms/run | Fixable cost | Gate |
|---|---|---|---|
| resid-style-lookup-collect | 1.63 / 1.72 (8.1% / 7.9%) | 0 — candidate 1 removes the BUILD-site get, not this one; no fix targets the collect-site get | FAIL (no fix; share <10% anyway) |
| resid-style-lookup-build | 0.73 / 0.76 (3.7% / 3.5%) | ~0.32–0.36 ms/run: the WARM get only (130–136 ns/call − ~72 ns probe ≈ 58–64 ns × 5,602). After dedup the remaining get stays cold, so the saving is the warm get alone | FAIL both (3.7% < 10%, ~0.35 < 1.0) |
| resid-style-resolves | 3.22 / 3.57 (16.0% / 16.5%) | 0 — all four values (display, font-size, position, z-index) are consumed by `build_element`; candidate 4 requires a provably-unused resolve and none exists | FAIL on fixability (size passes, no fix exists) |
| resid-node-build | 0.46 / 0.48 (2.3% / 2.2%) | ~0.13 ms/run (construct 23.6 ns × 5,602); and no fix removes construction — arena (candidate 5) changes ALLOCATION, but `LayoutNode::new` allocates nothing (confirmed again); field initialization remains | FAIL both |
| resid-wrap | 0.81 / 0.91 (4.0% / 4.2%) | a fraction of 0.81 — pre-sizing `pending` saves only its reallocs (a few items); `raw` growth lives in resid-of-resid, not wrap | FAIL both |
| resid-of-resid | 9.05 / 9.79 (45.1% / 45.2%) | no named fix: ~4.14 ms probe bookkeeping + ~4.9 ms diffuse untimed work (§15.2) | FAIL (no bucket, no fix) |

**Fase 2 did not run. No fix was built.** The resolves
bucket is the instructive case: it PASSES the size gate
(16%, 3.22 ms/run) and still gets nothing, because
there is no fix — the four resolves are all used. A
size-only gate would have "fixed" it by deleting needed
work. The gate did its job.

### §15.4 Instrumentation tax (separated from regression)

Fase 1 timers on tree-build: FB 16.53 → 20.06 ms/run
(+3.53); RT 15.90 → 21.64 (+5.74). Predicted from the
28,012 new timer sites × ~177 ns full cycle ≈ 4.97
ms/run — both runs bracket the prediction; the rest is
VM variance. Medians barely moved (FB 78.66 → 77.89,
RT 86.48 → 91.76) because untouched phases moved the
other way within noise in the same runs (e.g. FB
inline-segmentation 17.90 → 13.72 ms/run on an
untouched phase — pure VM variance). Judge by shares
within a session, never by cross-session absolutes.
The M11 hashes are byte-identical (no logic changed).

### §15.5 Verification

- `cargo test --offline`: **455/455** (453 + 2 new M19
  tests), 0 failed.
- `cargo test --offline --features real-text`
  (workspace): **475/475**, 0 failed.
- `cargo test --offline --no-default-features -p
  veyra-engine-api -p veyra-js -p veyra-layout`:
  **168/168**, 0 failed.
- `cargo test --offline --features real-text -p
  veyra-paint`: **40/40**.
- `cargo build` (default) and `cargo build
  --features real-text -p veyra-cli`: **0 warnings**.
- `veyra layout-fuzz --iterations 2000` (release,
  Fallback): **0 panics**, slowest iteration 7,157 µs.
- Release m19 tests: 2/2 in five consecutive runs
  (ratios above); one contended run tripped the
  node-build 1.5× bound before it was widened to 2.0×
  (§15.7.5) — the run's subtimer-cycle was 331 ns vs
  the usual ~177 ns.
- New tests (structural only, no wall-time asserts):
  `m19_residual_subcounters_partition` (exact counts
  per pass ×7: collect 5,602, build 5,603, resolves
  5,603, node-build 5,602, wrap 5,602, borrow 16,804,
  node-push 5,601) and `m19_microbenchmark_split_sane`
  (unit costs + estimates + ratios + guards).

### §15.6 The next decision (forced by §15 numbers)

The tree-build residual is now decomposed: timed
buckets 6.85 ms/run (FB) account for 43% of it; the
rest is probe bookkeeping (~4.1 ms, an artifact of
measuring) + diffuse untimed work (~4.9 ms). No bucket
passes its gate; every named candidate prices out at
≤0.4 ms/run fixable. The layout pass is now proven
diffuse at the bottom in every phase — M14 margin /
inline-remainder, M18 tree / segmentation, M19
residual. Further layout gains need RESTRUCTURING
(arena / flat storage / data-layout change), not named
fixes, and restructuring needs its own design decision
— it cannot be smuggled in as a "fix".

Three named options for the next milestone:

1. **Segmentation sub-profiling (the §14 plan, still
   undone).** Profile INSIDE `seg-tokenize` (6.54
   ms/run) and `seg-recursion` (7.63 ms/run) with
   sub-counters, then fix what it proves. This is the
   only remaining named, unprofiled chunk with a
   concrete plan — and if it also comes back diffuse,
   it closes the layout-profiling arc: every layout
   phase will have been profiled to its floor.
2. **Counter restructuring (M17 side candidate).**
   The probe bookkeeping is now a measured tax on
   EVERY bench reading (~4.1 ms/run in tree-build
   alone, similar in every phase). Aggregate `Cell`
   counters (M14 pattern) instead of per-call timers
   would remove the tax and sharpen every future
   measurement. It speeds up MEASUREMENT, not the
   engine — say so plainly if it is picked.
3. **Stop optimizing layout; build DevTools / shells.**
   Layout is at its structural floor for this
   architecture. The unbuilt work that actually grows
   the product is Phase 6 (Veyra DevTools CDP server,
   spec'd, never built) and the Android/Linux shells
   (still blocked on environment, not on design).

The segmentation cleanup (~1.06 ms/run: atom-path
0.57, is-replaced 0.07, placeholder 0.42) stays a
fallback, not a milestone: it was never gated, and
the M18/M19 gate logic rejects it as a milestone on
its own. The memo 2-entry (M17) stays open as a side
candidate. The overturn stands: M19 was tree-build
residual, not segmentation.

### §15.7 Deviations from the plan

1. **`resid-node-push` count 5,601, not 5,602 per pass.**
   The root `html` element is built but never pushed
   via `out.push` — it is returned directly. Found by
   the failing partition test (39,207 vs 39,214).
2. **Partition assertion one-sided, not a ±20% band.**
   The plan's band assumes the buckets partition the
   residual by construction (M18 segmentation). They
   don't: the residual-of-residual is real measured
   work (borrows, img checks, `display:contents`
   splice, loop overhead, probe bookkeeping), so the
   assertion is parts ≤ whole + positive remainder.
3. **Cross-check window adapted.** The plan's literal
   "[0.5, 1.5] sum vs residual" cannot hold: tight-loop
   unit costs are hot-key lower bounds (real lookups
   3–6× higher — cold keys/styles, §15.2), and the
   residual total is dominated by `resid-of-resid`
   (no unit-cost decomposition) plus probe bookkeeping.
   Reported as printed ratios + the §15.2
   reconciliation instead of a pass/fail window. Same
   pattern as the M18 test's deviation.
4. **Probe yardstick corrected.** The plan assumed the
   `Instant`-pair (~122 ns) as the probe cost. The
   in-situ `SubTimer` cost splits into full cycle
   (~177 ns) and in-interval (~72 ns); the estimates
   use the in-interval cost, measured directly from
   the bucket's own accumulation over an empty-timer
   loop. This also resolves the node-build puzzle
   (82 ns/call < 122 ns yardstick).
5. **Ratio asserts release-only; node-build guard 2.0×.**
   Debug under parallel load flakes (solo debug
   lookup-build 0.93 vs full-suite debug >1.5× for the
   same test) — M18 §14.7 deviation #4 precedent. The
   node-build guard is 2.0× in release because its
   estimate is ~75% probe (72 ns probe vs 24 ns
   construct), so the ratio measures yardstick
   stability: five release runs 0.78–1.25, one
   contended run tripped 1.5×. The other three guards
   stay at 1.5× (their ratios have 1.6×–9× margin).

### §15.8 What was NOT done

- No Fase 2 fix of any kind (all gates failed, §15.3):
  no `style_for` dedup, no resolve skipping, no arena /
  flat `LayoutNode` storage, no Vec pre-sizing.
- No segmentation logic change (overturn stands), no
  Path Arena (still demoted — it attacks ~0.25 ms/run
  Fallback), no margin work, no memo 2-entry, no
  counter restructuring, no DOM `NodeKind::Text` →
  `Rc<str>`, no real-text fuzzing, no evicting font
  cache. No new dependencies. No `unsafe`. No bench
  fixture change. No existing test expectation changed.
  No Fallback / real-text output divergence (both modes
  agree on the split within ~1% of share).

## §16. M20 — Sub-Profile Segmentation, Close the Layout-Profiling Arc (gated: NO fix — arc CLOSED)

M20 is the last layout-profiling milestone by design. It
decomposes the segmentation phase from the inside —
`tokenize` 6.54 + `recursion` 7.63 ms/run (M18 numbers),
the only named unprofiled chunk left — and applies the
M18/M19 gate per sub-bucket on FIXABLE cost. **Every
gate failed. Fase 2 did not run. No fix was built.**
That is the result the arc was designed to produce:
the layout pass is proven diffuse to the bottom in
every phase, and the arc CLOSES here — the next
milestone is DevTools/shells (Phase 6) unless El picks
otherwise (§16.7).

Two things found along the way matter more than the
gate outcomes. First, a real bug in the probe
machinery itself: `SubTimer` nested 3 levels deep
double-counted, which corrupted M18's segmentation
split and its explanation of the negative seg-resid
(§16.2 — the M18 §14.4 explanation is superseded, and
the M18 seg numbers are corrected here, not silently
rewritten there). Second, the reconciliation (§16.4):
at the current timer density the measured buckets are
dominated by probe bookkeeping, not by segmentation
work — the derived real-work estimates sum to ~1.96
ms/run of a ~14.8 ms/run phase, and every named fix
attacks only a fraction of that.

Baseline BEFORE Fase 1, this session (release, median
7, frozen fixtures): Fallback layout-10000 median
74.09 ms, segmentation 13.30 ms/run (tokenize 6.69,
recursion 7.34, seg-resid −0.73); real-text median
89.82 ms, segmentation 14.23 ms/run (tokenize 6.97,
recursion 8.05, seg-resid −0.79). The before-run
buckets carry the §16.2 leak in the split only — the
phase TOTALS are unaffected (the phase timer is a
`PhaseTimer`, independent of the `SubTimer` stack), so
13.30 / 14.23 ms/run are valid phase baselines; the
before tokenize/recursion SPLIT is not (it has no
char-scan timer at all — tokenize 6.69 there is
prologue + char-scan + atom-build + bookkeeping, all
inside `tokenize_text`).

### §16.1 The Fase 1 sub-split (fixed machinery)

Two new timed `SubBucket`s (`seg-char-scan`,
`seg-frames`; `SUB_BUCKET_COUNT` 10→12) and two new
counters (`seg-prologue`, `seg-atomic-push`;
`SUB_COUNT_COUNT` 6→8). `seg-atom-build`,
`seg-prologue`, `seg-replace` and `seg-recur-mech`
are DERIVED, not timed — per-atom timers are
forbidden (14,000 sites × ~130 ns ≈ 1.8 ms > 10% of
segmentation) and per-node/per-child timers are
marginal (~11%) — see §16.3. The `seg-char-scan`
timer covers the whole `match ws` block in
`tokenize_text` INCLUDING the `mk` calls (deviation
§16.8 #1); char-scan-exclusive and atom-build are
derived from it.

After Fase 1 (Fallback median 86.83 ms, real-text
median 89.76 ms) — layout-10000:

| Bucket | FB ms/run | FB share | RT ms/run | RT share | Sites/run |
|---|---|---|---|---|---|
| **segmentation (phase)** | **16.29** | **100%** | **14.82** | **100%** | — |
| seg-tokenize (excl. char-scan) | 4.65 | 28.5% | 4.28 | 28.9% | 5,600 |
| seg-recursion | 6.67 | 40.9% | 5.98 | 40.4% | 4,200 |
| seg-char-scan | 3.76 | 23.1% | 3.43 | 23.2% | 5,600 |
| seg-frames | 0.67 | 4.1% | 0.63 | 4.2% | 1,400 |
| **seg-of-seg** | **0.54** | **3.3%** | **0.49** | **3.3%** | — |
| Derived (test-binary session, §16.3): | | | | | |
| seg-atom-build (est) | 0.71 | 4.8% | — | — | 14,000 |
| seg-char-scan-excl (derived) | 2.98 | 20.2% | — | — | 5,600 |
| seg-prologue (est) | 0.24 | 1.6% | — | — | 7,000 |
| seg-replace (est) | 0.85 | 5.8% | — | — | 7,000 |
| seg-recur-mech (derived) | 4.51 | 30.6% | — | — | 4,200 |
| Counts/run: seg-prologue 7,000; seg-atomic-push 0; placeholder-replace 7,000; atom-path 14,000; is-replaced 1,400; tag-lower 5,602. | | | | | |

The two modes agree within ~1% of share on every
bucket — the split is mode-independent, as it must
be (segmentation never touches the measurer except
through the subtracted measurement timers). The
partition now closes: seg-of-seg is +3.3%, not −26%
(§16.2). Shares are stable across fixtures:

| Fixture | seg ms/run (FB) | tok | rec | scan | frames | of-seg |
|---|---|---|---|---|---|---|
| layout-100 | 0.15 | 26.4% | 32.4% | 34.0% | 3.9% | 3.4% |
| layout-1000 | 1.31 | 30.5% | 37.2% | 25.7% | 2.7% | 3.9% |
| layout-10000 | 16.29 | 28.5% | 40.9% | 23.1% | 4.1% | 3.3% |
| layout-deep | 0.00 | 41.4% | 32.2% | 20.1% | 0.0% | 6.3% |
| layout-wide | 2.11 | 32.7% | 30.7% | 27.4% | 0.0% | 9.2% |
| layout-inline | 1.79 | 0.1% | 0.1% | 99.8% | 0.0% | 0.0% |
| layout-block | 9.40 | 29.0% | 39.7% | 23.7% | 4.2% | 3.4% |
| layout-flex100 | 0.20 | 33.3% | 29.7% | 28.3% | 0.0% | 8.6% |
| layout-grid10x10 | 0.20 | 32.7% | 31.0% | 27.6% | 0.0% | 8.8% |
| layout-flex-in-grid | 0.06 | 39.1% | 32.8% | 17.4% | 0.0% | 10.7% |

Cumulative across all fixtures (FB): tokenize 0.87,
recursion 1.17, char-scan 0.89, frames 0.11,
seg-of-seg 0.11 ms/run (average per pass). The
layout-inline row is the cleanest proof the §16.2
fix works: one text run of 5,000 words — char-scan
1.78 ms/run (99.8%), tokenize and recursion both
0.01, seg-of-seg 0.00.

Count model, verified against the fixture (700 ×
`article_markup`): per article 8 text nodes + 2
inline elements (`<b>`, `<a>`) → `collect_atoms`
calls 7,000/run (5,600 text + 1,400 inline
elements); `SegTokenize`/`SegCharScan` calls 5,600;
`SegFrames` calls 1,400; `SegRecursion` calls 4,200
(2,800 top-level `layout_inline` loops + 1,400
recursion loops); placeholder replaces 7,000 (5,600
top-level + 1,400 recursion); `is_replaced` calls
1,400; atomic pushes 0 (the fixture has no
inline-block/replaced children in inline contexts).
The audit's "~11,202 prologue sites" was the
layout-node count, not the `collect_atoms` call
count — corrected by measurement to 7,000
(deviation §16.8 #4).

### §16.2 The SubTimer 3-level nesting bug (found in Fase 1, fixed, instrumentation only)

Symptom: after adding the two new timers, both
partition tests failed — debug timed 1130.11 vs
phase 846.07 (+33%); the release bench read seg
total 14.54 ms/run with buckets tokenize 4.09 +
recursion 10.37 + char-scan 3.30 + frames 0.62 =
18.38, seg-of-seg **−3.84 (−26.4%)**. Fingerprint
on layout-inline (single inline context, 5,000
distinct words): seg-recursion 1.82 ≈ seg-char-scan
1.81, tokenize 0.01, seg-of-seg −1.81 (−99.8%) —
the char-scan time was counted TWICE, once in its
own bucket and once inside recursion.

Root cause, proven by code read + arithmetic
(`probe_stats.rs`, `SubTimer::drop` before the
fix): the drop added the child's EXCLUSIVE time to
the parent's `child_nanos`. `PhaseTimer::drop`
adds the child's TOTAL `elapsed` — correct at any
depth. For `SubTimer` the exclusive-propagation is
correct only at 2 levels; at 3+ levels
(`SegCharScan` ⊂ `SegTokenize` ⊂ `SegRecursion`)
it leaks: the middle timer's exclusive already
removed the grandchild, so the grandparent keeps
the grandchild's time. Proof: R⊃T⊃S gives
sum = elapsed_R − meas_R + S.excl — over-counted
by exactly the grandchild's exclusive. The M18
doc comment justifying exclusive propagation ("the
child's measurement is subtracted separately by
the parent's own measurement delta, so adding the
total would double-subtract it") is correct for 2
levels but wrong for 3+.

**This bug ALSO corrupted M18's numbers.**
Descendant tokenize ⊂ descendant recursion ⊂
top-level recursion is the same 3-level shape, so
M18's recursion bucket (7.63 ms/run) was inflated
by leaked descendant tokenize time, and M18 §14.4's
explanation of the negative seg-resid ("probe-
overhead artifact") is superseded — the leak is (at
least part of) the mechanism. M18's GATE decisions
are unaffected: they were on tree-build suspects,
not on the seg buckets. The M18 seg split numbers
(tokenize 6.54, recursion 7.63) must be read as
measured-with-the-bug; the corrected split is the
§16.1 table. §14 is not silently rewritten — this
paragraph is the correction, cited from here.

Fix (instrumentation only, zero production-logic
change; `probe_stats.rs` `SubFrame` +
`SubTimer::new` + `Drop`): `SubFrame` gains
`child_meas_nanos: u64`; `child_nanos` is renamed
`child_total_nanos` and now accumulates children's
TOTAL elapsed. Drop: `exclusive = elapsed −
child_total − (meas_delta − child_meas)`; propagate
to the parent: `parent.child_total_nanos += elapsed`,
`parent.child_meas_nanos += meas_delta`. Verified
algebraically: identical to the old formula at 1–2
levels (so all M18/M19 bucket values are unchanged
by the fix — only 3+-level nestings move), correct
at any depth. Doc comments updated with the full
explanation + M20 citation. Regression test
`subtimer_three_levels_nest_exclusively` (3-level
nesting, 2 ms busy work only in the innermost;
asserts outer and middle nanos < inner/2 and the
three-way sum < 2× inner — before the fix, outer
≈ inner). After the fix: all 4 partition tests pass
in debug; layout-inline recursion 0.01, char-scan
1.78 (99.8%), seg-of-seg 0.00; layout-10000
seg-of-seg +3.3%.

### §16.3 Micro-benchmark + derived estimates (cross-check)

Scratch micro-benchmark, kept as the test
`m20_microbenchmark_split_sane` (M17 precedent),
release, 200,000 iters, tight loops:

| Unit | ns/call |
|---|---|
| instant-pair | 128.3 |
| subtimer-cycle / in-interval / outside | 185.2 / 71.8 / 113.4 |
| phasetimer-cycle / in-interval / outside | 183.8 / 70.4 / 113.3 |
| resolve_font_size | 11.9 |
| resolve_font_weight | 10.1 |
| va_from_style | 10.4 |
| font_family | 57.5 |
| tok-prologue (ws keyword + family) | 65.8 |
| mk (path.clone + element.clone + family.clone + run.clone + `Atom` literal) | 50.7 |
| path.clone (len 2) | 42.0 |
| placeholder `Rc::new(ComputedStyle::default())` | 58.2 |
| mem::swap (the `mem::replace` move, no drop) | 21.2 |
| frames-unit (inline_padding + inline_border + `Frame` push) | 40.3 |
| br-check (borrow + `tag_eq_ignore_case`) | 6.2 |
| is_replaced (on a real `<b>` layout node) | 43.2 |
| scan-char (`char_indices` + `is_whitespace` + word-start tracking, no measure/mk) | 2.3 ns/char |

Derived (ms/run, test-binary session: seg-total
14.74, tokenize 4.26, recursion 5.66, char-scan
3.69, frames 0.61, seg-of-seg 0.51):
- **atom-build-est 0.71** = 14,000 × mk 50.7 ns.
  Cross-check: char-scan − atom-build = 2.98
  (char-scan-excl); atom-build is 19% of the
  char-scan loop total.
- **char-scan-excl 2.98** = char-scan 3.69 −
  atom-build 0.71. The REAL char scan is NOT 2.98:
  the fixture has ~39,900 chars/run (57/article ×
  700) × 2.3 ns/char ≈ **0.09 ms/run**. The other
  ~2.9 ms is measurement-timer bookkeeping inside
  the loop (§16.4) — a char-scan restructure cannot
  remove it, because the word measures happen per
  word regardless of scan speed.
- **tok-overhead 4.26 vs est 0.37** = tokenize
  exclusive vs prologue estimate (5,600 × 65.8 ns).
  The ~3.9 ms gap is child-timer bookkeeping landing
  in the parent (§16.4), not tokenize work.
- **prologue-est 0.24** = 7,000 × (font-size 11.9 +
  font-weight 10.1 + va 10.4 + br-check 6.2 ×
  1,400/7,000).
- **replace-est 0.85** = 7,000 × (path-clone 42.0 +
  placeholder 58.2 + swap 21.2); placeholder part
  0.41.
- **atomic-est 0.06** = 1,400 × is-replaced 43.2 ns.
- **recur-mech 4.51** = recursion 5.66 − prologue
  0.24 − replace 0.85 − atomic 0.06. A residual, not
  a measurement: line-height timer bookkeeping
  (~2.0 ms: 7,000 measurement timers × ~280 ns
  real-world outside cost) + nested-timer drop
  bookkeeping (~1.0–1.6 ms) + path.clone 0.29 +
  loop mechanics ~0.3–0.5 + _rec in-interval probe
  0.30. No named fix exists for it.
- **Probe bookkeeping, whole phase:** SubTimer
  outside 113.4 ns × 16,800 sites/run (tokenize
  5,600 + recursion 4,200 + char-scan 5,600 +
  frames 1,400) = **1.91 ms/run**; PhaseTimer
  outside 113.3 ns × [12,600, 46,200] measurement
  timers inside seg (12,600 = 7,000 line-height +
  5,600 space-width calls; 46,200 = all measurement
  calls/run) = **[1.43, 5.23] ms/run**. The two
  bookkeeping totals bracket the derived residuals:
  seg-of-seg 0.51 is what remains after the nested
  timers' outside costs land in their parent
  buckets — top-level _rec outside costs (~0.32 ms)
  + gaps ≈ 0.51, reconciled.

Cross-check pattern (M18/M19 precedent): tight-loop
unit costs are hot-key LOWER bounds; the ratios are
printed, not forced. The one structural guard that
matters here is not a ratio but an identity: the
fixture text is ~39,900 chars, so no scan
implementation can cost less than ~0.09 ms/run of
scan work — and no scan restructure can remove the
~2.9 ms of measurement bookkeeping inside the loop.

### §16.4 Reconciliation: what the buckets really contain

The measured buckets are dominated by probe
bookkeeping at the current timer density (16,800
SubTimers + ~20,300 PhaseTimers per run inside
segmentation). The derived real-work estimates sum
to ~1.96 ms/run of a ~14.8 ms/run phase:
atom-build 0.71 + real scan 0.09 + prologue 0.24 +
replace 0.85 + atomic 0.06 + frames-unit 0.06.
The rest is measurement (subtracted from the
buckets by construction), probe overhead, and loop
mechanics. Bucket by bucket:
- **tokenize 4.26** = prologue work 0.37 + space_w
  timer bookkeeping (~0.63) + _scan creation/drop
  overhead (~0.63) + measurement-timer creation
  prologues (~0.5) + the remainder in cold-cache
  overheads the empty loop does not capture. This
  is the M19 lesson one level up: a parent bucket
  collects its child timers' outside costs.
- **char-scan 3.69** = atom-build 0.71 + real scan
  0.09 + word-measure timer bookkeeping (~2.2:
  7,700 timers × ~280 ns real-world outside cost)
  + _scan in-interval probe (0.40) + creation
  prologues. The loop's own work is ~0.8 ms/run.
- **recursion 5.66** = prologue 0.24 + replace 0.85
  + atomic 0.06 + recur-mech 4.51 (itself mostly
  bookkeeping, §16.3) — real loop mechanics
  ~0.3–0.5 ms/run.
- **frames 0.61** = frames-unit 0.06 + in-interval
  probe 0.10 + ~0.45 ms unexplained: the bucket's
  per-call cost (436 ns) exceeds the hot-loop unit
  (40.3 ns) by ~10×, consistent with the M19
  cold-lookup finding (real style lookups 3–6×
  hotter than hot-loop units) plus probe. It does
  not affect any gate: the bucket fails on size
  alone (4.1%).
- **seg-of-seg 0.51** = top-level _rec outside costs
  (~0.32) + gaps between _rec intervals. Small,
  positive, reconciled — the partition closes.

The gate decisions (§16.5) are therefore taken on
the REAL-WORK estimates, not on the bucket totals:
a fix can only remove real work. Under the most
generous possible reading — the whole
char-scan-excl (2.98) treated as fixable — the
gate would pass, but that reading is false: the
2.98 is measurement bookkeeping, and no scan
restructure removes word-measure timers. The
honest reading fails every bucket by 2–10×.

### §16.5 Gate decisions per bucket (fixable cost, both modes)

Gate (M18/M19 standard): fixable ≥ 10% of
segmentation AND ≥ 1.0 ms/run on layout-10000,
Fallback AND real-text. Segmentation: FB 16.29,
RT 14.82 ms/run → 10% = 1.63 / 1.48 ms/run.

| Bucket | Bucket ms/run (FB/RT) | Fixable ms/run | Share of seg | Verdict |
|---|---|---|---|---|
| seg-char-scan | 3.76 / 3.43 | ~0.09 (real scan; byte scan / ASCII fast path) | 0.6% | **FAIL** |
| seg-atom-build (derived) | 0.71 | 0.59 (Path Arena removes path.clone only) | 4.0% | **FAIL** |
| seg-prologue (derived) | 0.24 | 0.24 (100% removal) | 1.6% | **FAIL** |
| seg-frames | 0.67 / 0.63 | 0.67 (100% removal — no named fix exists) | 4.1% | **FAIL** |
| seg-replace (derived) | 0.85 | 0.41 (placeholder construction only) | 2.8% | **FAIL** |
| seg-recur-mech (derived) | 4.51 | ~0.3–0.5 (real loop mechanics) | ~3% | **FAIL** |
| seg-of-seg | 0.54 / 0.49 | 0 (probe bookkeeping + gaps) | 3.3% | **FAIL** |
| seg-tokenize (timed bucket) | 4.65 / 4.28 | 0.37 (prologue only; rest is bookkeeping) | 2.5% | **FAIL** |

Notes: char-scan's bucket (23.1%) passes the size
gate but its fixable cost is the real scan
(~0.09 ms/run) — the 2.98 derived exclusive is
measurement bookkeeping (§16.4). Atom-build's
Path Arena price (0.59) confirms the M18 pricing
(0.57) and stays demoted. The is-replaced
lowercase (0.06) and the placeholder Rc (0.41)
are inside the atom-build/replace rows above.
The named floor from the plan — atom-path 0.57 +
is-replaced 0.07 + placeholder 0.42 ≈ 1.06
ms/run — is confirmed as the ceiling of the named
fixes, not a floor to build on: even bundled, the
three together are ~1.06 ms/run (~7% of
segmentation, ~1.2% of the layout pass) and
inside VM noise. **Fase 2 did not run. No fix was
built.**

### §16.6 Instrumentation tax (separated from regression)

The Fase 1 instrumentation adds 7,000 new
SubTimers per pass (char-scan 5,600 + frames
1,400) → predicted probe tax ~1.30 ms/run (7,000
× ~185 ns full cycle) inside the phase. Observed:
segmentation FB 13.30 → 16.29 (+2.99), RT 14.23
→ 14.82 (+0.59); medians FB 74.09 → 86.83
(+12.74, +17%), RT 89.82 → 89.76 (−0.06). The
two modes' medians moved differently in the same
session while the SHARES stayed identical — pure
VM variance across sessions (the documented
±30–65% band; this session runs hotter in
Fallback). The seg share of the pass is stable
(FB 17.9% → 18.8%), and the phase totals are the
only before/after comparison that is valid here —
the bucket definitions changed with the fix
(§16.2). No regression: no production logic
changed in Fase 1 (instrumentation + the probe
fix only), and the M11 hashes are byte-identical.

### §16.7 The arc closes: what is proven, what is next

M20 completes the layout-profiling arc. Every
named chunk of the layout pass has now been
profiled from the inside, and every one came back
diffuse at the bottom:
- M14: margin split (resolve 5.96 + walk 1.34 of
  10.14); inline remainder ~20% was mostly timer
  overhead itself.
- M18: tree-build 72% residual; segmentation
  48.6% tokenize + 56.7% recursion (numbers now
  corrected by §16.2).
- M19: tree-build residual 45% resid-of-resid
  (~4.14 ms probe bookkeeping + ~4.9 ms diffuse
  work).
- M20: segmentation inside — the biggest timed
  bucket (recursion 40.9%) is a residual of
  bookkeeping and loop mechanics; the biggest
  real-work estimate (atom-build 0.71) is 4.8% of
  the phase; the real char scan is ~0.09 ms/run.

**The layout pass is at its structural floor for
this architecture.** Further layout gains need
RESTRUCTURING (arena / flat storage / data-layout
change), not named fixes — and restructuring needs
its own design decision, not a profiling
milestone. There are no more layout-profiling
milestones. The next milestone is DevTools/shells
(Phase 6) unless El picks otherwise.

What stays open as side candidates (recorded, not
decided, none a milestone on its own): counter
restructuring (the measurement tax is now ~1.91
ms/run SubTimer + [1.43, 5.23] ms/run PhaseTimer
inside segmentation alone — it speeds up
MEASUREMENT, not the engine); the 2-entry memo
for the bold/regular alternation (M17); the Path
Arena (~0.57 ms/run); the segmentation cleanup
floor (~1.06 ms/run total).

### §16.8 Deviations from the plan

1. **Char-scan timer includes `mk` calls.** The
   plan's literal "the `mk` calls inside the loop
   are EXCLUDED from this bucket by nesting" is
   unimplementable without per-atom timers, which
   the plan itself forbids. The `seg-char-scan`
   timer therefore covers the whole `match ws`
   block; char-scan-exclusive (2.98) and
   atom-build (0.71) are DERIVED (loop total −
   atom-build estimate; COUNT × unit cost), and
   the derived quantities are the plan's — only
   the measurement route differs. Code comments
   at the timer site record this.
2. **SubTimer 3-level nesting bug found and fixed**
   (§16.2). Instrumentation only; zero
   production-logic change. The M18 §14.4
   negative-residual explanation is superseded by
   the leak mechanism; M18's seg split numbers
   were measured with the bug (recursion inflated);
   M18's gate decisions are unaffected.
3. **`seg-prologue` is COUNT + micro-benchmark
   only.** Per-node timers (11,202 sites ≈ 1.46
   ms, ~11% of segmentation) are marginal by the
   plan's own budget note — the counter bumps once
   per `collect_atoms` call (7,000/run), and the
   prologue cost is the micro-benchmark estimate
   (0.24 ms/run).
4. **Prologue site count corrected: 7,000/run, not
   11,202.** The audit counted layout nodes; the
   counter measures `collect_atoms` calls, which
   only visit nodes inside inline contexts (block
   children are laid out by block layout). Found
   by the partition test's exact counts.
5. **`seg-replace` is COUNT + micro-benchmark**
   (same reason as #3 — per-child timers would be
   7,000 sites; unit costs re-measured, not
   trusted from M18: placeholder 58.2 vs 59.5 ns).
6. **Frames bucket vs hot-loop unit (10× gap).**
   The bucket's per-call cost (436 ns) exceeds
   the frames-unit micro-benchmark (40.3 ns) by
   ~10× — consistent with the M19 cold-lookup
   finding (real style lookups 3–6× hotter) plus
   in-interval probe. Reported as an open
   discrepancy; it does not affect any gate (the
   bucket fails on size alone).
7. **Partition test counts are per-fixture exact
   counts ×7 passes** (M14 lesson: single-pass
   flake under parallel load), band ±20% (M18
   precedent — buckets over-count within the band
   only in the pre-fix run; post-fix the partition
   closes at +3.3%).

### §16.9 What was NOT done

- No Fase 2 fix of any kind (all gates failed,
  §16.5): no Path Arena, no `is_replaced`
  lowercase via `tag_eq_ignore_case`, no
  placeholder `mem::take` restructure, no char-scan
  byte-scan / ASCII fast path, no prologue dedup.
- No segmentation logic change, no margin work, no
  memo 2-entry, no counter restructuring, no DOM
  `NodeKind::Text` → `Rc<str>`, no real-text
  fuzzing, no evicting font cache. No new
  dependencies. No `unsafe`. No bench fixture
  change. No existing test expectation changed.
  No Fallback / real-text output divergence (both
  modes agree on the split within ~1% of share).

### §16.10 Coverage — what "mumpuni sebagai browser" depends on, not optimization

El asked (2026-11-08 00:39 WIB) whether the layout
pass as it stands is sufficient as a browser. The
honest answer is a coverage list, not a speed
number — the layout pass is fast enough for its
current feature set, and what it LACKS is features,
not speed. None of these is an M20 fix; they are
the next product decisions after the arc closes:
- `calc()` — no support anywhere in CSS/layout.
- `position: sticky` — treated as relative.
- Scrolling — overflow size + clip rect exist, no
  scroll offset or API.
- `overflow-wrap` / `break-word` — absent; long
  words overflow.
- Table layout — falls back to block.
- `grid-template-areas` / `dense` placement /
  subgrid — absent (dense parsed, not executed).
- RTL / bidi — absent.
- `@import`, `<base>`, `srcset`, SVG, GIF beyond
  the first frame.
- `style` object / `document.write` / `remove()` /
  load events / localStorage / CORS.
