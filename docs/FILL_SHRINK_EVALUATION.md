# M76 — Shrink the 72-property fill: evaluation

## §1 — Method

M76 is the second step of the chain El approved 2026-11-12 17:36
("kerjakan semua sesuai rekomendasimu", M74 eval §6 order:
M75 single-pass winners → **M76 fill** → M77 harness →
M78 sharing cache → M79 Playwright). M75 is done (§7 in
`docs/WINNER_SELECTION_EVALUATION.md`).

The fill only runs on winner-identity misses (11 at the
anchor, ~1.100 at B-2017), so the sensitive cell is B-2017
(class-scoped, many distinct winner identities → many
builds): all_props **6.25–6.49 ms** (M75 parent runs 1–2) /
6.38 ms (M75 builder run 3). The plan (`docs/M76_PLAN.md`)
required a breakdown measurement FIRST, with temporary
cfg-gated sub-timers inside `build_style`, removed before
shipping — then the variant the breakdown points at, and
ship ONLY what wins (a measured no-win is a legitimate
outcome, §3.3 of the plan).

What was done, in order:

1. Baseline bench (feature-on, `bench-baseline-profiling.log`):
   anchor all_props **0.11 ms**, B-2017 **6.17 ms** — reproduces
   the M75 band (6.25–6.49 parent / 6.38 builder).
2. Temporary 3-pass breakdown in `build_style` (cfg-gated,
   `bench-breakdown-profiling.log`): the fill split into
   find+clone / resolve / insert, each timed once per build
   (3 extra `Instant` pairs per build, ~0.36 ms at B-2017).
   The 3-pass version passed all 60 `veyra-style` tests under
   the profiling feature (`test-style-profiling.log`), so the
   breakdown measures the same behavior.
3. Breakdown read → variant decision (§3): **no in-scope
   variant reaches Gate 1** (§4). The temporary instrumentation
   was reverted in full (`m76-logs/revert-temp.py`, assert-guarded;
   grep confirms zero traces remain in `computed.rs`,
   `profile.rs`, `bench.rs`).
4. Revert verified: bench (feature-on,
   `bench-revert-profiling.log`) anchor wall 24.32 ms,
   all_props **0.11 ms**, B-2017 **4.34 ms** — the VM was idle
   for this run (C-2017 winners 18.39 vs M75 29.31, wall 140 vs
   227 — the same ~0.6× load factor in reverse); shipped goto
   (feature-off, `bench-revert-shipped.log`) total **47.80 ms**,
   style **19.24 ms**, parse 18.37 ms — matches the M74 idle
   baseline (49.42 / 18.77) to within noise. The reverted code
   IS the M75 baseline, byte for byte in behavior.

## §2 — The breakdown (the measurement this milestone exists for)

B-2017, release, median of 7 (`bench-breakdown-profiling.log`).
The same shape holds at B-117 (7.86 ms) and B-517 (7.94 ms) —
the fill cost saturates once distinct winner identities do.

| bucket | ms | share of all_props |
|---|---|---|
| (iv-a) find — `regular.iter().find()` + winner clone, 72×/build | 0.76 | 9.7% |
| (iv-b) resolve — var()/Inherit/Initial/Unset + `initial_value()` + parent lookups | 4.03 | 51.7% |
| (iv-c) insert — 72 `values.insert` | 2.43 | 31.2% |
| gap — map alloc + array setup + 3 extra Instant pairs | 0.58 | 7.4% |
| **(iv) all_props total** | **7.80** | 100% |

Anchor (11 builds): all_props 0.13 ms — find 0.01, resolve
0.07, insert 0.03. Same shares, same story at small scale.

Reconciliation: find+resolve+insert = 7.22 ms vs all_props
7.80 ms (gap 0.58 ms = map alloc + `all_props` array setup +
3 extra pairs × ~1.100 builds × ~110 ns ≈ 0.36 ms + array
traffic of the 3-pass shape). The gap is accounted for, not
missing work.

Per-build arithmetic (~1.100 builds at B-2017, plan §1;
B-117 ≈ B-2017 cost confirms the saturation):

- all_props ≈ **7.1 µs/build** (7.80 ms / 1.100).
- find ≈ 0.69 µs/build for 72 finds over a ~4-entry slice
  (~9.6 ns/find — the plan's honest expectation was right:
  (a) slot-indexed winners was never the cost).
- resolve ≈ 3.66 µs/build. Per build: ~4 winners resolved
  (`resolve_var` / Inherit / Initial / Unset) + ~68
  non-winners, of which 9 inherited props take the parent
  map get + clone and ~59 take `initial_value()`. Of those
  ~59, ~57 allocate (`Keyword(String)` on ~55 arms,
  `List` on FontFamily/TransformOrigin). `resolve_var`'s
  final arm is `other => Some(other.clone())`
  (`computed.rs:227`) — so a plain winner value is cloned
  TWICE (find-clone + resolve_var-clone). Implied cost:
  ~72 value-producing ops/build at ~50 ns/op, i.e. the
  resolve bucket is dominated by per-prop **allocations**,
  not by matching or branching.
- insert ≈ 2.2 µs/build for 72 inserts (~30 ns/insert into
  the pre-sized FxHashMap — the container contract).

## §3 — Variant analysis (evidence, not guesses)

Gate 1 needs B-2017 ≤ 5.0 ms from ~6.2–6.5 ms — a cut of
≥ 1.2–1.5 ms. The ceilings, each bounded by its own bucket:

1. **(a) slot-indexed winners** (M73 §6 rec 3a): can only
   remove work inside the find bucket — ceiling **0.76 ms**,
   minus the 79-slot array init per build (~0.09 ms) and the
   `slot()` match per winner. Net ≈ 0.6 ms. Does not reach
   the gate.
2. **Static initial-value table** (plan §3.2 candidate):
   `initial_value()` per call = big match + one `String`
   alloc; a `LazyLock<[CssValue; 79]>` lookup = `slot()`
   match + array index + one `String` alloc (the clone).
   The alloc is the cost and the clone still pays it — the
   table saves only the match dispatch, ≈ 0.1 ms. Does not
   reach the gate. (Any table that avoids the clone would
   have to SHARE the value — that is (c), not this variant.)
3. **Move the winner value through `resolve_var`** (skip the
   second clone): saves ~4 clones/build ≈ **0.1 ms**. Real,
   but not gate-moving; and it would change `resolve_var`'s
   borrowed signature for a 0.1 ms win.
4. Combined optimistic ceiling of (1)+(2)+(3): ≈ **0.8 ms**
   → B-2017 ~7.0 ms on the breakdown run's scale
   (~5.4 ms on the idle scale) — still above 5.0 ms.

What WOULD move the gate is outside this milestone's scope,
and the breakdown says so plainly:

- **(b) lazy fill** (M73 §6 rec 3b): don't build the 72-entry
  map per miss at all — fill on read. Removes the resolve
  AND insert buckets together (~6.5 ms of 7.8 ms). But it
  changes `ComputedStyle`'s eager contract and needs a
  reader audit — a redesign, not a tweak.
- **(c) `CssValue` interning** (M73 §6 rec 3c): share the
  resolved values (most are `Keyword(String)`) so the
  ~60 allocations per build become pointer clones. Removes
  most of the resolve bucket (~3–4 ms). But it changes the
  value representation (or adds a global intern table with
  its own lifetime/ownership questions) — also a redesign,
  and it interacts with M70/M74's sharing layers, which is
  why it was never a one-milestone job.

The honest conclusion: the fill's remaining cost is
**allocation-shaped, not lookup-shaped**. The find is
already cheap (M75's tracker + the ~4-entry winner slice
saw to that); the map is the contract; the values are
owned per style. No in-scope variant reaches Gate 1.

## §4 — Outcome: measured no-win (per plan §3.3)

Gate 1 is **NOT met by any in-scope variant**, so per plan
§3.3 the code was **REVERTED to the M75 baseline** and this
milestone delivers the measurement + the (b)/(c)
recommendation instead of a no-op change. Nothing was
shipped as a "fix" that does not fix anything.

What M76 proved (this is the deliverable, not a consolation):

- The fill's cost decomposition at the sensitive cell, with
  reconciliation: resolve 51.7% / insert 31.2% / find 9.7%.
- The (a) variant's ceiling (0.76 ms) and the static table's
  ceiling (~0.1 ms) are now measured bounds, not opinions —
  nobody needs to re-try them.
- The next step is a CHOICE between two redesigns, (b) and
  (c), with the numbers that justify each: (b) removes
  ~6.5 ms, (c) removes ~3–4 ms, both need design work, and
  (c) interacts with the M70/M74 sharing layers.
- The anchor is untouched: all_props 0.11 ms, shipped goto
  47.80 ms total / 19.24 ms style — the M74 idle baseline
  reproduced exactly, so M76 costs the chain nothing.

## §5 — Verification

Gate 2 is **zero drift, confirmed in full** — as it must be,
because M76 ships no behavior change at all (the temporary
instrumentation was reverted; the tree is the M75 baseline):

- Battery (`m76-logs/`, driver copied from `m75-logs-v/`,
  `L=` updated first; 995 s): default **1221/0**, real-text
  **1241/0**, no-default **1221/0**, stub **45/0**,
  true-no-default **70/47** with the failure set
  **byte-identical to M75** (`tnd-failures.txt` diff EMPTY),
  M11 style ✓ + geometry ✓, fuzz **2000/2000, 0 panics**
  (slowest 9.659 µs). Cross-check sum 3.798 passed / 47
  failed — exactly the M75 parent totals. No flakes hit in
  this run (no isolated re-runs needed).
- Regressions: first run was killed by a runtime restart at
  15/73 (per-script logs survived; no tally taken from the
  partial run, per the M71–M74 precedent); full re-run from
  scratch (870 s): **73/73 in-run, 0 fail** — Wikipedia
  passed outright, no flake procedure needed.
- Raw: **9/9**. Gate 3: **23/23**.
- Differential tests (M74, unmodified): **4/4 green** — in
  the feature-off battery (`veyra-style` suite) and in a
  dedicated feature-on run (`test-style-profiling-revert.log`,
  60/60) covering both the 3-pass instrumented build and the
  reverted build.
- Revert proof: `grep` for `fill_find|fill_resolve|
  fill_insert|TEMPORARY M76` across `computed.rs`,
  `profile.rs`, `bench.rs` returns nothing; the reverted
  bench reproduces the M75 baseline (anchor all_props 0.11 ms,
  shipped goto 47.80 ms total / 19.24 ms style vs M74 idle
  49.42 / 18.77 — within noise).

Gate 1 adjudication (builder's own, for the parent's §7):
**NOT met — and correctly not met.** No in-scope variant
reaches B-2017 ≤ 5.0 ms; the ceilings in §3 bound every
candidate below the required cut. Per plan §3.3 the code
was reverted and the milestone delivers the measurement +
the (b)/(c) recommendation. This is a recorded no-win, not
a failed milestone and not a shipped no-op.

## §6 — Ordered next steps

1. **M77 — lower-overhead profiling harness** (chain step 3):
   the M73 harness now costs ~9–10 ms on a ~15–25 ms pass
   (M74 §6 rec 3; this milestone's breakdown needed 3 extra
   pairs per build on top of it). Accumulate into locals,
   flush once per pass.
2. **M78 — style sharing cache, LRU 32** (chain step 4):
   hit-rate measurement first (daily research 2026-11-12,
   Stylo pattern) — the cache would skip the matching work
   too, which the fill work cannot touch.
3. **Decide (b) lazy fill vs (c) `CssValue` interning**
   (this milestone's recommendation): the fill's remaining
   ~6.2 ms at B-2017 is allocation-shaped; (b) removes
   ~6.5 ms (resolve + insert), (c) removes ~3–4 ms
   (resolve). Both are redesigns — they need a plan of
   their own, not a quiet follow-on. If El picks one, it
   becomes its own milestone; the (a) variant and the
   static table are CLOSED (measured ceilings, §3).
4. **M79 — Playwright-protocol implementation** (chain
   step 5): BiDi spec delta June → November 2026 diffed
   first, per M74 §6 rec 5.

## §7 — Parent verification (2026-11-12 ~23:56 WIB)

### §7.1 — What the parent did

Own debug + release builds (exit 0). Own differential tests
(4/4) and cascade unit tests (11/11). Revert grep (zero traces
of `fill_find|fill_resolve|fill_insert|TEMPORARY M76` in
`computed.rs`, `profile.rs`, `bench.rs`). Own profile bench
(feature-on) + own shipped goto (feature-off). Own battery
(590 s), regressions (73), raw (9), Gate 3 (23). All drivers
copied from `~/workspace/m75-logs-v/` and diff-verified
identical except `L=`.

### §7.2 — Breakdown, confirmed from the saved logs

The eval's §2 table is cell-for-cell what
`bench-breakdown-profiling.log` contains (parent-read, not
taken on trust):

| series | all_props | find | resolve | insert |
|---|---|---|---|---|
| B-117 | 7.86 | 0.75 | 3.98 | 2.41 |
| B-517 | 7.94 | 0.77 | 4.10 | 2.39 |
| B-2017 | 7.80 | 0.76 | 4.03 | 2.43 |

The saturation claim holds: the fill cost is flat across
117 → 2.017 rules with the same shares (resolve ~51%,
insert ~31%, find ~10%), because the cost is per-build
allocations, not rule matching. The anchor in the breakdown
run is 0.13 ms (0.11 baseline + the 3 extra pairs) —
consistent, not a discrepancy.

Parent's own profile bench (feature-on, release, idle VM):
anchor wall 27.59 ms, all_props **0.07 ms**; B-2017 3.70 ms
(builder baseline 6.17, revert 4.34 — the VM was idle for
the parent's run, so absolutes sit lower; the SHAPE is the
same and the reverted code is the M75 baseline). C-2017
winners 19.68 ms — the M75 fix holding. Timer overhead
9.21 ms = 33.4% of wall — the M77 harness case,
corroborated once more. Shipped goto (feature-off, parent):
wiki goto→DCL median **48.13 ms** (builder revert 47.80,
M74 idle 49.42) — the reverted code reproduces the shipped
anchor exactly.

### §7.3 — Adjudication: Gate 1 NOT met — correctly not met

Gate 1 (B-2017 ≤ 5.0 ms) is **NOT met, and the no-win is
the right outcome**. The ceilings in eval §3 check out
arithmetically on both scales the milestone measured:

- (a) slot-indexed winners: ceiling = the find bucket,
  0.76 ms, minus the 79-slot init per build (~0.09 ms)
  → ~0.6 ms net. The plan's honest expectation (§2.2)
  was right: with `regular` at ~4 entries, the find was
  never the cost.
- Static initial-value table: ~0.1 ms — the clone still
  allocates, only the match dispatch is saved.
- Move-through-`resolve_var`: ~0.1 ms (4 clones/build).
- Combined optimistic ceiling ≈ 0.8 ms: on the breakdown
  scale 7.80 → ~7.0 ms; on the idle baseline scale
  6.17 → ~5.4 ms. Both above 5.0 ms. No in-scope variant
  can reach the gate — this is a bound, not an effort gap.

Per plan §3.3 the code was reverted and the milestone
delivers the measurement + the (b)/(c) recommendation.
Nothing was shipped as a fix that does not fix anything.
The (a) variant and the static table are now CLOSED
(measured ceilings) — nobody re-tries them.

One correction to the eval's §2 arithmetic, minor: the
per-build find is quoted as ~9.6 ns/find (0.69 µs / 72);
the parent's reading of the same numbers is ~9.6 ns per
find INCLUDING the clone — the bucket is find+clone by
construction, so the split inside the bucket is not
measured. It changes nothing: the ceiling stands either
way. Noted here, not worth a doc edit.

### §7.4 — Zero drift (parent)

Battery (590 s, one clean run — no restart kill this time):
default **1221/0**, real-text **1241/0**, no-default
**1221/0**, stub **45/0**, true-no-default **70/47** with
the failure set byte-identical to M75 (47/47, diff empty),
M11 style ✓ + geometry ✓, fuzz **2000/2000**, 0 panics
(slowest 10,004 µs). Cross-check sum 3,798 passed / 47
failed — exactly the M75 parent totals, and exactly the
builder's. Regressions **73/73 in-run** (Wikipedia passed
outright, no flake procedure needed), raw **9/9**, Gate 3
**23/23**. Differential tests 4/4 on the parent's own run
(14.34 s); cascade 11/11.

### §7.5 — Verdict

**M76 DONE as a measured no-win. Gate 1 NOT met
(correctly — plan §3.3), Gate 2 PASS, Gate 3 PASS.** The
fill's remaining cost is allocation-shaped (resolve
51.7% / insert 31.2% / find 9.7%), and the only movers
are the (b) lazy-fill and (c) `CssValue`-interning
redesigns. The chain's next step is M77 (lower-overhead
profiling harness); the (b)/(c) choice is a redesign
decision for El, not a chain step — it needs its own plan
if he picks one.

Next (chain, per El 2026-11-12 17:36): M77 harness, then
M78 sharing cache (hit-rate measurement first), then M79
Playwright.
