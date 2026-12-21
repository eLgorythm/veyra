# Veyra Milestone 19 — Profile the Tree-Build Residual, Fix What the Numbers Prove

Status: DONE (2026-11-08, gated: NO fix — Fase 1 + docs
only). El: "Gas M19 — profiling residual tree-build
dulu", 2026-11-07 23:39 WIB.
Baseline: 453/453 tests (M18), real-text workspace 473/473,
no-default 166/166, build 0 warnings.
Result: 455/455 tests, real-text workspace 475/475,
no-default 168/168, real-text paint 40/40, builds 0
warnings, layout-fuzz 2,000 iters 0 panics (release).
Residual split (layout-10000, median 7): collect 1.63
ms/run (8.1%), build 0.73 (3.7%), resolves 3.22 (16.0%),
node-build 0.46 (2.3%), wrap 0.81 (4.0%), resid-of-resid
9.05 (45.1%) Fallback; real-text 1.72 / 0.76 / 3.57 /
0.48 / 0.91 / 9.79 — modes agree. ALL gates FAILED on
fixable cost (dedup saves only the warm get ~0.35
ms/run; resolves has no fix — all four values used;
node-build ~0.13; wrap a fraction of 0.81; resid-of-resid
~4.14 ms probe bookkeeping + ~4.9 ms diffuse). Fase 2
did not run; no fix built. Evidence:
`PERFORMANCE_EVALUATION.md` §15,
`REALTEXT_EVALUATION.md` §14, `BENCHMARKS.md`.
Next (decided by §15 numbers): segmentation
sub-profiling (the §14 plan, still undone), counter
restructuring, or stop optimizing layout and build
DevTools/shells.
Goal: decompose the tree-build residual (~10.1–10.3 ms/run,
72% of tree-build, ~13% of the layout pass) — the last big
unprofiled chunk of the layout pass — and fix ONLY what
its own numbers prove. Profiling-first, gated, like
M17/M18.

## OVERTURN (recorded, do not "correct" back)

M18 §14 decided M19 = segmentation fix. That decision is
OVERTURNED by El on my recommendation (2026-11-07 23:39
WIB), for a stated reason: the named segmentation
candidates total ~1.06 ms/run (atom-path 0.57 +
is-replaced 0.07 + placeholder 0.42) — below the gate bar
M18 itself set (a fix that small cannot be verified above
VM noise). Building it as a milestone would repeat the
exact mistake M18 avoided. The segmentation work is NOT
lost: its sub-counters stay (M18), its candidates are
recorded in `PERFORMANCE_EVALUATION.md` §14.2, and they
remain doable as a later small cleanup. If M19's gates
all fail too, the segmentation cleanup is a named fallback
for the next decision — decided by §15 numbers, not by
reverting this overturn.

## Why this, and what the numbers say

M18 (verified by two independent bench runs): real-text
layout-10000 median ~77–84 ms/run (instrumented);
tree-build 14.0–14.6 ms/run; segmentation 13.0–13.8 ms/run.
Tree-build split: style-index 0.82–0.93 (6%), text-convert
2.12–2.24 (15%), children-clone 0.85–0.92 (6%),
**residual 10.12–10.33 ms/run (72%)**. The residual is
known ONLY by subtraction. Its fixable share is unknown —
it could be one dominant operation or the same diffuse
pattern M18 found. M19 measures it before touching it.
If it also comes back diffuse, that is itself the finding:
the layout pass is near its structural floor for this
architecture, and the next frontier moves elsewhere
(paint/composite, style, DevTools/shells).

## Audit findings (verified 2026-11-07 — do not re-derive, verify)

### What is inside the residual (`crates/veyra-layout/src/build.rs`)

Per ELEMENT (~5,602/run) in `build_element`:
- `style_for` (HashMap get by node pointer + `Rc` clone).
  Called TWICE per element child: once in
  `collect_raw_children` (:264, for the `display:contents`
  check) and once inside `build_element` (:132). Two
  HashMap gets + two `Rc` bumps for the same style.
- `display_from_style` (`style_keyword` → FxHashMap get +
  string match), `position_from_style` (another keyword
  get), `z_index_from_style` (another get),
  `resolve_font_size` (style gets + length math).
- `LayoutNode::new` (`tree.rs:119`) — a large struct
  literal (~20 fields incl. `BoxModel`, `LayoutSize`,
  `Option<LayoutRect>`, two `Vec`s); construction +
  field sets + `out.push(built)` (Vec push memcpys the
  struct; per-container Vecs are small so realloc
  copies are bounded, but the per-push memcpy is not
  free). `LayoutNode::new` allocates NOTHING itself
  (established M18) — the cost, if any, is struct
  movement, not allocation.
- `node.borrow().tag_name()` for the `img` check — a
  SECOND DOM borrow + tag read per element (the first
  was in `collect_raw_children` :262).
Per CONTAINER (~5,602/run) in `build_children` /
`wrap_inline_runs`:
- `raw.iter().any(...)` scan, `wrap_inline_runs`
  (pending `Vec`, flush closure, `items.iter().all(...)`
  whitespace scan per flush, anonymous-node creation).
- M18 suspect #5 (un-sized Vecs) lives here and is
  still unmeasured.
`style_index` is structurally necessary (M18 §14.3:
`StyleMap::get` is a LINEAR scan over a `Vec`) — do not
propose removing it. `LayoutNode::new` does not allocate
— do not propose "fixing" it.

### Profiling constraint (M17/M18 lessons)

One `Instant` pair costs ~122 ns on this VM. Per-element
timers (5,602 sites) cost ~0.73 ms per bucket — ≤ ~7% of
the 10.3 ms residual, acceptable. Per-node timers (11,202
sites, ~1.5 ms) are NOT acceptable for a single bucket.
Rules (same as M18): aggregate `Cell<u64>` counters via
the EXISTING `SubTimer`/`SubBucket` machinery
(`probe_stats.rs`, M18 — extend the enum, do not build
new machinery), never `PhaseTimer`s below phase level;
COUNT + micro-benchmark unit cost (labeled ESTIMATE)
where a timer would distort; every added timer's
distortion budget stated in the report.

## Fase 1 — profiling the residual (NO logic change yet)

F1a. Residual split — extend the M18 `SubBucket` enum
    with residual buckets (implementer places them; the
    list below is the contract, not a suggestion):
    - `resid_style_lookup`: `style_for` calls (BOTH
      sites — count them separately if cheap, so the
      duplicate-get hypothesis is directly measurable).
    - `resid_style_resolves`: `display_from_style` +
      `position_from_style` + `z_index_from_style` +
      `resolve_font_size` (one bucket; split font-size
      out only if its timer fits the distortion budget).
    - `resid_node_build`: `LayoutNode::new` + field sets
      + `out.push(built)` (construction + movement).
    - `resid_wrap`: `build_children` wrap logic
      (`any`-scan + `wrap_inline_runs` + flush scans).
    - Residual-of-residual = whatever remains (img
      check, `display:contents` splice, borrows).
      Measured, not assumed.
    - Borrows: COUNT only (RefCell borrows per element
      — cheap to count, expensive to time per site) +
      unit cost from the micro-benchmark.
F1b. Scratch micro-benchmark (M17/M18 precedent — kept
    as a test): tight loops (≥200k iters, release) for
    the unit costs: FxHashMap get (`style_keyword`),
    HashMap get (usize key, `style_for`), RefCell
    borrow, `LayoutNode` struct construction + Vec push,
    `resolve_font_size` on a fixed style, `raw`-`Vec`
    `with_capacity` vs growing push.
    Cross-check: sum of (count × unit cost) vs the
    residual total, within [0.5×, 1.5×] (M14/M17/M18
    pattern). If the cross-check fails, say so — the
    attribution is then unproven and Fase 2 does not
    run on that bucket.
F1c. Report the residual split table (per-fixture +
    layout-10000, ms/run + share + site counts +
    distortion budget, Fallback AND real-text — the two
    modes must agree, M18 precedent). No fix is
    designed or built before this table exists.

## Decision gates (per bucket, no discretion)

Fase 2 fixes a residual bucket ONLY if its FIXABLE cost
(the part a named fix actually removes — M18 §14.3
reading, NOT the bucket share) is BOTH:
- ≥ 10% of tree-build, AND
- ≥ 1.0 ms/run on layout-10000 (Fallback AND real-text).
A bucket that fails its gate is LEFT ALONE and recorded
as such. If NO bucket passes, M19 ends at Fase 1 + docs
— that is a result, not a failure. The next target is
then decided by §15 numbers; named fallbacks: the
segmentation small wins (~1.06 ms/run cleanup),
counter restructuring (M17 residual finding), or a
different phase entirely.

## Fase 2 — fix the residual (gated buckets only)

Fixes are chosen FROM the Fase 1 table. Candidates
(named, not decided — each needs its gate):
1. Deduplicate `style_for`: pass the already-fetched
   `Rc<ComputedStyle>` from `collect_raw_children` into
   `build_element` (one HashMap get per element instead
   of two). Only if `resid_style_lookup` proves the
   duplicate get is the cost.
2. Single borrow per element: borrow the DOM node once
   in `collect_raw_children` (tag + text + kind) and pass
   what `build_element` needs (e.g. the tag for the img
   check) instead of re-borrowing. Only if borrows
   prove expensive.
3. Pre-size `raw`/`pending` Vecs (`Vec::with_capacity`,
   M18 suspect #5). Only if `resid_wrap` / node-build
   proves Vec growth is the cost.
4. Skip redundant resolves: only if a resolve bucket
   proves big AND the value is provably unused on the
   hot path (e.g. `z_index` when no stacking context
   is involved — the implementer must prove the
   non-use from the code, not assume it).
5. Arena / flat `LayoutNode` storage: ONLY if node
   construction + movement dominates AND the gate
   passes — and this one needs an explicit design
   paragraph in the report BEFORE implementing (it
   changes allocation strategy for a struct used
   across layout/paint/compositor; semantics and the
   observable tree must stay identical). No silent big
   refactor.
Whichever fixes land, they must preserve bit-identical
geometry (M11 hashes) and bit-identical widths. Any hash
move is a bug — revert, never update the hash.

## Part C — verification

- `cargo test --offline`: expect 453 + new tests, 0 failed.
  New tests (minimum, structural assertions only — never
  wall-time, M14 lesson):
  1. `residual_subcounters_partition`: residual buckets
     sum within a ±20% band of the residual total (M18
     seg lesson: sub-timers over-count, so `sum ≤ total`
     is the wrong assertion), each bucket > 0.
  2. `microbenchmark_split_sane`: components + cross-check
     within [0.5×, 1.5×] of the residual total.
  3. Per residual fix that lands: a targeted test that
     the behavior is unchanged (e.g. `display:contents`
     splice, anonymous-box wrapping, `<br>` handling,
     img intrinsic size) + the M11 hash tests passing
     unchanged.
- `cargo test --offline --features real-text` (expect
  473 + new), `--no-default-features -p veyra-engine-api
  -p veyra-js -p veyra-layout` (expect 166+),
  `--features real-text -p veyra-paint` (expect 40),
  `cargo build` 0 warnings, `cargo build --features
  real-text -p veyra-cli` 0 warnings.
- Runs (release, median 7, FROZEN fixtures — all performed
  by you, before/after IN ONE SESSION):
  1. `veyra bench --profile` (Fallback) BEFORE and AFTER
     Fase 1 (the residual split table) and, if Fase 2
     runs, AFTER Fase 2 (tree-build ms/run + layout-10000
     median + the split again — the fixed buckets must
     collapse).
  2. `veyra bench --profile --real-text` BEFORE and AFTER
     (same tables; the two modes must agree on the split
     — if they disagree, say so).
  3. Separate the instrumentation tax from any regression
     (M18 precedent: Fallback median rose 65.95 → 68.99
     from Fase 1 timers alone — report the tax, do not
     hide it in the after-number).
- `veyra layout-fuzz --iterations 2000` (release,
  Fallback mode as today), 0 panics.
- Docs: `PERFORMANCE_EVALUATION.md` §15 (M19: residual
  split table + per-bucket gate decisions + before/after
  if Fase 2 runs + the next decision it forces),
  `REALTEXT_EVALUATION.md` §14 (real-text after-table),
  `BENCHMARKS.md` (tables, labelled),
  `ARCHITECTURE.md` (tree-build design as built),
  `ROADMAP.md` (M19 done; next DECIDED by §15 numbers),
  `ENGINE_DECISIONS.md` §28, `M19_PLAN.md` (this file
  → DONE).

## Hard rules

- Nothing is built before the Fase 1 table exists.
  Each residual fix needs its own gate — no bundling
  an unproven fix with a proven one.
- No change to shaping output, geometry, or widths:
  M11 hashes byte-identical. Any hash move is a bug.
- No Fallback/real-text divergence unexplained: the two
  modes must agree on the split; if they don't, that is
  a finding to report, not to smooth over.
- No bench fixture change, no existing test expectation
  changed (only new tests added). No new dependencies.
  No `unsafe`.
- A failed gate ends that fix, not the milestone.
  Measured numbers only — every bench claim from a run
  you performed, median of 7, with mode + face_count +
  the split printed.
- The §14 overturn stands: do not re-decide M19 back to
  segmentation in this milestone. The segmentation
  cleanup waits for the §15 decision.

## Out of scope / follow-ups (record, do not build)

- Segmentation fix (the overturned §14 decision —
  candidates recorded: atom-path 0.57, is-replaced 0.07,
  placeholder 0.42 ms/run; doable as a later cleanup,
  decided by §15 numbers).
- Memo 2-entry for the bold/regular alternation (M17
  side candidate); counter restructuring vs PhaseTimer
  (M17 residual finding — the counters themselves cost
  more than the work now; a decision for a later
  milestone, not a silent cleanup).
- `leaf_path` Path Arena for the FRAG map (still
  demoted); margin work; real-text fuzzing; bench
  paint/composite in real-text mode; DOM
  `NodeKind::Text` → `Rc<str>`; `Cow`; evicting font
  cache for future webfonts (M15 limit).
