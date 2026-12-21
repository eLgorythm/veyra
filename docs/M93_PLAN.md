# M93 — Fix the bench overhead formula; raise style-profile reconcile to ≥90%

## §0 — Scope and the deferred design decision

M77 closed with Gate 1 NOT met (correctly): reconcile 79.3%,
remainder ~5.25 ms at the wiki-scale anchor. Its §4 decomposed
the remainder arithmetically and its §7.6 deferred the design
decision to a future milestone: **raise reconcile toward 90%
by removing PAIRS (fewer buckets) or by using a cheaper clock**.
This milestone is that decision, plus the formula fix M77's
§4 found and deliberately did not make.

Two separable pieces, judged separately:

- **(a) The overhead formula is wrong and must be fixed.**
  `bench.rs:2169` charges `pair_cost × (9×elements +
  intern_hits + intern_misses + intern_collisions)` — 9 pairs
  per element — while only misses/collisions pay the `customs`
  + `all_props` timers. Actual pairs are 8/hit + 10/miss =
  73,662 at the anchor (8×9205 + 2×11), not 92,050. The
  formula over-counts by ~1.84 ms, so every corrected wall
  quoted M74–M77 is ~1.84 ms too low in absolute terms.
  This is a pure accounting correction in profiling-only,
  cfg-gated code. It ships if verified correct, even if (b)
  ends no-win (M77 §7.4 keep-precedent: harness-only, zero
  shipped-binary effect).
- **(b) Reconcile ≥ 90%.** The remainder is ~3.7 ms of
  untimed `Instant::now()` start-calls (73,662 × ~50 ns)
  + ~1.5 ms genuine scaffolding, stable in absolute terms
  while the wall fell 124 ms → ~25 ms. At a ~25 ms wall,
  90% reconcile means remainder ≤ ~2.5 ms — ~2.7 ms must
  come out of the untimed clock-read cost, i.e. roughly
  6 pairs/element worth of start-calls (one pair/element
  ≈ 0.46 ms at the anchor). Removing 6 of 8–10 pairs
  guts the bucket granularity M73–M92 built the bench
  around; that is the tension. Candidates are §3. If
  neither candidate reaches 90% without destroying bucket
  usefulness, report MEASURED NO-WIN, revert (b), keep (a)
  — a no-win is a valid outcome (M76/M77 precedent), but
  it must be MEASURED, not assumed.

Out of scope: any engine behaviour change; any change to
the shipped (feature-off) binary's timing; any change to
the M92 (c) fill itself; the (b) lazy-fill redesign (M92
closed it); parse profiling (the largest wiki-goto phase
is a separate milestone, not this one).

Bundled hygiene from M92 §6: `goto-timing.mjs` does not
exit after printing (node lingers with the fixture server
alive; M92 runs 3–4 used `timeout 180`, run 2 had to be
killed). Fix it to exit cleanly after writing its JSON.
Small, testable, same harness area.

## §1 — The formula bug (verify, don't trust this plan)

- `crates/veyra-cli/src/bench.rs:2040` — `pair_cost`:
  1M-call loop, `(elapsed / n) * 2`, one pair = start + stop.
  Calibration prints ~100 ns/pair.
- `bench.rs:2169` — `let overhead = pair_cost * (9 *
  p.elements + p.intern_hits + p.intern_misses +
  p.intern_collisions);` and the print string says
  "9 pairs/element … + 1 pair/hit … + 1 pair/miss-or-
  collision".
- M77 §4's corrected formula: `pair_cost × (8×elements +
  2×(misses+collisions) + 1)`. Verify the `+1`'s origin
  before adopting it — it is presumably one pass-level
  pair (walk or the pass bracket); if no such pair exists
  in the code, the formula is `8×elements +
  2×(misses+collisions)` and the `+1` is dropped with a
  note saying why. Do NOT carry an unexplained constant.
- The hit path pays 8 pairs/element (inline, collect,
  winners, plumb1, identity, intern, drop, plumb2); the
  miss path pays 10 (+ customs, all_props). Confirm both
  counts by reading `computed.rs`'s timed regions
  (`profile.rs` is the accumulator; the pairs live in
  `compute_map`/`compute_node`), not by quoting M77.
- The "corrected wall" is an EVAL-side computation
  (wall − overhead); the bench prints wall, sum buckets,
  remainder, and overhead, not a corrected line. The
  formula fix therefore changes what every eval since
  M74 quotes. §4 handles comparability.

## §2 — The reconcile arithmetic (the bar, in ms)

Anchor (M77 after-run, release, wiki-scale, median of 7):
wall 25.36 ms, sum buckets 20.10 ms (79.3%), remainder
5.25 ms (20.7%), timer overhead 9.21 ms (old formula),
calibration 100 ns/pair, corrected wall 16.15 ms (old
formula — i.e. ~18.0 ms under the corrected formula).

Gate 1's reconcile bar, restated in absolute terms:
remainder ≤ 10% of wall at the anchor — ~2.5 ms at a
~25 ms wall. The untimed start-call cost is ~3.7 ms;
genuine scaffolding ~1.5 ms is presumably irreducible
without restructuring the loop (out of scope unless the
builder measures it as the binding constraint and the
parent agrees — do not smuggle a loop rewrite in).

Sanity check the builder MUST reproduce before changing
anything: re-run the bench on the unmodified M92 tree
(profiling + shipped) and confirm the anchor numbers
(wall ~25 ms, reconcile ~79%, remainder ~5.25 ms) within
cross-run variance (±2 ms wall, M77 §3). If the baseline
does not reproduce, stop and report — do not build on a
baseline you cannot reproduce.

## §3 — Candidates for (b) (measure all that survive §2, pick by numbers)

- **(A) Fewer pairs — merge buckets.** Merge pairs that
  the M73–M92 story no longer needs separately. Each
  removed pair/element saves ~0.46 ms of untimed cost
  at the anchor. Candidates the builder must cost
  individually (ms saved vs information lost): plumb1 +
  plumb2 into one plumbing bucket; drop_fresh folded
  into intern; walk folded into the pass bracket.
  Constraint: the buckets the gates still read must
  survive — `all_props` (M92's headline bucket),
  `winners`, `identity`, `intern` (hit/miss/collision
  counts feed the formula), `customs`. A merge that
  deletes one of those is not a merge, it is a
  different bench, and needs the parent's explicit
  agreement before it ships.
- **(B) Shared-boundary timestamps.** One `Instant::now()`
  call serves as both the close of bucket N and the open
  of bucket N+1, instead of a start + elapsed pair per
  bucket. This halves the clock reads on the hit path
  without deleting any bucket. The subtlety: the read
  itself must be charged to exactly one bucket (or to
  none, consistently) — the builder must show the
  accounting is exact, not approximately right, and the
  reconcile test (`profile.rs:215`,
  `profile_buckets_reconcile`) must still pass unmodified
  or be updated with a stated reason.
- **(C) A cheaper clock.** `Instant::now()` is vDSO
  `clock_gettime(CLOCK_MONOTONIC)` at ~50 ns/call.
  Measure before believing: `CLOCK_MONOTONIC_COARSE`
  is cheaper (~2–5 ns) but its granularity is a timer
  tick (~1–4 ms) — useless for µs buckets, and the
  builder must PROVE that with a measurement, not an
  assertion. TSC (`_rdtsc`) is ~10 ns but needs frequency
  calibration and is unsafe across core migration on a
  shared VM — measure it on THIS vm, do not import a
  benchmark from elsewhere. If (C) cannot beat (A)/(B)
  on measured numbers, drop it.
- **(D) Do nothing to the pairs; fix the formula only.**
  The fallback if (A)–(C) all fail the usefulness test:
  (b) ends MEASURED NO-WIN, (a) ships alone, and the
  eval records the corrected reconcile series (§4) as the
  new baseline for any future harness work.

The builder's eval §5 must contain a per-candidate table:
candidate, pairs/element after, untimed clock cost after,
remainder after, reconcile after, buckets lost (if any),
verdict. No candidate is adopted on argument alone.

## §4 — Comparability: the corrected-wall series M74–M77

Changing the formula breaks corrected-wall comparability
across M74–M77. Do BOTH:

1. **Dual-report in the M93 run.** Print the overhead
   under the old formula AND the new formula (two lines,
   labelled), and quote the corrected wall under both.
   The old-formula line exists for exactly one milestone
   so the M74–M92 series stays readable.
2. **Recompute the M74–M77 corrected walls** from the
   numbers already logged in their eval docs
   (`STYLE_PROFILE_EVALUATION.md` M74–M76 tables,
   `HARNESS_EVALUATION.md` §3 for M77 — wall, elements,
   hits/misses/collisions, pair_cost are all in those
   tables). Put the recomputed series in the M93 eval
   §6 as a table: milestone, wall, old corrected, new
   corrected. The new anchor is the M93 corrected wall.
   If any milestone's table lacks a needed input, say so
   explicitly — do not invent it.

## §5 — Gates

### Gate 1 — bench (release, wiki-scale, median of 7, same harness as M77 §3)

- Reconcile ≥ 90% AND remainder ≤ 10% of wall at the
  anchor (only if (b) ships; if (b) ends no-win, this
  line is recorded NOT MET with the per-candidate table
  as evidence).
- Formula verified by an independent count: a script or
  test that recomputes the pair total from the logged
  profile counts (elements, hits, misses, collisions)
  and matches the printed overhead under the new formula
  exactly. The old formula's 92,050 vs actual 73,662
  discrepancy must be reproducible from the M92 tree's
  own logs before the fix lands.
- Bucket values within noise vs the M92 parent bench
  (B-2017 all_props median ~4.18 ms is the anchor the
  (c) fill shipped; any bucket that moves more than
  cross-run variance needs a mechanism, not a shrug).
- Corrected wall (new formula) quoted against the §4
  recomputed series; calibration still ~100 ns/pair.
- `goto-timing.mjs` exits cleanly after printing (run
  it WITHOUT `timeout` and confirm the process ends).

### Gate 2 — zero drift (parent re-runs the battery)

M92 parent anchors: default 1394/0, real-text 1414/0,
no-default 1394/0, stub 52/0, TND 71/47 (failure set
byte-identical to M91), fuzz 2000/2000, M11 style ✓ +
geometry ✓, cross-check 4325/47. Any move needs a
mechanism; the harness change is cfg-gated and the
shipped binary must be byte-identical in behaviour —
prove it with feature-off `goto-timing.mjs` before/after
(M77: 48.62 → 48.65 ms).

### Gate 3 — regressions / raw / Gate 3 / probes (parent runs)

Regressions 91/91, raw 9/9, Gate 3 23/23, modern probes
11/11 both drivers. The known Wikipedia flake procedure
stands (release + 30 s proof) if it appears.

## §6 — Scope guards and logistics

- Profiling-only, cfg-gated harness change. No engine
  behaviour change, no new dependencies, no change to
  the M92 (c) fill, no change to any gate script's
  assertions except where §3 explicitly allows (and then
  only with a stated reason).
- Base tree is the M92 tree. Verify it by reproducing
  the §2 baseline before changing anything.
- Drivers: copy ALL FOUR suite drivers from
  `~/workspace/m92-logs-v/` to `~/workspace/m93-logs-v/`,
  update the hardcoded `L=` in EVERY one FIRST, diff all
  four against the M92 versions before the first run
  (M80/M92 lesson — a stale `L=` overwrites the previous
  milestone's logs).
- Logs: builder logs in `~/workspace/m93-logs/`, parent
  logs in `~/workspace/m93-logs-v/`. All long output to
  log files; report back concise, one line per gate.
- Eval doc: `docs/M93_HARNESS_EVALUATION.md`, §§1–6
  builder, §7 parent (same shape as M77's eval: §7.1
  code read, §7.2 Gate 1 adjudication, §7.3 Gate 2/3,
  §7.4 keep/revert, §7.5 zero drift, §7.6 verdict).
- If the builder finds the M77 §4 arithmetic wrong
  (e.g. the start-call cost is not ~50 ns on this VM,
  or the `+1` has no origin), that is a FINDING to put
  in the eval §2, not a silent correction — the parent
  adjudicates it in §7.
