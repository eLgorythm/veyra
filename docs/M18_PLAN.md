# Veyra Milestone 18 — Profile Tree-Build + Segmentation, Fix Tree-Build

Status: DONE (2026-11-07; El: "Gas M18 — profiling bareng,
fix tree-build dulu", 2026-11-07 22:43 WIB). **OUTCOME: Fase 1
+ docs ONLY — no tree-build suspect passed its gate, so Fase 2
did not run.** Tree-build: style-index 0.88 ms/run (6.3%),
text-convert 2.12 (15.1%), children-clone 0.88 (6.3%),
resid 10.12 (72.3%). Segmentation: tokenize 6.54 (48.6%),
recursion 7.63 (56.7%), resid −0.72 (−5.4%, probe artifact).
Gate (fixable cost): text 0.21 ms/run FAIL, tag 0.27 FAIL,
style-index 0.88 FAIL, children 0.88 FAIL, un-sized Vecs
unmeasured. Sub-counters KEPT (M19's basis). Verification:
`cargo test` 453/453; real-text 473/473; no-default 166/166;
paint 40/40; builds 0 warnings; layout-fuzz 2,000 iters
0 panics. M19 = segmentation, profiling-first (decided by
§14 numbers). Evidence: `docs/PERFORMANCE_EVALUATION.md`
§14, `docs/REALTEXT_EVALUATION.md` §13.
Baseline: 450/450 tests (M17), real-text workspace 470/470,
no-default 163/163, build 0 warnings.
Goal: profile BOTH top phases in one milestone (they are
tied: tree-build 11.23 ms/run, 14.9%; segmentation 11.22
ms/run, 14.8% — M17 §13), fix ONLY tree-build, and leave
segmentation's fix to M19 with its own numbers. El's
decision, from my recommendation: tree-build first because
its suspects are already named from reading code, its win
applies to every fixture (not just text-heavy pages), and
fixing both in one milestone would conflate two
measurements (M11 discipline).

## Why this, and what the numbers say

M17 (verified by two independent bench runs): real-text
layout-10000 median ~77–79 ms/run; measurement 27.0% of
the pass, resolve now 3.3–3.8 ms/run. The top tier is now
tree-build and segmentation at ~11.2 ms/run each — together
~28% of the pass, practically tied. Magnitude cannot
decide between them; the shape of the cost does.

## Audit findings (verified 2026-11-07 — do not re-derive, verify)

### Tree-build (`crates/veyra-layout/src/build.rs`, timer at `layout.rs:981`, one per pass)

Named suspects (from reading, NOT yet measured — Fase 1
must prove each before it is fixed):
1. **Text double-copy** (`:248` + `:255`): per text node,
   `t.clone()` (a FULL `String` heap copy of the text)
   then `Rc::from(text.as_str())` (a SECOND copy into
   the `Rc`). ~2,800 text nodes/run on layout-10000.
   The intermediate `String` is pure waste — one copy
   should suffice.
2. **Tag lowercase per element** (`:262`):
   `tag_name().map(|t| t.to_ascii_lowercase())` — a
   `String` alloc per element, used ONLY for
   `tag.as_deref() == Some("br")` (:272). `tag_eq_ignore_case`
   already exists in veyra-dom (used for `br` in
   `inline.rs`). ~8,400 elements/run.
3. **Style-index rebuild per pass** (`:89–95`):
   `style_index(styles)` rebuilds a full `HashMap`
   (ptr → `Rc<ComputedStyle>`) from ALL style entries
   on EVERY layout pass. One per pass, but over ~11k
   entries.
4. **Children Vec clone per container** (`:243`):
   `dom.borrow().children.clone()` — a full `Vec`
   clone (one alloc) per container, ~3,500 containers/run.
5. **Un-sized Vecs** (`build_children` `raw: Vec::new()`,
   `wrap_inline_runs` `pending: Vec::new()`): grow per
   container; the child count is known up front.
- `LayoutNode::new` (`tree.rs:119`) itself allocates
  NOTHING per node (struct literal; `children`/`lines`
  are `Vec::new()`; `BoxModel::default()` is plain
  numbers) — the per-node cost (~1 µs/node) lives in
  the suspects above + `style_for` HashMap gets +
  borrows, not in node construction. Do not "fix"
  `LayoutNode::new`.

### Segmentation (`crates/veyra-layout/src/inline.rs`, `collect_atoms` `:559`, `tokenize_text` `:705`)

Cost is DIFFUSE — no single dominant suspect (this is
why it is profiled, not fixed, in M18):
- `tokenize_text`: char-by-char scan; per atom, the
  `mk` closure does `leaf_path: path.clone()` (a `Vec`
  alloc PER ATOM — the M13 deviation: "the clearest
  next allocation target"), plus `family`/`run`/`element`
  `Rc` bumps (cheap). ~28,000 atoms/run (words + spaces).
- `collect_atoms` recursion: `child_path = path.clone()`
  per child; `mem::replace` per child with a placeholder
  `LayoutNode::new(None, Inline, Rc::new(ComputedStyle::default()))`
  — `ComputedStyle::default()` is `#[derive(Default)]`
  over two empty maps (NO alloc), so the placeholder
  costs exactly ONE `Rc` box alloc per replaced child
  (~6,300/run, transient — dropped when the real child
  is restored).
- `is_replaced`: same `to_ascii_lowercase()` alloc
  pattern as build.rs:262, per node.
- `resolve_line_height` inside `collect_atoms` is timed
  as InlineMeasurement (nested `PhaseTimer`), NOT
  segmentation — the exclusive-timer stack (M12 Fase A)
  already separates it. Sub-counters must preserve that
  separation: never time a `measure_text` / `resolve`
  call as segmentation.

### Profiling constraint (M17 lesson, applies to BOTH phases)

One `Instant` pair costs ~120–140 ns on this VM.
Per-node/per-atom timers would DISTORT the thing being
measured (11,202 nodes × 130 ns ≈ 1.5 ms; 28,000 atoms
× 130 ns ≈ 3.6 ms — up to ~30% of the phase). Rules:
- Aggregate `Cell<u64>` counters (M14 pattern), never
  `PhaseTimer`s below phase level.
- A production timer is allowed ONLY where its site
  count × 130 ns is ≤ ~10% of the phase it measures.
  Where it is not (per-atom `path.clone()`, per-element
  tag lowercase), use a COUNT counter (exact, free) +
  a micro-benchmark unit cost, and label the product
  an ESTIMATE, not a measurement.
- The distortion budget of every added timer is stated
  in the report (sites × ~130 ns).

## Fase 1 — profiling BOTH phases (NO logic change yet)

F1a. Tree-build split — aggregate `Cell<u64>` sub-counters
    (new struct or extended probe counters; printed by
    the bench per-fixture + cumulative, same table style
    as the M17 resolve lines):
    - `tree_style_index`: ONE timer per pass around
      `style_index` (exact, ~0 distortion).
    - `tree_text_convert`: around the `:248–255` text
      handling, per text node (~2,800 sites × 130 ns
      ≈ 0.36 ms distortion — stated).
    - `tree_children_clone`: around `:243`, per container
      (~3,500 sites ≈ 0.45 ms — stated).
    - `tree_tag_lower`: COUNT only (calls), NO timer —
      unit cost from the micro-benchmark.
    - Residual = node assembly (`build_element` body:
      `style_for` get + resolves + `LayoutNode::new` +
      pushes). Measured, not assumed.
F1b. Segmentation split — same pattern:
    - `seg_tokenize`: around the `tokenize_text` char-scan
      + atom-push sections per text run (~2,800 sites
      ≈ 0.36 ms — stated), EXCLUDING the `measure_text`
      calls (already InlineMeasurement).
    - `seg_recursion`: around the `collect_atoms`
      recursion loop per inline container (path clone +
      `mem::replace` + restore, ~4,900 sites ≈ 0.64 ms
      — stated).
    - `seg_atom_path_clone`: COUNT only (atoms built),
      NO timer — unit cost from the micro-benchmark.
    - `seg_is_replaced_lower`: COUNT only, micro-benchmark.
    - Residual = per-node prologue (`resolve_font_size` /
      `resolve_font_weight` / `font_family` / frame pushes).
      Measured, not assumed.
F1c. Scratch micro-benchmark (M17 F2 precedent — kept as
    a test, like M17): tight loops (≥200k iters, release)
    for the unit costs: `String` clone of a typical
    paragraph text; `Rc::<str>::from(&str)`; `to_ascii_lowercase`
    of `"article"`/`"div"`; children-`Vec` clone;
    `path`-`Vec` clone (len 2); `style_index` rebuild for
    N entries; placeholder `Rc::new(ComputedStyle::default())`.
    Cross-check: sum of (count × unit cost) vs the phase
    totals, within [0.5×, 1.5×] (M14/M17 pattern). If the
    cross-check fails, say so — the attribution is then
    unproven and Fase 2 does not run on that suspect.
F1d. Report BOTH split tables (per-fixture + layout-10000,
    ms/run + share + site counts + distortion budget).
    No fix is designed or built before these tables exist.

## Decision gates (per suspect, no discretion)

Fase 2 fixes a tree-build suspect ONLY if its measured
share (sub-counter, or count × unit cost where the
cross-check passed) is BOTH:
- ≥ 10% of tree-build, AND
- ≥ 1.0 ms/run on layout-10000 (Fallback AND real-text —
  tree-build is mode-independent; report both).
A suspect that fails its gate is LEFT ALONE and recorded
as such. If NO suspect passes, M18 ends at Fase 1 + docs
(the segmentation numbers still decide M19) — that is a
result, not a failure. Segmentation fixes are OUT of M18
regardless of the tables.

## Fase 2 — fix tree-build (gated suspects only)

Fixes are chosen FROM the Fase 1 tables. Candidates
(named, not decided — each needs its gate):
1. Text double-copy → `Rc::from(t.as_str())` directly
   (one copy, no intermediate `String`).
2. Tag lowercase → `tag_eq_ignore_case("br")` (no alloc).
3. Style-index rebuild → only if measured big: check
   whether `StyleMap` is already keyed lookup-able
   (if the index is redundant, drop it; if not, build
   it once per document/style-computation and reuse —
   do NOT invent a cache without measuring first).
4. Children clone → iterate by index over the borrowed
   children (`dom.borrow().children[i].clone()` — `Rc`
   bump per child, no `Vec` alloc).
5. Un-sized Vecs → `Vec::with_capacity(child_count)`.
Whichever fixes land, they must preserve bit-identical
geometry (M11 hashes) and bit-identical widths. Any hash
move is a bug — revert, never update the hash.

## Part C — verification

- `cargo test --offline`: expect 450 + new tests, 0 failed.
  New tests (minimum, structural assertions only — never
  wall-time, M14 lesson):
  1. `tree_build_subcounters_partition`: sub-counters sum
     ≤ tree-build total, each > 0 on a layout-10000 run.
  2. `segmentation_subcounters_partition`: same for the
     segmentation buckets + atom/path counts > 0.
  3. `microbenchmark_split_sane`: components + cross-check
     within [0.5×, 1.5×] of the phase totals.
  4. Per tree-build fix that lands: a targeted test that
     the behavior is unchanged (e.g. text node with the
     same content, `<br>` handling, `display:contents`
     splice, anonymous-box wrapping) + the M11 hash tests
     passing unchanged.
- `cargo test --offline --features real-text` (expect
  470 + new), `--no-default-features -p veyra-engine-api
  -p veyra-js -p veyra-layout` (expect 163+),
  `--features real-text -p veyra-paint` (expect 40),
  `cargo build` 0 warnings, `cargo build --features
  real-text -p veyra-cli` 0 warnings.
- Runs (release, median 7, FROZEN fixtures — all performed
  by you, before/after IN ONE SESSION):
  1. `veyra bench --profile` (Fallback) BEFORE and AFTER
     Fase 1 (the two split tables) and, if Fase 2 runs,
     AFTER Fase 2 (tree-build ms/run + layout-10000
     median + the split again — the fixed buckets must
     collapse).
  2. `veyra bench --profile --real-text` BEFORE and AFTER
     (same tables; tree-build/segmentation are
     mode-independent, so the two modes must agree on
     the split — if they disagree, say so).
- `veyra layout-fuzz --iterations 2000` (release,
  Fallback mode as today), 0 panics.
- Docs: `PERFORMANCE_EVALUATION.md` §14 (M18: both split
  tables + per-suspect gate decisions + before/after if
  Fase 2 runs + the M19 decision it forces),
  `REALTEXT_EVALUATION.md` §13 (real-text after-table),
  `BENCHMARKS.md` (tables, labelled),
  `ARCHITECTURE.md` (tree-build design as built),
  `ROADMAP.md` (M18 done; M19 = segmentation fix,
  DECIDED by §14 numbers),
  `ENGINE_DECISIONS.md` §27, `M18_PLAN.md` (this file
  → DONE).

## Hard rules

- Nothing is built before the Fase 1 tables exist.
  Each tree-build fix needs its own gate — no bundling
  an unproven fix with a proven one.
- Segmentation: profiling ONLY in M18. No segmentation
  logic change, even if its numbers scream.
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

## Out of scope / follow-ups (record, do not build)

- Segmentation fix (M19, decided by §14 numbers).
  Candidates already visible: per-atom `path.clone()`
  (Path Arena, demoted since M14 — re-evaluate ONLY
  with the M18 count × unit cost), `mem::take` the
  whole children `Vec` once per inline container
  instead of per-child `mem::replace` + placeholder
  alloc, `is_replaced` lowercase → case-insensitive
  compare.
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
