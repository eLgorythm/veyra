# Veyra Milestone 20 — Sub-Profile Segmentation, Close the Layout-Profiling Arc

Status: DONE (2026-11-08). El: "Gas M20 — sub-profiling segmentasi",
2026-11-08 00:38 WIB. Outcome: Fase 1 only — ALL gates failed, Fase 2
did not run, NO fix built. ARC PROFILING LAYOUT DITUTUP (§16.7).
Tests: default 458/458 (455 + 3 new), real-text 478/478, no-default
171/171, real-text paint 40/40, builds 0 warnings, layout-fuzz 2,000
iters 0 panics (release). Fase 1 found + fixed a real SubTimer
3-level nesting bug (§16.2) that corrupted M18's seg split.
Baseline: 455/455 tests (M19), real-text workspace 475/475,
no-default 168/168, build 0 warnings.
Goal: decompose the segmentation phase from the inside —
`tokenize` 6.54 + `recursion` 7.63 ms/run (M18 numbers) —
the LAST named unprofiled chunk of the layout pass.
Profiling-first, gated, like M17/M18/M19. **This milestone
closes the layout-profiling arc by design**: if its gates
all fail, there are no more layout-profiling milestones —
the next milestone is DevTools/shells (Phase 6) unless El
picks otherwise. The segmentation named candidates
(atom-path 0.57 + is-replaced 0.07 + placeholder 0.42 ≈
1.06 ms/run) are the FLOOR; the profiling looks for
something bigger inside the diffuse buckets. If the diffuse
buckets stay diffuse, that IS the finding — and the arc
closes on a proven statement, not an assumption.

## Why this, and what the numbers say

M18 (verified twice): segmentation 13.0–13.8 ms/run on
layout-10000, split tokenize 6.54 (48.6%) + recursion 7.63
(56.7%) with seg-resid −0.72 (−5.4%, probe artifact).
M19 proved the tree-build residual is diffuse to the
bottom (resid-of-resid 45%, half of it probe bookkeeping).
Segmentation is the only phase whose inside was never
measured. The M12 inline decomposition (segmentation ~38%
of inline) and M13 (−17.2% inline) attacked it by
allocation; M20 asks what the remaining ~13 ms/run IS.

## Audit findings (verified 2026-11-08 — do not re-derive, verify)

### `collect_atoms` (`crates/veyra-layout/src/inline.rs:571`)

Per NODE (~11,202/run) prologue:
- `resolve_font_size` + `resolve_font_weight` — NOT
  measurer calls, so they live INSIDE the seg buckets
  today (unmeasured). `resolve_line_height` IS timed as
  measurement (PhaseTimer, subtracted). `va_from_style`.
- `<br>` check: `dom.borrow().tag_eq_ignore_case("br")`
  per node that has a DOM node (borrow + compare).
Text branch (5,600 runs): `node.text.clone()` (Rc bump) +
  `SubTimer SegTokenize` per run + `tokenize_text`.
Atomic branch (~1,400): `is_replaced` (borrow + lowercase
  alloc, COUNTED in M18) + `font_family` per atom + the big
  `Atom` struct literal (~16 fields).
Inline-element branch (~4,200 containers):
  `inline_padding` (2 style gets + 2× `resolve_length`) +
  `inline_border` (`border_width`) + `Frame` push +
  `SubTimer SegRecursion` per container; per child:
  `path.clone()` + `mem::replace` with placeholder
  `Rc::new(ComputedStyle::default())` (COUNTED 7,000/run
  in M18) + recursion + write-back.

### `tokenize_text` (`inline.rs:734`, per text run, 5,600 calls)

- `style_keyword(WhiteSpace)` + `font_family` + one
  `space_w` measure call (measurement, subtracted).
- `mk` closure per atom (14,000/run, COUNTED in M18):
  `path.clone()` + `element.clone()` + `family.clone()` +
  `run.clone()` + `Atom` literal. `mk_break` same shape
  (empty text).
- `pre` / `pre-wrap`: `split('\n')` + `char_indices` loop
  per segment + per-word measure (subtracted).
- `pre-line` / normal: `tokenize_collapsed` (NOT read in
  this audit — the implementer reads it; it holds the
  normal-path char scan + measure calls).

### Profiling constraint (M17/M18/M19 lessons)

One `Instant` pair costs ~122 ns; one `SubTimer` cycle
~177 ns, in-interval ~72 ns (M19 §15.2). **Per-atom
timers are FORBIDDEN** (14,000 sites × 130 ns ≈ 1.8 ms
> 10% of segmentation). Per-run / per-container timers
(5,600 / 4,200 sites ≈ 0.55–0.73 ms, ~4–5.5%) are OK.
Per-node timers (11,202 sites ≈ 1.46 ms, ~11%) are
MARGINAL — prefer COUNT + micro-benchmark for the
prologue. **M19 probe lesson (do not re-discover it):**
`SubTimer::drop` computes `elapsed` BEFORE updating
counters, so ~105 ns/timer lands in the phase total but
OUTSIDE every bucket — the resid-of-seg reconciliation
must account for it (M19 §15.2 precedent). Seg-resid is
already negative (−5.4%, M18) — partition tests use the
±20% band, never `sum ≤ total`.

## Fase 1 — sub-profiling segmentation (NO logic change yet)

F1a. Sub-buckets — extend the M18/M19 `SubBucket` enum
    (existing machinery, no new timers):
    - `seg_char_scan`: the char scan inside
      `tokenize_text` / `tokenize_collapsed`, per text run
      (timer; measurement subtracted via the existing
      `exclude_measurement` flag — the `mk` calls inside
      the loop are EXCLUDED from this bucket by nesting,
      see below).
    - `seg_atom_build`: the `mk` / `mk_break` calls.
      NOT directly timed (per-atom timers forbidden) —
      DERIVED: tokenize total − char-scan − measurement,
      cross-checked by COUNT (14,000/run) × micro-benchmark
      unit cost. If the derivation disagrees with the
      cross-check, say so — the attribution is then
      unproven.
    - `seg_prologue`: `resolve_font_size` +
      `resolve_font_weight` + `va_from_style` + the `<br>`
      check. COUNT + micro-benchmark (per-node timers are
      marginal — see constraint above); the implementer
      may use a timer ONLY with the ~1.46 ms budget stated
      in the report.
    - `seg_frames`: `inline_padding` + `inline_border` +
      `Frame` push, per inline container (timer, ~4,200
      sites).
    - `seg_replace`: `mem::replace` + placeholder
      construction per child. COUNT + micro-benchmark
      (placeholder unit cost already measured in M18:
      59.5 ns; re-measure, do not trust the old number).
    - `seg_recur_mech`: the recursion-loop mechanics
      minus the above (residual of `seg_recursion`).
    - `seg_of_seg`: residual of the whole segmentation
      phase (whatever remains after all sub-buckets).
F1b. Scratch micro-benchmark (M17/M18/M19 precedent —
    kept as a test): tight loops (≥200k iters, release)
    for `resolve_font_size`, `resolve_font_weight`,
    `va_from_style`, `font_family`, `Atom` literal
    construction, `path.clone` (len 2), placeholder
    `Rc::new(ComputedStyle::default())`,
    `inline_padding` + `inline_border`, one
    `char_indices` step, `SubTimer` in-interval (re-measure
    the M19 71.9 ns, do not trust it).
    Cross-check: sum of (count × unit cost) vs the derived
    buckets, within [0.5×, 1.5×] where applicable (M18/M19
    precedent: hot-key unit costs are a LOWER bound —
    cold lookups run 3–6× hotter; report the ratios, do
    not force them).
F1c. Report the sub-split table (per-fixture +
    layout-10000, ms/run + share + site counts +
    distortion budget, Fallback AND real-text — the two
    modes must agree, M18/M19 precedent). No fix is
    designed or built before this table exists.

## Decision gates (per bucket, no discretion)

Fase 2 fixes a sub-bucket ONLY if its FIXABLE cost (the
part a named fix actually removes — M18 §14.3 / M19 §15.3
reading, NOT the bucket share) is BOTH:
- ≥ 10% of segmentation, AND
- ≥ 1.0 ms/run on layout-10000 (Fallback AND real-text).
A bucket that fails its gate is LEFT ALONE and recorded
as such. **If NO bucket passes, M20 ends at Fase 1 + docs
AND THE ARC CLOSES**: the report states plainly that the
layout pass is at its structural floor for this
architecture, and the next milestone is DevTools/shells
(Phase 6) unless El picks otherwise. That is a result,
not a failure — the profiling arc ends on proof.

## Fase 2 — fix segmentation (gated buckets only)

Fixes are chosen FROM the Fase 1 table. Candidates
(named, not decided — each needs its gate):
1. Atom-path: Path Arena (demoted since M14, priced
   0.57 ms/run in M18) — only if the sub-split proves
   it bigger than priced, or as part of a gated bundle
   whose TOTAL passes the gate. No bundling an unproven
   fix with a proven one.
2. `is_replaced` lowercase (0.07 ms/run): `tag_eq_ignore_case`
   already exists in veyra-dom — only if its fixable cost
   passes (it will not alone; see rule 1).
3. Placeholder `Rc` (0.42 ms/run): `mem::take`-style
   restructure (M18 SubCount note) — only if gated.
4. Char-scan restructure (e.g. byte scan instead of
   `char_indices`, ASCII fast path): ONLY if `seg_char_scan`
   proves big AND the gate passes — and this one needs an
   explicit design paragraph in the report BEFORE
   implementing (it changes the tokenizer's core loop;
   whitespace collapsing semantics must stay identical,
   proven by the existing `pre` / `pre-line` / collapsed
   fixtures + the M11 hashes).
5. Prologue dedup (e.g. resolve font size/weight once per
   inline context instead of per node): ONLY if
   `seg_prologue` proves big — and only with a proof from
   the code that the values are identical per context
   (they are inherited — the implementer must prove it,
   not assume it).
Whichever fixes land, they must preserve bit-identical
geometry (M11 hashes) and bit-identical widths. Any hash
move is a bug — revert, never update the hash.

## Part C — verification

- `cargo test --offline`: expect 455 + new tests, 0 failed.
  New tests (minimum, structural assertions only — never
  wall-time, M14 lesson):
  1. `segmentation_subcounters_partition`: sub-buckets sum
     within a ±20% band of the segmentation total (M18
     seg lesson: sub-timers over-count, so `sum ≤ total`
     is the wrong assertion), each bucket > 0.
  2. `microbenchmark_split_sane`: components + cross-check
     within [0.5×, 1.5×] where applicable (M18/M19
     precedent — ratios printed, not forced where the
     hot-key lower-bound argument applies).
  3. Per fix that lands: a targeted test that the behavior
     is unchanged (whitespace collapsing incl. `pre` /
     `pre-line`, `<br>` breaks, replaced elements, atomic
     inline-block) + the M11 hash tests passing unchanged.
- `cargo test --offline --features real-text` (expect
  475 + new), `--no-default-features -p veyra-engine-api
  -p veyra-js -p veyra-layout` (expect 168+),
  `--features real-text -p veyra-paint` (expect 40),
  `cargo build` 0 warnings, `cargo build --features
  real-text -p veyra-cli` 0 warnings.
- Runs (release, median 7, FROZEN fixtures — all performed
  by you, before/after IN ONE SESSION):
  1. `veyra bench --profile` (Fallback) BEFORE and AFTER
     Fase 1 (the sub-split table) and, if Fase 2 runs,
     AFTER Fase 2 (segmentation ms/run + layout-10000
     median + the split again — the fixed buckets must
     collapse).
  2. `veyra bench --profile --real-text` BEFORE and AFTER
     (same tables; the two modes must agree on the split
     — if they disagree, say so).
  3. Separate the instrumentation tax from any regression
     (M18/M19 precedent — report the tax, do not hide it
     in the after-number).
- `veyra layout-fuzz --iterations 2000` (release,
  Fallback mode as today), 0 panics.
- Docs: `PERFORMANCE_EVALUATION.md` §16 (M20: sub-split
  table + per-bucket gate decisions + before/after if
  Fase 2 runs + the arc-closing statement it forces),
  `REALTEXT_EVALUATION.md` §15 (real-text after-table),
  `BENCHMARKS.md` (tables, labelled),
  `ARCHITECTURE.md` (segmentation design as built),
  `ROADMAP.md` (M20 done; arc CLOSED; next = DevTools/
  shells unless El picks otherwise),
  `ENGINE_DECISIONS.md` §29, `M20_PLAN.md` (this file
  → DONE).

## Hard rules

- Nothing is built before the Fase 1 table exists.
  Each sub-bucket fix needs its own gate — no bundling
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
- The M19 probe lesson stands: account for the
  drop-before-record bookkeeping (~105 ns/timer outside
  buckets) in the resid-of-seg reconciliation; do not
  present it as unmeasured layout work.

## Out of scope / follow-ups (record, do not build)

- Counter restructuring vs PhaseTimer (M17 residual
  finding — the counters themselves cost more than the
  work now; a decision for a later milestone, not a
  silent cleanup; its value is measurement quality, not
  engine speed).
- Memo 2-entry for the bold/regular alternation (M17
  side candidate); margin work; `leaf_path` Path Arena
  outside a gated fix (still demoted at 0.57 ms/run);
  real-text fuzzing; bench paint/composite in real-text
  mode; DOM `NodeKind::Text` → `Rc<str>`; `Cow`;
  evicting font cache for future webfonts (M15 limit).
- **Coverage work the engine still lacks** (not
  optimization — recorded here because it is what
  "mumpuni sebagai browser" actually depends on, see
  §16.5): `calc()` (no support anywhere in CSS/layout),
  `position: sticky` (treated as relative), scrolling
  (overflow size + clip rect exist, no scroll offset or
  API), `overflow-wrap` / `break-word` (absent — long
  words overflow), table layout (falls back to block),
  `grid-template-areas` / `dense` placement / subgrid,
  RTL/bidi, `@import`, `<base>`, `srcset`, SVG, GIF
  beyond first frame, `style` object / `document.write` /
  `remove()` / load events / localStorage / CORS. None
  of these is an M20 fix — they are the next product
  decisions after the arc closes.
