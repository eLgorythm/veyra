# Veyra Milestone 17 — Resolve Profiling + Fast Path (gated)

Status: DONE (2026-11-07). Gate LOLOS (both coherent
readings); Fase 2 built candidate 2 (last-resolve memo).
Baseline: 450/450 tests (M16), real-text workspace
467/467, no-default 163/163, build 0 warnings.
Final: 450/450 tests, real-text workspace 470/470 (467
+ 3 new), no-default 163/163, real-text paint 40/40,
build 0 warnings, layout-fuzz 2,000 iterations 0
panics. Real-text layout-10000 82.91 → 76.25–77.73
ms/run (two runs); resolve 7.4 → 3.34–3.78 ms/run;
key/lookup calls 36,400 → 1,400/run (−96.2%, memo-hit
rate 96.2%). Evidence: `docs/PERFORMANCE_EVALUATION.md`
§13, `docs/REALTEXT_EVALUATION.md` §12,
`docs/BENCHMARKS.md`, `docs/ARCHITECTURE.md`,
`docs/ROADMAP.md`, `docs/ENGINE_DECISIONS.md` §26.
Goal: prove — with numbers, before building anything —
whether `resolve()` is worth fixing, and if so, what exactly
to fix. M16 §12 named the suspect but did NOT prove it.
"Profiling dulu" is literal here: Fase 1 measures, the
decision gate decides, Fase 2 builds ONLY if the gate passes.

## Why this, and what the numbers say

M16 (verified by two independent bench runs): real-text
layout-10000 median ~83–88 ms/run; measurement 27.0% of the
pass (21.9–22.8 ms/run). Inside measurement, `resolve()` is
now 79.2–79.4% of the measurer counters: 254,800 calls per
layout-10000 (7 runs) = 36,400/run — 14,000 from
`measure_text` + 22,400 from `line_height_for` /
`baseline_offset_for` — 51.96 ms total = 7.4 ms/run at
0.20 µs/call. The next tier is tree-build (14.6%, 11.85
ms/run) and segmentation (13.8%, 11.20 ms/run) — they wait
for this decision.

## Audit findings (verified 2026-11-07 — do not re-derive, verify)

1. `resolve()` (`crates/veyra-layout/src/text.rs:449`):
   wraps `resolve_inner` with `Instant::now()` +
   `record()` (Cell get/set + `elapsed()`). Every resolve
   call pays this instrumentation — 1× `Instant::now()`
   + 1× `elapsed()` + Cell ops — ON TOP of the work.
2. `resolve_inner()` (`:480–517`), HIT path (which is
   ~all 36,400 calls/run after warmup):
   - `:481` `let key = (font_family.to_ascii_lowercase(),
     font_weight);` — allocates a `String` on EVERY call,
     even on cache hit.
   - `:482` `self.cache.borrow().get(&key)` — ONE HashMap
     lookup (SipHash over the key), then `Rc` clone.
   - Correction to the M16 §12 claim ("dua lookup
     HashMap per panggilan"): on the HIT path there is
     exactly ONE lookup. The second lookup (`faces` map,
     `:505`) and `parse_families` (Vec alloc, `:485`)
     happen ONLY on the miss path. Do not design a fix
     for a second lookup that does not exist on the hot
     path.
3. Callers driving the 36,400 calls/run: `measure_text`
   (per word/space in `tokenize_text`, `inline.rs`,
   plus `lengths.rs:226/:362`) and `line_height_for` /
   `baseline_offset_for` (`resolve_line_height` at
   `inline.rs:210/:576`, `baseline_offset_for` at
   `:361/:407`). `line_height_for_impl` /
   `baseline_offset_for_impl` (`text.rs:697/:706`) each
   call `resolve()` separately — the same (family,
   weight) is resolved several times per line box.
4. Rough magnitudes (estimates ONLY — M17 measures them):
   lowercase alloc ~30–60 ns, SipHash get ~30–50 ns,
   Instant pair ~40–60 ns, vs 200 ns total per call.
   The split is plausibly thirds. Any fix that attacks
   only one third saves ~2–3 ms/run at most. The
   measurement must say which third, if any, dominates.

## Fase 1 — profiling (NO fix is built here)

F1. Sub-counters inside `resolve_inner` (Cell<u64>,
    M14 pattern — NOT `PhaseTimer`s: at ~100 ns each,
    a timer would swamp a 200 ns function):
    - `resolve_key_nanos`: around the `:481`
      `to_ascii_lowercase()` line.
    - `resolve_lookup_nanos`: around the `:482`
      `cache.borrow().get(&key)`.
    - Extend `MeasurerStats` with both (+ calls), expose
      via `measurer_stats()`, print in the bench
      (per-fixture + cumulative, same table as the
      word-cache line).
    - The residual (`resolve_nanos` − key − lookup) =
      instrumentation (`Instant` + `record`) + `Rc`
      clone + borrow overhead. It is MEASURED, not
      assumed — if the residual dominates, the counters
      themselves are a large part of the cost, and that
      is a finding, not a failure.
    - Honest accounting: the two extra `Instant`s add
      ~50 ns/call (~1.8 ms/run on layout-10000) to
      `resolve_nanos` itself. Record the BEFORE
      `resolve_nanos` (known: 0.20 µs/call) and report
      the split as SHARES of the inflated total, with
      the inflation stated.
F2. Scratch micro-benchmark (temporary, M14 scratch-probe
    precedent — run once, results recorded in docs,
    scratch DELETED afterwards): a test/bench that times
    in a tight loop (≥100k iterations each, release):
    (i) `to_ascii_lowercase("sans-serif")` alone,
    (ii) `HashMap` get with a PREBUILT key alone,
    (iii) full `resolve()` on a cache hit,
    (iv) an `Instant::now()` + `elapsed()` pair alone.
    This attributes the cost WITHOUT touching production
    code and cross-checks F1: if (i)+(ii)+(iv) ≈ (iii),
    the attribution is consistent. If they disagree,
    say so and trust the micro-benchmark (it has no
    added timers).
F3. Report the split as a table (per-fixture + layout-10000):
    key-build ms/run + share, lookup ms/run + share,
    residual ms/run + share, micro-benchmark cross-check.
    No fix is designed or built before this table exists.

## Decision gate (applies the table, no discretion)

Implement Fase 2 ONLY if the FIXABLE part
(key-build + lookup, i.e. everything except the
instrumentation residual) is BOTH:
- ≥ 40% of `resolve_nanos`, AND
- ≥ 2.5 ms/run on layout-10000 real-text.
Otherwise M17 ENDS at Fase 1 + docs: `resolve()` is not
worth fixing, the sub-counters are REMOVED again (F4),
and the next target comes from the numbers (tree-build /
segmentation tier). A failed gate is a result — do not
build the fix to justify the milestone.

F4. If the gate FAILS: remove the F1 sub-counters (keep
    the micro-benchmark table in docs only). Rationale:
    the counters cost ~2% on real-text layout; M17 must
    not leave a permanent tax behind for a decision not
    to fix. (M14's `MeasurerStats` stay — they are the
    standing observability. The resolve sub-counters are
    finer-grained and go unless Fase 2 lands.)
    If the gate PASSES: the sub-counters stay — they
    then measure the fix.

## Fase 2 — the fast path (ONLY if the gate passes)

The exact fix is chosen FROM the measured split, not
from this plan. Candidates (named, not decided):
1. **Case-insensitive key without allocation** (if
   key-build dominates): a borrowed key type with
   custom `Hash` (hash lowercased on the fly) + `Eq`
   (compare case-insensitively) — zero alloc per call.
   Hard requirement: `Hash` MUST be consistent with
   `Eq` (equal keys hash equal), and case-insensitivity
   MUST be preserved exactly (`"DejaVu Sans"` ≡
   `"dejavu sans"` ≡ `"DEJAVU SANS"` → same face).
2. **Last-resolve memo** (if lookup dominates, or as a
   complement): 1-entry cache (family contents + weight
   → `Rc<CachedFont>`) checked before the map. Layout
   calls `resolve()` repeatedly with the same family
   per text run, so consecutive calls hit. A pointer
   fast path (`Rc<str>` `ptr_eq`) is allowed ONLY with
   a contents fallback — pointer equality alone is
   wrong when the same family string comes from two
   allocations.
3. **Entry API / single lookup**: NOT a fix for the hit
   path (it already does 1 lookup — see Audit 2).
   Only relevant if the miss path ever matters; it
   does not in the bench.
4. **Counter overhead**: if the residual dominates, the
   options are (a) accept it as the price of
   observability, or (b) restructure the counters
   (e.g. sample). This is a DECISION for the M17
   report, not a pre-decided fix.
Whichever candidate is chosen, it must preserve
bit-identical widths (the face resolved for a given
(family, weight) must be the same face as before) and
pass the Fase 2 tests below.

## Part C — verification

- `cargo test --offline`: expect 450 + new tests, 0 failed.
  New tests (minimum):
  1. `resolve_subcounters_partition` (Fase 1): a resolve
     sequence — `resolve_key_nanos +
     resolve_lookup_nanos ≤ resolve_nanos`, each > 0.
     Structural assertion ONLY — never wall-time
     (M14 lesson: wall-time assertions are flaky under
     parallel load).
  2. `microbenchmark_split_sane` (Fase 1): the scratch
     micro-benchmark completes; every component > 0;
     (i)+(ii)+(iv) within [0.5×, 1.5×] of (iii) — the
     M14 `measurer_counters_add_up` pattern.
  3. If Fase 2 runs — `resolve_fast_path_identical`:
     widths from a measurer with the fast path equal
     widths from a fresh measurer without it,
     bit-identical, on fixed strings + the M3 spike
     values.
  4. If Fase 2 candidate 1 runs — `case_insensitive_key`:
     `"DejaVu Sans"`, `"dejavu sans"`, `"DEJAVU SANS"`
     (and mixed case) resolve to the SAME face
     (`Rc::ptr_eq` on the `CachedFont`) and the same
     widths; a genuinely different family still
     resolves differently.
- `cargo test --offline --features real-text` (expect
  467 + new), `--no-default-features -p veyra-engine-api
  -p veyra-js -p veyra-layout` (expect 163+),
  `--features real-text -p veyra-paint` (expect 40),
  `cargo build` 0 warnings, `cargo build --features
  real-text -p veyra-cli` 0 warnings.
- Runs (release, median 7, FROZEN fixtures — all performed
  by you, before/after IN ONE SESSION):
  1. `veyra bench --profile --real-text` BEFORE (baseline
     already known: layout-10000 ~83–88 ms/run, resolve
     7.4 ms/run, 0.20 µs/call) and AFTER Fase 1 (the
     split table) and, if Fase 2 runs, AFTER Fase 2
     (resolve ms/run + layout-10000 median + the split
     again — the key-build share must collapse).
  2. Fallback `veyra bench --profile` after the change —
     must be ~unchanged (M17 touches only the real-text
     path; a Fallback move is a red flag, explain it).
- `veyra layout-fuzz --iterations 2000` (release,
  Fallback mode as today), 0 panics.
- Docs: `PERFORMANCE_EVALUATION.md` §13 (M17: the split
  table + the gate decision + before/after if Fase 2
  runs), `REALTEXT_EVALUATION.md` §12 (profiling method,
  micro-benchmark cross-check, deviations),
  `BENCHMARKS.md` (real-text table, labelled),
  `ARCHITECTURE.md` (resolve design as built),
  `ROADMAP.md` (M17 done; next DECIDED by §13 numbers),
  `ENGINE_DECISIONS.md` §26, `M17_PLAN.md` (this file
  → DONE).

## Hard rules

- Nothing is built before the Fase 1 table exists.
  The gate is numeric and stated above — no discretion,
  no "close enough".
- No change to shaping output: the face resolved for a
  given (family, weight) must be the same face as
  before; widths bit-identical. Any width difference
  is a bug.
- No change to Fallback-mode output, no M11 hash change,
  no bench fixture change, no existing test expectation
  changed (only new tests added). No new dependencies.
  No `unsafe`.
- A failed gate ends the milestone at Fase 1 + docs,
  with the sub-counters removed. That is a pass, not a
  failure — report it as one.
- Measured numbers only — every bench claim from a run
  you performed, median of 7, with mode + face_count +
  the split printed.

## Out of scope / follow-ups (record, do not build)

- Tree-build / segmentation work (next tier — waits for
  the §13 decision if the gate fails).
- `char_widths` caching / splitting; unit-width key;
  LRU; FxHash / hasher switch for the word map (the
  hasher question belongs to the word map, not to
  resolve — do not conflate them).
- `leaf_path` Path Arena (still demoted); margin work;
  real-text fuzzing; paint/composite bench in real-text
  mode; DOM `NodeKind::Text` → `Rc<str>`; `Cow`;
  evicting font cache for future webfonts (M15 limit).
