# M77 — Lower-overhead profiling harness: evaluation

Third step of the chain El approved 2026-11-12 17:36
("kerjakan semua sesuai rekomendasimu", M74 eval §6 order:
M75 single-pass winners → M76 fill → **M77 harness** →
M78 sharing cache → M79 Playwright).

**Verdict up front: Gate 1 NOT MET — measured no-win.**
The local accumulator was implemented exactly as planned, all
correctness proofs pass, but the wall barely moved and the
remainder did not move at all: the §0 hypothesis (the `add_*`
TLS accesses are most of the remainder) is **disproven by
measurement**. The remainder is dominated by something else —
§4 gives the arithmetic, consistent across M73–M77. The change
is kept (the plan orders no revert; see §6) and the finding,
not the win, is the deliverable of this milestone.

## §1 — What changed (2 files, profiling-only)

`crates/veyra-style/src/profile.rs`:
- New `LocalProfile` (a plain, non-TLS `StyleProfile` type
  alias) + `flush_local(&LocalProfile)`: adds all 19 fields
  into the thread-local in ONE `PROFILE.with` call.
- All 22 `add_*` fns + the private `add` helper DELETED
  (grep-verified: no `profile::add_*` reference remains
  anywhere). Kept: `reset` / `take` / `flush_local` + the
  struct + `buckets_sum`.
- Header comment rewritten to describe the local-accumulator
  design (it previously documented the per-call TLS design).

`crates/veyra-style/src/computed.rs`:
- `compute_map` creates `let mut local` (cfg-gated) and
  flushes it once at the end of the pass, after the loop.
- `compute_winners` / `build_style` take a cfg-gated
  `&mut LocalProfile` parameter; every `add_*` call site
  (§1 of the plan) is now a plain field add on the local
  (`local.inline += d`, `local.intern_hits += 1`, …).
- `compute_map_legacy` (test-only) passes a discarded
  default local under cfg — it compiles and passes with the
  feature ON (differential 4/4, §5).
- Per-element TLS accesses in the hot path: 12–14 → **1
  per pass** (the flush; plus `reset`/`take`, called by the
  bench outside the pass).

No bucket was added, removed, or redefined; no bucket's
meaning changed. `bench.rs` is UNTOUCHED — the pair count
did not change, so the overhead formula prints the same
accounting (verified: same "9 pairs/element … 100 ns/pair"
line in both logs). With the feature OFF the module compiles
to nothing and every call site is cfg'd out — the shipped
hot path is byte-identical by construction (Gate 2 proves it:
shipped goto 48.65 vs 48.62 ms baseline, §5).

## §2 — Design (why a local, why the flush placement)

The §0 diagnosis had two overheads: (a) `Instant` pairs
(~9–11 ms, inside the buckets, the floor of per-element
bucketing — out of scope, removing pairs means removing
buckets); (b) the `add_*` TLS + `RefCell` accesses
(12 hit / 14 miss per element, ~110k–129k per pass),
which run OUTSIDE every timed interval and were
hypothesised to be ~0.5 µs/element → ~4–5 ms at the
anchor, most of the 6.03 ms remainder.

The fix removes (b) only: a plain struct accumulator
threaded through the phases, flushed once. The flush
sits at the end of `compute_map` (not in `compute_node`,
not per element) so the reconcile test — which routes
through `compute_node` → `compute_map` — reads the
flushed values exactly as before. The reconcile test
passes UNMODIFIED (§5).

## §3 — Measurements: before / after (release, wiki-scale, median of 7)

Baseline bench FIRST on the unmodified tree
(`bench-baseline-profiling.log`, `bench-baseline-shipped.log`),
then after (`bench-after-profiling.log`,
`bench-after-shipped.log`). Same bench, same fixtures.

| quantity | M76 parent | baseline (this run) | after (this run) |
|---|---|---|---|
| wall | 27.59 ms | 25.62 ms | **25.36 ms** (−0.26, −1.0%) |
| sum buckets | — | 20.36 ms (79.4%) | **20.10 ms (79.3%)** |
| (viii) remainder | 6.03 ms (21.8%) | 5.27 ms (20.6%) | **5.25 ms (20.7%)** |
| timer overhead | 9.21 ms | 9.21 ms | **9.21 ms** (identical) |
| calibration | ~100 ns/pair | 100 ns/pair | **100 ns/pair** |
| corrected wall | ~18.38 ms | 16.41 ms | **16.15 ms** |
| (iv) all_props | 0.07 ms | 0.07 ms | **0.06 ms** |
| hits / misses / collisions | 9194 / 11 / 0 | 9194 / 11 / 0 | **9194 / 11 / 0** |

Scaling (same quantities, within noise everywhere):

| series | baseline | after |
|---|---|---|
| C-2017 winners | 20.08 ms | **19.50 ms** (M76 parent ~19.68) |
| D-2017 winners | 19.56 ms | **19.28 ms** |
| B-2017 all_props | 3.62 ms | **3.71 ms** (M76 parent ~3.70) |
| A-2017 wall | 184.37 ms | 184.24 ms |
| C-2017 wall | 153.13 ms | 151.31 ms |

Shipped (feature-off) goto, `goto-timing.mjs` median of 7:
wiki goto→DCL **48.65 ms** after vs 48.62 ms baseline
(M76 parent 48.13) — the shipped binary did not move.

Gate 1 scorecard (plan §3):
- Reconcile ≥ 90%: **79.3% — FAIL** (baseline 79.4%).
- Remainder ≤ 10% of wall: **20.7% — FAIL** (baseline 20.6%).
- Bucket values within noise: **PASS** (table above).
- Corrected wall ≤ M76 parent corrected + noise: **16.15 ≤
  ~18.38 — PASS**, but the wall did NOT drop by the
  hypothesised ~4–5 ms; the 0.26 ms move is inside the
  ±2 ms cross-run variance (M76 parent wall 27.59 vs this
  baseline 25.62 on the same code).
- Calibration ~100 ns/pair: **PASS** (100 ns, unchanged).

**Gate 1 as a whole: NOT MET.** The hypothesis in §0 is
wrong: the `add_*` TLS accesses cost ~0.26 ms at the
anchor in total (~2.4 ns/access over ~110k accesses —
a thread-local lookup + an uncontended `RefCell` borrow
is just cheap), not ~4–5 ms. Removing them changed
nothing measurable.

## §4 — Where the remainder actually lives (finding)

The remainder is ~5.25 ms at the anchor in BOTH runs
(and 6.03 ms in the M76 parent run, 6.15 ms in M73) —
stable in absolute terms while the wall fell from
124 ms (M73) to ~25 ms (M74+). That stability is the
clue: the remainder is a fixed per-element cost, not
wall-proportional scaffolding.

Decomposition (arithmetic, consistent across M73–M77 —
strongly indicated, not a direct measurement):

- **Untimed `Instant::now()` start-calls, ~3.7 ms.** Each
  timer pair is `let t = Instant::now(); work;
  local.x += t.elapsed();` — the duration recorded is
  [start, elapsed), so the start call itself (~50 ns at
  the 100 ns/pair calibration) sits OUTSIDE its bucket.
  Hit path: 8 pairs/element (inline, collect, winners,
  plumb1, identity, intern, drop, plumb2); miss path: 10.
  8 × 9194 + 10 × 11 ≈ 73,662 start-calls × ~50 ns ≈
  **3.68 ms**. M73 cross-check: its hit path built the
  style first (10 pairs/element) → 10 × 9205 × 50 ns ≈
  4.6 ms + ~1.5 ms scaffolding ≈ 6.1 ms, matching its
  measured remainder of 6.15 ms.
- **Genuine scaffolding, ~1.5 ms.** Loop + `is_element`
  checks over ~18k nodes, the untimed `raw_sorted`
  clone+sort per element, `Rc::new` snapshots on misses,
  the `local.x += …` adds themselves (~1 ns each).

This also explains the reconcile history: M73 reconciled
at 95.3% because its wall was 124 ms; M74+ reconcile at
~79% because the wall shrank 5× while the untimed
clock-read cost stayed ~4 ms absolute. The harness did
not get worse — the work it measures got faster.

Consequence: the only way to raise reconcile toward 90%+
is to remove PAIRS (fewer buckets) or to use a cheaper
clock — both out of scope for this milestone (the plan
§5 explicitly excludes reducing the pair count). That is
a design decision for a future milestone, not a defect
in this one.

Side finding — **the bench's overhead formula over-counts
by ~1.84 ms.** It charges 9 pairs/element + 1 per
hit/miss/collision (92,050 pairs = 9.21 ms), i.e. it
assumes every element pays the `customs` + `all_props`
timers. Only misses/collisions do (11 elements): actual
pairs are 8/hit + 10/miss = 73,662 (7.37 ms). The correct
formula would be `pair_cost × (8×elements +
2×(misses+collisions) + 1)`. The formula is NOT changed
here (plan §2.3: accounting unchanged; and changing it
would break corrected-wall comparability across
M74–M77). Effect: corrected walls M74–M77 are ~1.8 ms
too low in absolute terms; milestone-to-milestone
comparisons are unaffected (same formula both sides).
Fix the formula in a future milestone if corrected-wall
absolutes ever need to be quoted against an external
reference.

## §5 — Gates 2 and 3 (battery, regressions, drift)

Battery (`run-battery.sh`, 1155 s, one clean run, no restart
kill — `battery-progress.txt`):

| phase | M77 | M76 parent baseline |
|---|---|---|
| default | **1221 passed / 0 failed** | 1221 / 0 |
| real-text | **1241 / 0** | 1241 / 0 |
| no-default | **1221 / 0** | 1221 / 0 |
| stub (`veyra-js` no-default) | **45 / 0** | 45 / 0 |
| true-no-default | **70 passed / 47 failed** (exit 101, expected) | 70 / 47, failure set **byte-identical 47/47** (`tnd-set-m77.txt` vs M76, diff empty) |
| M11 style hash | **✓** (`0x6a9085a8656cf962`) | ✓ |
| M11 geometry hashes | **✓** | ✓ |
| fuzz | **2000/2000, 0 panics**, slowest 12,598 µs | 2000/2000 |

Cross-check sum 1221+1241+1221+45+70 = **3,798 passed /
47 failed** (the M75 lesson: the awk sum over `test
result:` lines double-counts the 2 standalone M11 phase
lines — the cross-check above is the correct count).

Feature-on tests (run separately, §1): reconcile
**1/1 unmodified**, differential M74 **4/4 unmodified**,
cascade **11/11**.

Regressions (`run-regressions.sh`, 1057 s): **72/73 in-run**,
only `playwright-wikipedia.mjs` — proven environmental with
the release 30 s copy (`rerun-wikipedia.log`:
`{"ok":true,"ms":4879}`, copy diff-verified and deleted) →
effective **73/73**. Note: the first regressions run was
killed by a runtime restart at 18/73; full re-run from
scratch per the M71–M76 precedent (partial tallies never
used). Raw **9/9** (`RAW: pass=9 fail=0`). Gate 3 **23/23**
(`GATE3: pass=23 fail=0`).

**Gate 2: PASS — zero drift.** Battery counts identical to
the M76 parent baselines in every phase; TND failure set
byte-identical; M11 hashes unchanged; fuzz clean;
regressions/raw/Gate 3 all green (Wikipedia proven
environmental). Differential 4/4 + cascade 11/11 +
reconcile 1/1 unmodified under feature-on. Shipped goto
48.65 vs 48.62 ms baseline.

## §6 — Ordered next steps

1. **Revert-or-keep decision (parent, §7).** Gate 1 was
   not met and the measured benefit is zero within noise.
   The plan orders no revert (unlike M76 §3.3, which did),
   so the change is kept as implemented. If the parent
   applies M76's ship-only-what-wins discipline here,
   revert is a clean removal: delete `LocalProfile` /
   `flush_local`, restore the 22 `add_*` fns, restore the
   call sites in `computed.rs` — no engine behavior
   depends on any of it (the shipped binary is cfg-off).
2. **Fix the overhead formula** (8×elements +
   2×(misses+collisions) + 1) if corrected-wall absolutes
   are ever quoted externally — ~1.84 ms at the anchor.
3. **Reconcile ≥ 90% needs fewer pairs or a cheaper
   clock** (§4) — a design decision, not a bug fix.
   Candidates: drop a bucket, or sample timings instead
   of timing every element.
4. **M78 — style sharing cache, LRU 32** (next chain
   step; hit-rate measurement first — the winner-identity
   table already proves 9194/9205 hits at the anchor, so
   a cross-page cache is the remaining lever, skipping
   the matching work too).
5. **M79 — Playwright-protocol implementation** (BiDi
   spec delta June → November 2026 WD diffed first).

## §7 — Parent verification (2026-11-13 ~01:40 WIB)

### §7.1 — What the parent did

Own debug + release builds (exit 0). Own differential tests
(4/4), cascade tests (11/11), reconcile test (1/1) — all
unmodified. Code reads: no `profile::add_*` reference remains
anywhere (grep exit 1); `LocalProfile` is a plain alias for
`StyleProfile` + `flush_local` (one `PROFILE.with` per pass);
cfg-gated `&mut LocalProfile` params in `compute_winners`
(:331) / `build_style` (:390); `compute_map` creates the
local (:803) and flushes once at :998; `compute_map_legacy`
passes a discarded default under cfg (:1564–1567).
Own profile bench (feature-on) + own shipped goto
(feature-off). Own battery (895 s), regressions, raw,
Gate 3. All drivers copied from `~/workspace/m76-logs-v/`
and diff-verified identical except `L=`.

### §7.2 — The no-win, confirmed on the parent's own run

The parent's profile bench ran under VM load (wall 39.74 ms
vs the builder's 25.36; calibration 112 vs 100 ns/pair;
shipped goto 83.45 ms vs the builder's idle 48.65) — the
absolutes are inflated ~1.5–1.7×, so verdicts rest on the
shape, as in M74/M75. The shape corroborates the eval:

- Remainder **6.44 ms absolute** (16.2% of the inflated
  wall) vs the builder's 5.25 ms idle. The remainder is
  absolute, not wall-proportional — it did not shrink when
  the wall inflated, and it did not shrink when the TLS
  accesses were removed. Parent reconcile on this run:
  (39.74 − 6.44) / 39.74 = **83.8%** — higher than the
  builder's 79.3% precisely because the wall inflated while
  the remainder stayed put. Reconcile is wall-dependent,
  not a property of the harness — this is independent
  corroboration of eval §4.
- Bucket values are the same quantities in the load band:
  all_props 0.12 ms (builder 0.06–0.07), B-2017 6.31 ms
  (builder 3.71), C-2017 winners 28.25 ms (builder 19.50),
  hits 9194 / misses 11 / collisions 0 (identical).
- Timer overhead 10.31 ms at 112 ns/pair — the pair cost
  itself is unchanged by the change, as the plan required.

The §4 arithmetic checks out exactly: hit path 8 pairs
(inline, collect, winners, plumb1, identity, intern, drop,
plumb2), miss path 10 (+ customs, + all_props);
8 × 9194 + 10 × 11 = 73,662 start-calls × ~50 ns ≈ 3.68 ms
+ ~1.5 ms scaffolding ≈ the measured ~5.25 ms remainder.
The M73 cross-check (10 pairs × 9205 × 50 ns ≈ 4.6 ms +
~1.5 ≈ 6.1 ms vs measured 6.15 ms) is consistent too.

### §7.3 — Adjudication: Gate 1 NOT met — correctly not met

Gate 1 (reconcile ≥ 90%, remainder ≤ 10%) is **NOT met**,
and the no-win is the right outcome. The §0 hypothesis —
the `add_*` TLS accesses are most of the remainder — is
disproven by two independent measurements: the builder's
before/after (wall −0.26 ms, remainder −0.02 ms) and the
parent's loaded run (remainder absolute ~6.4 ms with the
accesses already gone). A thread-local lookup + an
uncontended `RefCell` borrow costs ~2.4 ns; ~110k of them
cost ~0.26 ms. The plan's ~0.5 µs/element estimate was
wrong by ~200× — the parent's estimate, owned here.

The overhead-formula side finding (§4) is also correct
and the builder was right not to change it: the formula
charges 9 pairs/element while only misses pay customs +
all_props (8/hit + 10/miss = 73,662 pairs, not 92,050),
so corrected walls M74–M77 are ~1.84 ms too low in
absolute terms. Milestone-to-milestone comparisons are
unaffected (same formula both sides). Standing caveat
for future evals: do not quote a corrected-wall absolute
against an external reference without the corrected
formula. Fix it in a future milestone if that need arises.

### §7.4 — Revert or keep (the §6.1 decision, parent's call)

**KEEP.** M76's ship-only-what-wins discipline applies to
engine changes; this is a profiling-only, cfg-gated
harness change with zero effect on the shipped binary
(builder idle before/after 48.62 → 48.65 ms; Gate 2 zero
drift below). Reverting would churn code for zero
user-facing benefit and would discard a simpler harness
(one flush, 22 `add_*` fns gone) that the M78 hit-rate
measurement will use. Kept as a simplification, not as
a win — the Gate 1 NOT MET verdict stands unchanged.

### §7.5 — Zero drift (parent)

Battery (895 s, one clean run): default **1220/1**,
real-text **1240/1**, no-default **1220/1** in-run —
the single failure in each phase is two known flakes,
both isolated-passed: `m12_probe_layouts_stay_out_of_phases`
(0.02 s, the M74/M75 flake) and
`text::real::resolve_microbench::microbenchmark_split_sane`
(all 4 split-sane tests pass in 12.98 s; a timing-sensitive
M18-era test, and the VM was loaded during the parent's
battery run). Effective **1221/1241/1221/45**, stub 45/0,
true-no-default **70/47** with the failure set byte-identical
to M76 (47/47, diff empty), M11 style ✓ + geometry ✓,
fuzz **2000/2000**, 0 panics (slowest 13,856 µs).
Cross-check sum 3,798 passed / 47 failed — exactly the
M76 parent totals. Regressions **71/73 in-run** (only
`playwright-early-dcl.mjs` — isolated re-run passes,
`{"ok":true,"dclMs":3061}`, the known title race — and
`playwright-wikipedia.mjs` — proven environmental with
the release 30 s copy, `{"ok":true,"ms":4120}`, copy
diff-verified and deleted) → effective **73/73**;
raw **9/9**; Gate 3 **23/23**. Differential 4/4 +
cascade 11/11 + reconcile 1/1 on the parent's own run.

### §7.6 — Verdict

**M77 DONE as a measured no-win. Gate 1 NOT met
(correctly), Gate 2 PASS, Gate 3 PASS.** The harness is
now simpler (one flush per pass) but not measurably
cheaper: the remainder is the untimed clock-read cost
(~3.7 ms) + scaffolding (~1.5 ms), and raising reconcile
toward 90% needs fewer pairs or a cheaper clock — a
design decision for a future milestone, not a bug fix.
The change is kept as a simplification.

Next (chain, per El 2026-11-12 17:36): M78 sharing cache
(hit-rate measurement first), then M79 Playwright.
