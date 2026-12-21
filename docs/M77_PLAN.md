# M77 — Lower-overhead profiling harness: plan

Third step of the chain El approved 2026-11-12 17:36
("kerjakan semua sesuai rekomendasimu", M74 eval §6 order:
M75 single-pass winners → M76 fill → **M77 harness** →
M78 sharing cache → M79 Playwright). M76 is done (§7 in
`docs/FILL_SHRINK_EVALUATION.md`): a measured no-win, engine
net zero vs M75.

## §0 — The problem (measured, M74–M76)

The M73 harness costs more than some of the work it measures.
At the wiki-scale anchor (9,205 styled elements, release,
feature-on):

| run | wall | timer overhead (pairs) | remainder (viii) | reconcile |
|---|---|---|---|---|
| M74 builder | 23.60 ms | 9.02 ms (38.2%) | — | 78.5% |
| M75 parent | ~40 ms | 10.86 ms (26.8%) | — | 83.0% |
| M76 parent | 27.59 ms | 9.21 ms (33.4%) | 6.03 ms (21.8%) | ~78% |

Two different overheads, do not conflate them:

- **(a) `Instant::now()` pairs** — 9 per element (5 in the
  element phases, 4 in `compute_map`) + 1 per intern hit
  + 1 per winner miss/collision, calibrated ~94–118 ns/pair
  (bench.rs:2017–2031, 1M-call loop). At the anchor that is
  ~9–11 ms, INSIDE the buckets — the bench's overhead
  formula (bench.rs:2149) bounds it and the eval corrects
  for it. This is the floor of per-element bucketing: removing
  pairs means removing buckets (resolution), which is NOT
  this milestone. The pair count does not change here, so
  the bench formula stays valid as-is.
- **(b) the `add_*` thread-local accesses** — every bucket
  and counter write goes through `PROFILE.with(|p| ...)`
  (profile.rs) + a `RefCell` borrow. Per element: 12 TLS
  accesses on a winner hit, 14 on a miss (see §1). These
  run OUTSIDE every timed interval, so they inflate the
  wall without inflating the buckets — that is why the
  buckets reconcile at only ~78–83% instead of M73's 95.3%.
  This is what M77 removes.

Hypothesis (to be measured, not promised): the add overhead
is ~0.5 µs/element → ~4–5 ms at the anchor, most of the
6.03 ms remainder. After the fix the remainder should fall
toward genuine scaffolding (~1–2 ms) and the reconcile
ratio should rise toward ~90%+.

## §1 — Audit: where the accesses are

`crates/veyra-style/src/profile.rs` (243 lines): thread-local
`StyleProfile` (10 `Duration` buckets + 8 counters), 22 `add_*`
fns, each one `PROFILE.with(|p| f(&mut p.borrow_mut()))`.
Call sites in `computed.rs` (`compute_map`, :792), per element:

| site | calls |
|---|---|
| `compute_map` loop head | `add_elements` (1) |
| parent lookup (viii-b part 1) | `add_plumbing` (1) |
| `compute_winners` (:326) | `add_inline`, `add_collect`, `add_decls_cloned`, `add_winners`, `add_winners_count` (5) |
| winner identity (v-a) | `add_identity` (1) |
| winner-table lookup (v-b) | `add_intern` (1) |
| hit arm | `add_intern_hit`, `add_drop_fresh` (2) |
| miss/collision arm | `add_intern_miss`/`add_intern_collision`, `add_intern` (content) (2) |
| `build_style` (:385, miss/collision only) | `add_customs`, `add_all_props` (2) |
| record style (viii-b part 2) | `add_plumbing` (1) |

Hit path: **12** TLS accesses/element. Miss path: **14**.
× 9,205 elements ≈ **110k–129k** TLS + `RefCell` accesses per
pass. `add_walk` is once per pass (negligible either way —
fold it into the local for uniformity).

Structure facts the design must respect:

- `compute_node` (:1067) routes through `compute_map`
  (:1071), so a local created in `compute_map` and flushed
  at its end covers the reconcile test
  (`profile_buckets_reconcile`, profile.rs tests) too.
- `compute_map_legacy` (:1504, test-only) calls
  `compute_winners`/`build_style` with NO timers — any new
  cfg-gated parameter must still compile there (pass a
  discarded default under cfg).
- Feature-OFF constraint (standing, from M73): with the
  feature off the whole module compiles to nothing and every
  call site is cfg'd out; the shipped hot path must stay
  byte-identical (Gate 2 proves it). The local and its
  parameter must therefore be cfg-gated, not merely cheap.

## §2 — Deliverables

1. **Local accumulator.** A plain (non-TLS) `LocalProfile`
   in `profile.rs` — same fields as `StyleProfile` (or a
   subset the flush needs) — plus a single `flush` that adds
   all fields into the thread-local in ONE `PROFILE.with`
   call at the end of `compute_map`. All per-element writes
   become plain struct-field adds (`local.inline += d`,
   `local.intern_hits += 1`) — ~1 ns each, no TLS, no
   `RefCell`.
2. **Thread it through.** `compute_map` creates the local
   and passes `&mut LocalProfile` (cfg-gated parameter) into
   `compute_winners` and `build_style`; convert every
   `add_*` call site in §1 to a field add on the local.
   Delete the now-unused `add_*` fns (keep `reset`/`take`/
   `flush` + the struct + `buckets_sum`). Update the
   profile.rs header comment (it currently documents the
   per-call TLS design — it must describe the new one).
3. **Bench: no formula change expected.** The pair count is
   unchanged, so the overhead line (bench.rs:2149) stays
   valid. Verify it prints the same pair accounting; update
   the bench comment only if the accounting changes.
4. **Eval doc** `docs/HARNESS_EVALUATION.md` §§1–6 with the
   before/after numbers (§5), and one ROADMAP line.
5. **Nothing else.** No bucket is added, removed, or
   redefined; no bucket's meaning changes; the reconcile
   test passes UNMODIFIED — if it needs changing, the fix
   is wrong.

## §3 — Gates

### Gate 1 — the harness is cheaper, same quantities

- Reconcile (`buckets_sum` / wall) at the anchor **≥ 90%**
  (M76 parent: ~78%).
- Remainder (viii) at the anchor **≤ 10% of wall**
  (M76 parent: 21.8%, 6.03 ms).
- Bucket values within noise of the M76 parent baseline —
  the same quantities, measured cheaper: hits 9194 /
  misses 11 / collisions 0; anchor all_props 0.07–0.13 ms;
  C-2017 winners ~19.68 ms; B-2017 all_props ~3.70 ms
  (all absolutes load-dependent — compare shapes and
  ratios, not single runs).
- Corrected wall (wall − pair overhead) at the anchor
  **≤ M76 parent corrected wall + noise** (M76 parent:
  27.59 − 9.21 ≈ 18.38 ms). The wall should DROP by
  roughly the add-overhead; if it does not drop, the
  hypothesis in §0 is wrong and the eval doc says so
  (a measured no-win is a legitimate outcome, per M76).
- Calibration still ~100 ns/pair (the pair cost itself
  does not change — only the adds go away).

### Gate 2 — zero drift

Battery vs M76 parent baselines (default 1221, real-text
1241, no-default 1221, stub 45, true-no-default 70/47
failure set byte-identical, M11 ✓✓, fuzz 2000/2000),
regressions 73/73 effective, raw 9/9, Gate 3 23/23.
Differential tests (M74) 4/4 UNMODIFIED, cascade tests
11/11, reconcile test 1/1. Feature-off shipped goto
(M76 parent: wiki 48.13 ms) within noise — the shipped
binary must not move at all, since the harness is
cfg-gated off there.

### Gate 3 — the eval doc is consistent with the logs

Every number in the eval doc traceable to a log file in
`~/workspace/m77-logs/`; the before/after comparison uses
the same harness runs (same bench, same fixtures).

## §4 — Method (builder)

1. Baseline first: `bench-baseline-profiling.log` (feature-on)
   + `bench-baseline-shipped.log` (feature-off goto) on the
   unmodified tree — must reproduce the M76 parent band.
2. Implement §2, then `bench-after-profiling.log` (feature-on)
   + `bench-after-shipped.log` (feature-off). Compare
   reconcile / remainder / corrected wall / bucket values.
3. Battery + regressions + raw + Gate 3 (drivers copied from
   `~/workspace/m76-logs-v/`, `L=` updated first).
4. Eval doc §§1–6 + ROADMAP line. If Gate 1 is not met,
   say so plainly with the numbers — do not tune the
   thresholds to fit the result.

## §5 — Out of scope

- Reducing the `Instant` pair count (that removes buckets).
- Changing any bucket's definition or the bench's scaling
  series. (b) lazy fill / (c) `CssValue` interning (M76 §6
  rec 3 — El's decision, not a chain step). M78 / M79.
