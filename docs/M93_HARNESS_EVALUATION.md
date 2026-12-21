# M93 — Harness: overhead formula fixed, reconcile by chained timestamps

## §0 — What this milestone does

M77 closed with Gate 1 NOT met (correctly): reconcile 79.3%,
remainder ~5.25 ms. Its §4 decomposed the remainder and its
§7.6 deferred the design decision: fewer pairs or a cheaper
clock. This milestone settles it, plus the formula fix M77
found and did not make.

Two pieces, judged separately (plan §0):

- **(a) The overhead formula is wrong — fixed.** `bench.rs`
  charges 9 pairs/element; the code pays 8/hit + 10/miss +
  1 per pass. Verified by reading every `Instant::now()`
  site (§1) and by an independent recount from this run's
  own logged counts (§2).
- **(b) Reconcile ≥ 90% — by chained timestamps (B).**
  Fewer pairs (A) is MEASURED NO-WIN (§3): deleting the
  largest near-zero bucket moves reconcile 79.0% → 78.9%.
  A cheaper clock (C) is measured and dropped (§4):
  COARSE ticks at ~1 ms (useless for µs buckets, proven),
  TSC is 20 ns/call (not 10) with a suspicious 1.198 GHz
  rate on this shared vCPU. (B) threads one timestamp per
  element through the buckets, so the clock-call overhead
  lands INSIDE the buckets instead of in the remainder.

## §1 — The formula bug, verified from the code (not from M77)

Every `Instant::now()` site in `crates/veyra-style/src/computed.rs`
(13 sites, all cfg-gated `style-profiling`):

| site | where | paid by |
|---|---|---|
| `t_inline` (:374) | `compute_winners` | every element |
| `t_collect` (:384) | `compute_winners` | every element |
| `t_winners` (:392) | `compute_winners` | every element |
| `t_customs` (:530) | `build_style` | miss/collision only |
| `t_all_props` (:573) | `build_style` | miss/collision only |
| `t_walk` (:1175) | `compute_map` | once per pass |
| `t_plumb` (:1219) | `compute_map` | every non-sharing element |
| `t_identity` (:1288) | `compute_map` | every non-sharing element |
| `t_intern` (:1304) | `compute_map` | every non-sharing element |
| `t_drop` (:1332) | `compute_map`, hit arm | winner hit only |
| `t_content` (:1359, :1387) | `compute_map`, miss/collision arms | miss/collision only |
| `t_plumb2` (:1424) | `compute_map` | every non-sharing element |

Per-element totals on the bench path (no sharing cache —
`compute_node` passes none, so `sharing_hits = 0`):

- Winner hit: inline + collect + winners + plumb1 +
  identity + intern + drop + plumb2 = **8 pairs**.
- Miss/collision: the same 8, minus drop, plus customs +
  all_props + content = **10 pairs**.
- Per pass: walk = **1 pair**.

Exact total at the anchor (elements 9205, hits 9194,
misses 11, collisions 0): 8×9194 + 10×11 + 1 = **73,663
pairs**. M77's corrected formula,
`pair_cost × (8×elements + 2×(misses+collisions) + 1)`,
gives exactly 73,663 — and the `+1`'s origin is the
per-pass walk pair (`t_walk`, computed.rs:1175), verified
in code. M77's prose "73,662" is the per-element subtotal
without the walk pair — a 1-pair (100 ns) prose slip; the
formula itself is exact.

The old formula charges 9×elements + hits + misses +
collisions = 92,050 pairs at the anchor — i.e. it counts
`customs` + `all_props` as if every element paid them.
The same wrong model is written in the `profile.rs:19-23`
doc comment ("9 pairs per element (5 in the element
phases + 4 in `compute_map`) plus one pair per intern hit
… and one pair per winner miss/collision"). Both are fixed
by this milestone (§5).

Independent recount from this run's own logged counts
(§2 baseline log, `bench-baseline-profiling.log`):
old formula 98 ns × 92,050 = **9.02 ms** — exactly the
printed overhead. True pairs 73,663 × 98 ns = **7.22 ms**.
Over-count: **1.80 ms** (M77 said ~1.84 ms at 100 ns/pair;
same thing at this run's 98 ns calibration). Corrected
wall: old 24.67 − 9.02 = 15.65 ms; new 24.67 − 7.22 =
**17.45 ms**.

## §2 — Baseline (unmodified M92 tree, release, median of 7)

`bench-baseline-profiling.log` (full `veyra bench`,
profiling binary). Anchor numbers reproduce M77 within
cross-run variance — the sanity check the plan §2 demands:

| quantity | M77 after | M93 baseline (this run) |
|---|---|---|
| wall | 25.36 ms | **24.67 ms** |
| sum buckets | 20.10 ms (79.3%) | **19.48 ms (79.0%)** |
| (viii) remainder | 5.25 ms (20.7%) | **5.19 ms (21.0%)** |
| timer overhead (old formula) | 9.21 ms | **9.02 ms** |
| calibration | 100 ns/pair | **98 ns/pair** |
| corrected wall (old formula) | 16.15 ms | **15.65 ms** |
| corrected wall (new formula) | ~18.0 ms | **17.45 ms** |
| (iv) all_props | 0.06 ms | **0.06 ms** |
| hits / misses / collisions | 9194 / 11 / 0 | **9194 / 11 / 0** |

Bucket detail (baseline): inline 0.68, collect 5.94
(matching 3.04, clone/push 2.90), winners 5.01,
all_props 0.06, identity 1.15, intern 0.93, fresh-drop
0.79, customs 0.00, walk 1.53, plumbing 3.38. B-2017
all_props 2.88 ms (M92 parent fixed runs: 2.95–5.63;
the B cell's own run-to-run noise, M92 §7.2).

Remainder decomposition (M77's model, re-checked on
this run): untimed start-calls 73,663 × ~49 ns ≈
**3.61 ms** + genuine scaffolding ≈ **1.58 ms** =
5.19 ms. ✓ The model still closes.

## §3 — Candidate (A): fewer pairs — MEASURED NO-WIN

Variant: delete the `t_drop` timer (`bench-A-nodrop.log`).
`drop_fresh` is the largest near-zero bucket (0.79 ms raw
over 9,194 hits) — deleting its timer is (A)'s best shot:
the bucket's real work is only ~0.33 ms (0.79 raw minus
~0.46 ms of clock overhead inside the bucket), so the
arithmetic predicts remainder −0.13 ms at most.

Measured (release, median of 7):

| quantity | baseline | (A) no-drop timer |
|---|---|---|
| wall | 24.67 ms | 23.20 ms |
| sum buckets | 19.48 ms (79.0%) | 18.31 ms (78.9%) |
| (viii) remainder | 5.19 ms (21.0%) | 4.89 ms (21.1%) |
| calibration | 98 ns/pair | 92 ns/pair |

Reconcile **79.0% → 78.9%: no movement**. The remainder
fell 0.30 ms but the wall fell 1.47 ms too (faster session:
calibration 92 vs 98 ns; collect 5.94 → 5.69, walk 1.53
→ 1.36) — the ratio is the robust comparator and it did
not move. The plan §2/§3(A) arithmetic ("each removed
pair/element saves ~0.46 ms") counts only the untimed
saving and omits the other side: deleting a timer moves
its bucket's work INTO the remainder. Net per deleted
pair = (bucket's real work) − (untimed clock cost of the
pair). For drop_fresh that is 0.33 − 0.46 = −0.13 ms;
for every other bucket it is positive (plumbing ~+0.78,
walk +1.53). (A)'s ceiling over ALL deletable pairs is
~0.13 ms — two orders of magnitude short of the ~2.7 ms
the 90% bar needs. **(A) is disproven as a mechanism, by
measurement, not by argument.** The variant is reverted
in full (computed.rs restored from `m93-logs/orig/`).

Note for the record: the variant's printed overhead
(8.47 ms) still used the old formula, which charges the
deleted drop pair — 9,194 phantom pairs ≈ 0.85 ms. The
variant's true pair count is 73,663 − 9,194 = 64,469.

## §4 — Candidate (C): a cheaper clock — measured, dropped

Standalone probe (`/tmp/clock_probe.rs`, `m93-logs/variants/clock-probe.log`),
10M-call loops on this VM:

| clock | cost/call | verdict |
|---|---|---|
| `Instant::now()` (bench cal.) | 49 ns (98 ns/pair) | the incumbent |
| `clock_gettime(CLOCK_MONOTONIC)` | 48.7 ns | identical — it IS `Instant` (vDSO) |
| `clock_gettime(CLOCK_MONOTONIC_COARSE)` | 9.1 ns | **dead: granularity** |
| `_rdtsc()` | 20.1 ns | **dropped: rate + risk** |

- **COARSE is dead, proven:** first value change after
  0.936 ms, delta 999,999 ns; 83 distinct values in
  100 ms (~1.2 ms per tick). A µs bucket read with COARSE
  returns 0 or 1,000,000 ns — the buckets would be
  meaningless. The plan §3(C) asked for proof, not an
  assertion; here it is.
- **TSC is dropped:** 20.1 ns/call is cheaper than
  Instant's 49 ns, but not the assumed ~10 ns — and the
  rate measured **1.198 GHz** over 2 s on this shared
  vCPU (a fixed-rate TSC should read ~2–3 GHz; the low
  rate smells of frequency scaling / a virtualized TSC,
  so tick→ns conversion would drift). 5 s scan:
  15,812,522 samples, 0 backwards jumps (no unsynced-TSC
  evidence — but absence in 5 s on a migrating thread is
  weak evidence, not proof). Even at face value, TSC
  without chaining gives untimed ≈ 73,663 × 20 ns =
  1.47 ms → remainder ≈ 3.05 ms → reconcile ≈ 87.6%:
  still short of 90%. It cannot beat (B) and carries
  rate risk (B) does not have. Dropped.

## §5 — What ships

### (a) The formula fix — SHIPPED

`crates/veyra-cli/src/bench.rs`:

- The overhead line is now TWO lines, labelled (plan §4):
  the old formula (superseded, kept exactly one milestone
  for comparability) and the new reads-based formula.
- New formula: `pair_cost × reads / 2`, where
  `reads = 9×hits + 11×(misses+collisions) +
  2×sharing_hits + 2` (walk pair). At the anchor: 82,869
  reads.
- The stale calibration comment ("7 pairs per element",
  wrong since M74) now describes the chained scheme.

`crates/veyra-style/src/profile.rs:19–23`: the doc comment
that encoded the same wrong model ("9 pairs per element")
now describes the chained reads and the exact counts.

Independent verification (Gate 1 requirement):
`m93-logs/verify-formula.py` recomputes both overhead
lines from the logged counts alone. On the final run:
old 10.31 ms = recomputed 10.31 ms; new 4.64 ms =
recomputed 4.64 ms; reads 82,869 = recomputed 82,869 —
**VERIFY-OK**. (It also reproduces the M92 tree's own
discrepancy from the baseline run: old formula 9.02 ms vs
true pairs 7.22 ms — the 1.80 ms over-count, §2.)

### (b) Chained timestamps (B) — SHIPPED

`crates/veyra-style/src/computed.rs`:

- One `Instant` chain per element, threaded through
  `compute_winners` / `build_style` / `compute_map` as a
  cfg-gated `&mut Instant` parameter (feature off: the
  parameter and every stamp vanish — the code is exactly
  the old code).
- Pattern: work, then stamp — `let n = Instant::now();
  local.x += n - *t; *t = n;` — the stamp closes bucket
  N and opens N+1 with one read.
- The gaps between stamps land in the FOLLOWING bucket's
  interval, mechanically: raw_sorted clone+sort → identity
  (it prepares the identity hash's input), sharing check →
  inline, match dispatch → intern, cache insert → plumb2.
  The identity bucket grows by the measured prep cost
  (+0.66 ms at the anchor: 1.15 → 1.81 ms) — honest
  attribution, not hidden overhead.
- The inter-element loop work is NOT chained across
  elements: it stays untimed, in the remainder, where it
  belongs. Chaining across elements would misattribute
  loop scaffolding to plumbing.
- The per-pass walk pair is kept as a pair (2 reads).
- The test-only legacy path (`compute_map_legacy`) passes
  a discarded `Instant`, mirroring the discarded
  `LocalProfile` it already passed (M77 comment).

Measured (release, median of 7, two runs):

| quantity | M93 baseline | (B) run 1 | (B) final run (loaded) |
|---|---|---|---|
| wall | 24.67 ms | **21.58 ms** | 35.69 ms |
| sum buckets | 19.48 ms (79.0%) | **20.77 ms (96.3%)** | 34.29 ms (96.1%) |
| (viii) remainder | 5.19 ms (21.0%) | **0.81 ms (3.7%)** | 1.39 ms (3.9%) |
| calibration | 98 ns/pair | 94 ns/pair | 112 ns/pair |
| identity | 1.15 ms | 1.81 ms | 2.27 ms |
| intern | 0.93 ms | 1.04 ms | 1.75 ms |
| fresh-drop | 0.79 ms | 0.88 ms | 1.82 ms |
| plumbing | 3.38 ms | 3.51 ms | 5.07 ms |
| walk | 1.53 ms | 1.39 ms | 2.26 ms |
| B-2017 all_props | 2.88 ms | 3.49 ms | 4.15 ms |

Reconcile **96.3% / 96.1%** — both runs clear the 90%
bar by a wide margin; the remainder is 0.81 / 1.39 ms
against the ≤ 2.5 ms bar. The two runs agree on the
RATIO (96.3% vs 96.1%) while the absolutes differ by the
loaded-VM factor (~1.6×) — the ratio is the load-invariant
quantity, and it is stable.

Remainder accounting, final run: chain edges
50 ns × 9,205 ≈ 0.46 ms + inter-element loop work
(`is_element` checks over ~18k nodes, loop, `elements += 1`)
≈ 0.35 ms + count-adds landing in the gaps ≈ 0.1 ms +
session noise ≈ 0.5 ms = 1.39 ms. The 0.81 ms run-1
remainder closes as 0.46 + 0.35 = 0.81 ms exactly.

`profile_buckets_reconcile` (`profile.rs:215`) passes
UNMODIFIED (test run: 66/66 in `veyra-style` with the
feature on, `test-style-profiling.log`).

The M78 probe is unchanged in behaviour: sharing_hits
9193/9205 cold, 9205/9205 warm, 1150/9204 classed —
identical in every run; cold-vs-anchor cut moves only
because the anchor wall moved (73.7% → 67.7% → 70.2%).

### (c) `goto-timing.mjs` exit fix — SHIPPED

`crates/veyra-devtools/tests/client/goto-timing.mjs`:

1. The 10 s reject timer in `startServer` is now cleared
   on success (`clearTimeout(killer)`) — a pending timer
   kept the node loop alive after the JSON was printed.
2. After the `finally` closes the fixture server, the
   script exits explicitly: `srv.close(cb)` with a 500 ms
   fallback, then `process.exit(0)`. On the failure path
   the exception propagates past the exit call, so
   failures still exit non-zero.

Verified: `node goto-timing.mjs` (NO `timeout` wrapper)
prints its JSON and exits 0 in **4.08 s** total
(`goto-timing-after.log`). M92 run 2 had to be killed
after its JSON was written; that symptom is gone.

Shipped-path cross-check (feature-off binary, same run):
wiki gotoDcl median **67.29 ms** (bench-after-shipped:
67.21 ms — the two harnesses agree). The historical
idle-VM band for this number is 48–49 ms (M74/M76); this
run is on a loaded VM (calibration 112 ns in the final
profiling run vs 94–98 ns idle) — the parent's idle
re-run adjudicates the absolute. The cfg-gated change
cannot affect the feature-off path by construction, and
the shipped bench's style phase (12.85 ms) sits at the
M92 anchor (13.46 ms, M90 re-baseline).

### Per-candidate table (plan §3)

| candidate | pairs/element after | untimed clock cost after | remainder after | reconcile after | buckets lost | verdict |
|---|---|---|---|---|---|---|
| (A) fewer pairs (delete drop timer) | 8/hit (7 on the drop) | ~3.15 ms | 4.89 ms | 78.9% | drop_fresh (reads 0) | **NO-WIN — measured** |
| (B) shared-boundary timestamps (chained) | — (reads: 9/hit, 11/miss) | ~0.46 ms (chain edges only) | **0.81 ms** | **96.3%** | none | **SHIPPED** |
| (C) cheaper clock — COARSE | 8/hit + 10/miss | ~0.08 ms | — | — | all (useless) | **DEAD — proven by measurement** (tick ~1 ms) |
| (C) cheaper clock — TSC | 8/hit + 10/miss | ~1.47 ms | ~3.05 ms (projected) | ~87.6% (projected) | none | **DROPPED** (20 ns/call, 1.198 GHz rate unproven, still < 90%) |
| (C) cheaper clock — MONOTONIC | = Instant | = Instant | — | — | none | **DEAD** (48.7 ns = Instant; it IS Instant) |
| (D) fallback (formula only) | unchanged | unchanged | 5.19 ms | 79.0% | none | not needed — (B) shipped |

## §6 — Comparability: the corrected-wall series, recomputed

Plan §4: recompute M74–M77 from the numbers already
logged in their eval docs. All runs share the fixture
counts 9194 hits / 11 misses / 0 collisions (deterministic
for the wiki fixture; identical in every logged run
M74–M93), so the only per-run inputs are wall and
pair_cost.

| run | wall | pair_cost | old overhead | old corrected | new overhead | new corrected |
|---|---|---|---|---|---|---|
| M74 builder | 23.60 | 98 ns | 9.02 | 14.58 | 7.22 | **16.38** |
| M74 parent | 38.31 | 108 ns | 9.94 | 28.37 | 7.96 | **30.35** |
| M75 run 3 (loaded) | 40.45 | 118 ns | 10.86 | 29.59 | 8.69 | **31.76** |
| M76 parent | 27.59 | 100 ns | 9.21 | 18.38 | 7.37 | **20.22** |
| M77 baseline | 25.62 | 100 ns | 9.21 | 16.41 | 7.37 | **18.25** |
| M77 after | 25.36 | 100 ns | 9.21 | 16.15 | 7.37 | **17.99** |
| M93 baseline | 24.67 | 98 ns | 9.02 | 15.65 | 7.22 | **17.45** |
| M93 (B) run 1 | 21.58 | 94 ns | 8.65* | 12.93* | 3.89† | **17.69** |
| M93 (B) final (loaded) | 35.69 | 112 ns | 10.31* | 25.38* | 4.64† | **31.05** |

\* Old-formula line on a chained run: a counterfactual
(the code no longer makes pairs). Kept for the dual-report.
† Reads-based overhead (82,869 reads × pair_cost/2).

Reading: every corrected wall quoted M74–M77 was **~1.8 ms
too low** (the plan's estimate; exact per run: M74 +1.80,
M75 +2.17, M76 +1.84, M77 +1.84). The corrected series now
reads 16.38 / 30.35 / 31.76 / 20.22 / 18.25 / 17.99 /
17.45 — and M93 (B)'s 17.69 ms (idle-comparable run) sits
exactly on the M77-after → M93-baseline trend (17.99 →
17.45 → 17.69), i.e. the shipped (b) change costs nothing
on the corrected wall: the wall drop 24.67 → 21.58 ms is
the removed clock calls, and the corrected wall is
unchanged within noise, as it must be — the corrected wall
subtracts the harness's own timer cost, and (B) removed
most of it.

M73 is excluded from the series by design: its hit path
paid 10 pairs/element (pre-M74 identity, style built
first), so neither formula applies to it.

### Gates (builder's runs)

- Gate 1 (bench): **PASS** — reconcile 96.3% / 96.1% ≥ 90%,
  remainder 0.81 / 1.39 ms ≤ 10% of wall; formula verified
  by `verify-formula.py` (VERIFY-OK on the final log);
  B-2017 all_props 3.49 / 4.15 ms inside the M92 parent
  band (2.95–5.63 ms); calibration 94 / 112 ns/pair.
- Gate 2 (battery, builder's `run-battery.sh`,
  `m93-logs/battery-*.log`): **PASS** — default **1394/0**,
  real-text **1414** (1413 passed + 1 known flake,
  `m18_microbenchmark_split_sane`, proven by isolated
  re-run: ok, `rerun-m18.log`), no-default **1394** (1393
  passed + 1 environmental failure,
  `unresolvable_host_is_a_dns_error` — a DNS test that
  passed in the default run of the same battery and passes
  in isolated re-run, `rerun-dns.log`; unrelated to this
  milestone's cfg-gated style code), stub **52/0**,
  true-no-default **71/47** (exit 101, expected),
  M11 style ✓ + geometry ✓, fuzz **2000/2000, 0 panics,
  slowest 13,311 µs** (`fuzz.log`). All M92 anchors
  reproduced.
- Gate 3 (builder's drivers, `m93-logs/`): **PASS** —
  regressions **91/91 effective** (90 pass + 1 proven
  flake: `playwright-wikipedia.mjs` — the 30 s / release
  re-run passes in 4,793 ms, bodyChars 146,742,
  `rerun-wikipedia-30s.log`; the 30 s copy was diff-verified
  and deleted), raw **9/9**, Gate 3 **23/23**, probes
  **CDP 11/11 + BiDi 11/11** (`load` ok on all 11 sites,
  both drivers).

## Verdict (builder)

**(a) SHIPPED. (b) SHIPPED — reconcile 96.3%.** The
formula over-count is corrected and independently
verified; the chained-timestamp harness raises reconcile
from 79.0% to 96.3% with zero buckets lost, zero engine
behaviour change (all edits cfg-gated `style-profiling`),
and every M92 anchor reproduced (battery, fuzz, M11,
regressions, raw, Gate 3, probes, shipped bench). The
dual-report old-formula line exists for exactly one
milestone — M94 may delete it.

## §7 — Parent adjudication

### §7.1 — Code read (parent)

Read in full, against the plan and the builder's §§1/5:

- **`bench.rs` formula (lines 2172–2220).** The dual-report is
  exactly as specified: the old line is byte-identical to the
  M74–M92 formula (`9×elements + hits + misses +
  collisions`), labelled SUPERSEDED; the new line is
  `pair_cost * reads / 2` with `reads = 9×hits +
  11×(misses+collisions) + 2×sharing_hits + 2`. The comment
  block states the read counts and their origin. One check
  the parent did by hand: at the anchor (9194 hits, 11
  misses, 0 collisions, 0 sharing) reads = 82,746 + 121 + 2
  = 82,869 — matches the printed value in both parent runs.
- **`computed.rs` chained timestamps.** The stamp pattern is
  uniform: `let n = Instant::now(); local.x += n - *t; *t
  = n;` — one read closes a bucket and opens the next.
  Counted in the current code: chain open once per element
  (:1236), plumb1 (:1242), 3 stamps in `compute_winners`
  (:383, :393, :414), customs + all_props in `build_style`
  (:566, :635), identity (:1318), intern (:1338), drop
  (:1360, hit arm) / content (:1387, :1417, miss/collision
  arms), plumb2 (:1456). Hit path: open + 8 stamps = 9
  reads; miss/collision: open + 10 stamps = 11 reads;
  sharing hit: open + plumb1, then `continue` = 2 reads;
  walk stays a pair (`t_walk` :1184 + `t_walk.elapsed()`),
  2 reads per pass. The formula's counts are exact.
  Feature-off: every stamp and the chain binding are
  `#[cfg(feature = "style-profiling")]` — the shipped path
  is the old code. The legacy path passes a discarded
  `Instant` (:2072), mirroring the discarded `LocalProfile`
  it already passed; it is test-only and the bench never
  routes through it.
- **`profile.rs` doc comment.** The wrong "9 pairs per
  element" model is replaced by the chained-reads model
  with the exact counts (9/hit, 11/miss, 2/sharing, 2 walk)
  and the old pair totals (73,663) stated for the record.
- **`goto-timing.mjs`.** `clearTimeout(killer)` on the
  success path (:98) — the 10 s reject timer in
  `startServer` was the lingering handle; the `finally`
  closes the fixture server with a 500 ms fallback, then
  `process.exit(0)` at module level. On the failure path
  the exception propagates past the exit call, so failures
  still exit non-zero. Verified by the parent's own run in
  §7.3 (no `timeout` wrapper).
- **§1's 13-site table, checked against
  `m93-logs/orig/computed.rs`.** 13 `Instant::now()` sites,
  line numbers as listed (t_inline :374, t_collect :384,
  t_winners :392, t_customs :530, t_all_props :573, t_walk
  :1175, t_plumb :1219, t_identity :1288, t_intern :1304,
  t_drop :1332, t_content :1359/:1387, t_plumb2 :1424).
  The `+1`'s origin is the per-pass walk pair — verified,
  and M77's prose "73,662" is a 1-pair slip as the builder
  says; the formula itself was exact.
- **(A) variant reverted.** The (A) change (deleted drop
  timer) does not survive in the tree: `drop_fresh` still
  has its own stamp (:1360) and its own bucket (1.04–1.06
  ms in the parent's runs). The builder's `orig/` copies
  are the pre-change files, not a revert artifact left in
  the tree.

### §7.2 — Gate 1 adjudication (parent runs)

Parent's own bench runs on the M93 tree (release, median
of 7): a diagnostic run (temporary per-pass print, since
removed — `bench.rs` restored byte-identical, md5
`5c385970…`, zero `PARENT-DIAG` occurrences) and a clean
run on the exact shipped tree.

| quantity | builder (B) run 1 | builder (B) final | parent diag | parent clean |
|---|---|---|---|---|
| wall | 21.58 ms | 35.69 ms | 22.71 ms | **22.54 ms** |
| sum buckets | 20.77 ms (96.3%) | 34.29 ms (96.1%) | 21.84 ms (96.1%) | **21.65 ms (96.0%)** |
| remainder | 0.81 ms (3.7%) | 1.39 ms (3.9%) | 0.88 ms (3.9%) | **0.89 ms (4.0%)** |
| calibration | 94 ns/pair | 112 ns/pair | 98 ns/pair | **102 ns/pair** |
| B-2017 all_props | 3.49 ms | 4.15 ms | 3.24 ms | **3.20 ms** |
| identity | 1.81 ms | 2.27 ms | 1.73 ms | **1.77 ms** |
| new overhead / reads | — / 82,869 | 4.64 ms / 82,869 | 4.06 ms / 82,869 | **4.23 ms / 82,869** |
| new corrected wall | 17.69 ms | 31.05 ms | 18.65 ms | **18.31 ms** |

**Gate 1: PASS.** Reconcile 96.0% (parent clean) against
the ≥90% bar, remainder 0.89 ms against the ≤10% bar —
reproduced in two parent runs and two builder runs, in
different sessions, with the ratio stable (96.0–96.3%)
while the absolutes move with VM load. B-2017 all_props
3.20 ms sits inside the M92 parent band (2.95–5.63 ms).
The formula is verified independently on the parent's
own logs: `verify-formula.py` VERIFY-OK on both the diag
log and the clean log (old 9.02/9.39, new 4.06/4.23,
reads 82,869 — all recomputed from the logged counts).

**The clock-cost question (parent probe).** The parent
did not take the calibration on trust: a standalone probe
(`m93-logs-v/clock-probe-parent.rs`, rustc -O) measures
back-to-back `Instant::now()` at **50 ns/call**, a
now()+elapsed() pair at **105 ns/pair**, `elapsed()` alone
at **55 ns/call**, and a calibration-loop replica at
**98 ns/pair**. So `pair_cost` is accurate, and
`elapsed()` DOES cost a full `now()` — the parent's probe
corroborates the builder's §4 figures for Instant and
MONOTONIC (48.7 ns). The builder's standalone probe log
also shows an `Instant::now()` loop at 129 ns/call; that
figure carries the probe's own accumulator overhead and
the builder correctly did not use it — the bench
calibration (98 ns/pair, reproduced by the parent) is
the operative number. COARSE (9.1 ns, first tick change
0.936 ms, 83 distinct values in 100 ms) and TSC (20.1
ns, 1.198 GHz rate, 0 backwards jumps in 15.8M samples)
are accepted from the builder's logged probe
(`m93-logs/variants/clock-probe.log`) — the numbers in
the log match the eval §4 exactly, and the parent's probe
independently confirms the Instant side of the same table.

**On the remainder model (a correction, not a blocker).**
M77's prose model — remainder = untimed start-calls
(73,663 × ~50 ns ≈ 3.61 ms) + scaffolding (~1.58 ms) —
closes numerically, but it counts only ONE `now()` per
pair and the parent's probe proves a pair costs TWO
(105 ns). The old code's pairs sit in gaps between
timed intervals (verified: `compute_winners` runs between
the plumb close and the identity start; `build_style`
between the intern close and the content start), so the
exact split of the ~7.4 ms of old-scheme clock cost
between remainder and buckets is not resolved by the
model as stated — roughly one call's worth per pair lands
in the remainder and the other inside the following
bucket. This does NOT touch the gate: the corrected wall
subtracts the TOTAL clock cost (pairs × pair_cost), which
is exact regardless of where the calls land, and the
reconcile itself is measured, not modelled. The §6 series
is therefore accepted as written — and the parent
spot-checked its inputs against the M74–M77 evals: M74
builder wall 23.60 / 98 ns, M74 parent 38.31 / 108 ns
(`WINNER_HASH_EVALUATION.md:148,462-463`), M75 run 3
40.45 / 118 ns (`WINNER_SELECTION_EVALUATION.md:115,357`),
M76 27.59 / 100 ns, M77 25.62 / 25.36 / 100 ns
(`HARNESS_EVALUATION.md:82`). The recomputed new
corrected walls check out arithmetically (e.g. M74
builder 23.60 − 73,663×98 ns = 16.38). The parent's own
new corrected wall, 18.31 ms, sits on the trend
(17.99 → 17.45 → 17.69 → 18.31) within session noise —
the shipped (b) change costs nothing on the corrected
wall, as it must.

**Per-pass diagnostic.** The temporary print showed
per-pass remainders tight in every series (anchor group:
749–916 µs across 7 passes; larger series 0.73–1.74 ms),
so the median-of-medians arithmetic is not hiding a
spread — the 0.8–0.9 ms remainder is a stable per-pass
fact, closing as 9,205 open reads × ~50 ns (0.46 ms) +
inter-element loop work (~0.35 ms).

**Candidates, accepted.** (A) is a measured no-win the
parent accepts on the mechanism, not just the number:
deleting a timer moves its bucket's work into the
remainder, so the net per deleted pair is (bucket's real
work) − (untimed clock cost) — for drop_fresh 0.33 −
0.46 = −0.13 ms, and every other bucket is positive; the
plan's §3(A) arithmetic was incomplete exactly as the
builder says. (C) is dropped on measurement: COARSE is
proven useless for µs buckets, TSC at 20 ns/call still
projects ~87.6% (< 90%) and carries an unproven 1.198
GHz rate on this shared vCPU. (B) ships on the numbers
above, with zero buckets lost.

### §7.3 — Gate 2/3 adjudication (parent runs)

**Battery (parent, `m93-logs-v/`, 06:22–06:33 WIB, 10.5 min).**

| phase | M93 parent | M92 parent | builder |
|---|---|---|---|
| default | **1394/0** | 1394/0 | 1394/0 |
| real-text | **1414/0** | 1414/0 | 1413 + 1 flake |
| no-default | **1394/0** | 1394/0 | 1393 + 1 env |
| stub | **52/0** | 52/0 | 52/0 |
| true-no-default | **71/47**, exit 101 | 71/47 | 71/47 |
| fuzz | **2000/2000**, 0 panics | 2000/2000 | 2000/2000 |
| M11 style / geometry | **✓✓** | ✓✓ | ✓✓ |
| cross-check | **4325/47** | 4325/47 | 4325/47 |

The TND failure set (47 lines, extracted with the
`^test.* \.\.\. FAILED` rule only) diffs EMPTY against
M92 — byte-identical. The parent's run is cleaner than
the builder's: neither of the builder's two flakes
reproduced (the `m18_microbenchmark_split_sane` realtext
flake and the `unresolvable_host_is_a_dns_error`
nodefault environmental failure both pass here), so no
isolated re-runs were needed. Fuzz slowest iteration
24,144 µs on iteration #0 — a first-iteration warmup
figure, not a regression (builder 13,311 µs; the M92
parent figure was 15,479 µs; the slowest-iteration
number moves with which iteration is cold).

**Gate 2: PASS.** Every tally matches the M92 anchor
exactly, TND set identical, no flakes in this session.

**Gate 3 (parent, `m93-logs-v/`, 06:33–06:46 WIB,
12.9 min total, all three drivers exit 0).**
REGRESSIONS **91/91**, RAW **9/9**, GATE3 **23/23** —
cleaner than the M92 parent run (90/91, the one failure
being the known Wikipedia flake, which did not
reproduce here).

Modern probes: CDP **11/11 firstFailure null**, BiDi
**11/11 firstFailure null** (11 site lines each, 11 null
firstFailures each). The old M43 probe: Wikipedia goto
**passed in 8,944 ms** (M92 parent: the goto itself hit
the 10 s timeout) — only the screenshot step hit its
10 s font-wait timeout (`waiting for fonts to load`),
and the script still exits 0 (it reports the failure,
it does not fail on it). textContentLength 146,742
matches the Wikipedia anchor exactly. The screenshot
timeout is live-site environmental — M93 changes no
engine code — and the outcome is strictly better than
M92's (goto passed; only the font-wait step timed out).

**goto-timing exit (c), parent-verified.** Run WITHOUT
any `timeout` wrapper: `node goto-timing.mjs` exits 0
in 2.8 s, one JSON line, `"ok":true`. Feature-off
cross-check against the M92 parent band (same release
binary shape, idle VM): wiki gotoDcl median **37.7 ms**
(M92 parent 34.74/35.00), heavy-sub **10.1**
(11.23/8.62), heavy-js **92.49** (92.01/87.63),
startupMs **17.54** (16.55/16.53). All in band. The
first startup (230.89 ms) and first evaluate (179.34
ms) samples are cold-start outliers; the medians are
clean. The builder's loaded-session 67.29 ms wiki
figure vs its shipped bench 67.21 ms is the same
session-load story as M92 §7.2 — absolutes move with
the session, the harness change costs nothing.

**Gate 3: PASS.**

### §7.4 — Keep decision

Both pieces ship: (a) the corrected reads-based
overhead formula (with the old line kept, labelled
SUPERSEDED, for exactly this one milestone) and (b)
the chained-timestamp reconcile. This is a
harness-only milestone: the chained stamps are
cfg-gated behind `style-profiling` (feature-off = the
old code exactly, and the debug + release feature-off
builds were rebuilt before the gates), and the
feature-off goto numbers above sit in the M92 parent
band. (A) stays reverted — a measured no-win on its
own mechanism (§7.2). (C) stays dropped — COARSE is
proven useless for µs buckets and TSC projects below
the bar on an unproven clock rate. The old-formula
dual-report line is an open item for M94 (delete it),
not a reason to hold this milestone.

### §7.5 — Zero drift

Battery, TND set, fuzz, M11, cross-check: identical
to M92. Gate 3: 91/91 vs the M92 parent's 90/91, the
difference being the Wikipedia flake not reproducing.
Probes: 11/11 on both drivers vs M92's CDP 10/11 +
BiDi 11/11, the CDP miss again being the same
Wikipedia goto timeout that passed this time. The
parent's new corrected wall, 18.31 ms, sits on the
M74–M77 recomputed trend (17.99 → 17.45 → 17.69 →
18.31) within session noise. The goto-timing
feature-off absolutes sit in the M92 parent band.
Nothing moved that should not have moved; nothing
that moved is attributable to the harness change.

### §7.6 — Verdict

**M93 DONE.** (a) shipped: the bench overhead
formula now counts what the code actually pays
(82,869 reads, 4.23 ms at the anchor, down from the
old formula's 9.39 ms on 92,050 phantom pairs), and
the M74–M77 corrected-wall series is restated ~1.8 ms
higher. (b) shipped: chained timestamps reconcile
**96.0%** on the parent's clean run (96.1–96.3%
across four runs in two sessions), against the ≥90%
bar. (A) measured no-win, reverted. (C) measured,
dropped. (c) the `goto-timing.mjs` exit fix shipped
and is parent-verified without a `timeout` wrapper.

Open items carried forward: delete the old-formula
dual-report line (M94 candidate — it was kept for
exactly one milestone); the insert bucket (~2.4 ms
at B-2017) is still the whole remaining fill (M92 §6
— needs a different map shape, separate milestone);
the remainder-model prose in M77 §4 stands corrected
by §7.2 (no doc edit unless El asks).

