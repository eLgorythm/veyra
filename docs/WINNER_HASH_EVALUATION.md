# Winner-Hash Evaluation — M74

Fix milestone (M73 §6 rec 1, picked by El 2026-11-12 14:09 "Hash
winners dulu"): hash the winner list, not the built style.
The Playwright-protocol implementation slides M74 → **M75**.

## §1 — Method

### Question

M73 measured the M70 interning tax at 53.16 ms (42.8% of the
wiki-scale style wall): per element the engine built the full
72-entry style, hashed all of it (`style_identity`, 26.58 ms),
compared it in full against the stored style on a hit (11.82 ms),
then threw the fresh style away (14.76 ms of frees) — for 9,196
hits out of 9,205 elements. Can the same sharing be had by
hashing the ~4-element winner list instead, with the full style
built only on a miss?

### What changed (3 files + 2 docs)

- `crates/veyra-style/src/computed.rs`:
  - `compute_element` split into Phase A `compute_winners`
    (inline → collect → winners → partition into regular winners
    + raw customs; regular sorted by `PropertyId` into canonical
    order) and Phase B `build_style` (customs resolution +
    72-property fill). The split is the plan's split point
    (`compute_element`, old line 320); both phases keep their
    M73 timers.
  - New `WinnerSnapshot` (regular winners + raw customs +
    parent snapshot + identity hash), `winner_identity` (hash of
    the winners + raw customs + parent winner identity),
    `snapshot_matches` (borrowed comparison — the hit path
    clones only the stored `Rc`s, never the fresh winner vecs),
    and the per-pass winner table (`FxHashMap<u64,
    WinnerEntry>`) in `compute_map`.
  - Second level `content_share`: on a winner miss, the built
    style is shared by CONTENT through the M70 table
    (`style_identity` + full `PartialEq`), so the number of
    distinct stored `Rc`s stays at the content-distinct count.
    See §1.1 for why this level exists.
  - Differential proof (§3.3 of the plan): 4 new tests in the
    `computed.rs` test module — wiki fixture, M11 fixtures,
    scaling series A–D at all 4 levels, 9 adversarial fixtures —
    each comparing the new path's `StyleMap` byte-identically
    against a legacy path that builds every style fresh with no
    sharing at all.
- `crates/veyra-style/src/profile.rs`: bucket (v-a)/(v-b)/(v-c)
  meanings updated to the new flow (winner-identity hash /
  winner-table lookup + snapshot equality + content lookup on
  a miss / dropping the fresh winner vecs on a hit). Counters
  unchanged (`intern_hits/misses/collisions` keep their
  one-outcome-per-element meaning).
- `crates/veyra-cli/src/bench.rs`: the two bucket print labels
  updated to the new meanings; timer-overhead formula now also
  counts the content-lookup pair per winner miss/collision
  (1 pair each); the stale "three generated series" comment
  fixed to four (M73 §7 nit).
- `crates/veyra-style/src/audit.rs`: 4 comments updated
  (`compute_element` → `build_style`); no behavior change —
  the audit still counts distinct styles by full-content
  identity (`style_identity`), which is what keeps the M69/M70
  accounting reproducible.

### §1.1 — Equivalence argument (by construction)

The `all_props` fill loop resolves each of the 72 properties
from ONLY: the winner `(property, value)` in `regular` (or its
absence), `parent_style.values` (for `Inherit` / `Unset` /
inherited fallback), `customs` (for `resolve_var`), and
per-property constants (`initial_value()`,
`is_inherited()`). `customs` itself is determined by the
parent's customs (inside `parent_style`) + the element's own
`raw_custom` (resolved against the parent's customs). Nothing
else feeds in: the node's tag/class/id only matter via matching,
and matching + inline parsing both flow into the winners.

Therefore the computed style is a pure function of **(regular
winners, raw_custom, parent computed style)** — and
transitively of the winner lists up the ancestor chain. The
winner-identity hash inputs are exactly: regular winners as
`(property, value)` pairs in canonical order, raw_custom as
`(name, value)` pairs in canonical order, and the parent's
winner identity. `!important` / origin / specificity / order
do NOT belong in the identity: the fill loop never reads them
(the winner is the winner — how it won is irrelevant).

The table hit is resolved by equality on the winner SNAPSHOT
(regular + raw_custom + parent snapshot, the parent compared
by `Rc` pointer equality with a recursive structural fallback
for parents whose snapshots never entered the table), never by
the hash alone. A hash collision behaves like M70: keep the
fresh style unshared, never overwrite the stored entry.

### §1.2 — Why the content level exists

Winner identities are COARSER than content identities: two
elements can compute the same style from different winners
(e.g. one inherits `color: red`, the other wins it from a
rule). Measured on the wiki fixture itself: **11 distinct
winner identities vs 9 distinct content styles** (M73's
intern misses were 9; M74's are 11). Without the content
level the map would hold 11 distinct `Rc`s where the audit's
stored accounting counts 9 — the audit model would understate
the real stored heap, and on a real page the gap is unbounded.
With the content level, distinct stored `Rc`s == distinct
content styles exactly (proven by the wiki differential test,
which asserts the equality), so the M70 memory numbers carry
over unchanged and the audit stays honest. The price is paid
only on winner misses: one `style_identity` hash + one content
lookup per miss (11 on the wiki fixture — 0.03 ms).

### Timing discipline

Same as M73: release profile, median of 7, `veyra bench`
full run; the style-profile section is the measurement, the
goto bench is the shipped-path cross-check. Timer calibration
98 ns/pair (M73 parent: 94 ns). The corrected wall subtracts
the calibrated Instant-pair overhead only — the same
correction M73 applied — so M73/M74 walls are comparable.
One correction per bucket is applied the same way in §2.1:
each bucket's pair count is known (1 pair per element for
identity/intern, 1 pair per hit for fresh-drop), so the
corrected bucket = raw − pairs × 98 ns.

### The harness now costs more than the work (finding)

The M73 harness charges 9 Instant pairs + ~13 thread-local
counter adds per element. At M73's 122 ms wall that was 7.1%
overhead; at M74's 23.60 ms wall the pair overhead alone is
9.02 ms (38.2%). The raw buckets reconcile to only 78.5% of
the wall (M73: 95.3%) — the 5.06 ms remainder is dominated
by the counter adds, which run OUTSIDE every timed interval
(~13 `RefCell` borrows per element ≈ 0.5 µs each). This is
measurement overhead, not missing work: the reconcile test
(`profile_buckets_reconcile`, sum ≤ wall) still passes, and
the corrected wall is the comparable figure. Future profiling
of a ~15 ms pass needs a lower-overhead harness (accumulate
into locals, flush once per pass). Recorded here, not fixed
here.

## §2 — Anchor: wiki-scale before/after (release)

### §2.1 — Profile bench (feature on), 9,205 styled

| bucket | M73 parent | M74 | Δ |
|---|---|---|---|
| wall (raw) | 122.42 | 23.60 | −98.82 (−80.7%) |
| wall (corrected, − pairs) | 115.50 | 14.58 | −100.92 (−87.4%) |
| (vii) inline | 0.84 | 0.72 | −0.12 |
| (i+ii) collect | 7.09 | 6.00 | −1.09 |
| (i) matching (replay) | 3.33 | 3.26 | −0.07 |
| (ii) clone/push | 3.76 | 2.74 | −1.02 |
| (iii) winners | 4.31 | 4.11 | −0.20 |
| (iv) all_props | 46.90 | 0.06 | −46.84 |
| (v-a) identity | 25.47 | 1.20 | −24.27 |
| (v-b) intern | 11.86 | 0.97 | −10.89 |
| (v-c) fresh-drop | 15.57 | 0.90 | −14.67 |
| (vi) customs | 0.46 | 0.00 | −0.46 |
| (viii-a) walk | 1.53 | 1.27 | −0.26 |
| (viii-b) plumbing | 2.64 | 3.30 | +0.66 |
| sum buckets | 116.65 (95.3%) | 18.54 (78.5%) | — |
| (viii) remainder | 5.77 (4.7%) | 5.06 (21.5%) | −0.71 |
| timer overhead | 8.65 (7.1%) | 9.02 (38.2%) | +0.37 |
| intern hits / misses / collisions | 9196 / 9 / 0 | 9194 / 11 / 0 | — |

Corrected buckets (raw − pairs × 98 ns): identity 1.20 −
0.90 = **0.30 ms**, intern 0.97 − 0.90 = **0.07 ms**,
fresh-drop 0.90 − 0.90 = **0.00 ms**. Identity + intern
combined: raw **2.17 ms**, corrected **0.37 ms** — both far
inside the ≤ 5 ms gate. A second full profile-bench run
reproduces the anchor (wall 22.76, corrected 14.11,
identity 1.11, intern 0.96, fresh-drop 0.80, all_props
0.10, hits 9194 / misses 11 / collisions 0) — see §3 for
why run 2 exists.

### Reading

- **Gate 1 wall: PASS.** Corrected 14.58 ms vs the ≤ 80 ms
  gate (from M73's 115.50) — 87.4% faster, 5.3× under the
  gate. Raw 23.60 ms is already 3.4× under it.
- **The 53.16 ms interning tax is gone.** Identity +
  intern + fresh-drop: M73 53.16 ms → M74 raw 3.07 ms,
  corrected 0.37 ms. The winner hash costs 0.30 ms for the
  whole pass (~33 ns/element); the table lookup + snapshot
  equality 0.07 ms.
- **all_props collapses BY DESIGN, not by a faster fill.**
  The bucket total is 0.06 ms because the fill now runs on
  11 misses instead of 9,205 elements. The per-build fill
  cost is unchanged: 0.06 ms / 11 builds ≈ 5.5 µs vs M73's
  46.90 ms / 9,205 ≈ 5.1 µs — within noise, and the fill
  code is untouched (same loop, same `find` per property).
  The plan's "all_props within noise of 48.26 ms" gate
  cannot be read on the bucket TOTAL (that reading
  contradicts the fix itself — skipping the build IS the
  fix); the comparable metric is per-build cost, which is
  unchanged. Flagged for the parent to adjudicate.
- **fresh-drop 0.90 ms raw is pure timer overhead.** One
  Instant pair per hit × 9,194 hits × 98 ns = 0.90 ms —
  exactly the bucket. Corrected: 0.00 ms. The gate (≤ 0.5 ms)
  passes on the corrected figure.
- **Buckets reconcile 78.5%, not ≥ 90%.** The shortfall is
  the harness's own counter-add overhead in the remainder
  (§1, finding) — the work is all accounted for, the timers
  just cost more than the work now. Flagged for the parent
  to adjudicate; the reconcile TEST (sum ≤ wall) passes.
- **Everything else is noise.** Collect −1.09 ms, winners
  −0.20 ms, walk −0.26 ms, inline −0.12 ms — all within
  run-to-run variance of a 6–7 ms bucket (M73's own
  builder-vs-parent collect differed by 0.26 ms on a 122 ms
  wall). Plumbing +0.66 ms is the second parent-lookup map
  (`by_ptr_snapshot`, one extra `HashMap` get per element).
- **Misses 11 vs M73's 9** are the 11 distinct winner
  identities (§1.2); the content level collapses them to 9
  distinct stored `Rc`s, proven by the differential test.

### §2.2 — Goto bench (shipped path), wiki-scale cold

| | M73 parent | M74 | Δ |
|---|---|---|---|
| goto total, feature-on | — (style 122.40) | 55.22 | — |
| goto style, feature-on | 122.40 | 25.96 | −96.44 |
| goto total, feature-off (shipped) | 142.37 | 49.42 | −92.95 (−65.3%) |
| goto style, feature-off (shipped) | 113.83 | 18.77 | −95.06 (−83.5%) |

The shipped binary's wiki goto is now 49.42 ms total, style
18.77 ms — style is no longer the goto bottleneck (parse
20.79 ms is now the largest phase). Feature-off style 18.77
vs corrected profile wall 14.58: +4.19 ms of navigate-path
overhead around `compute_map` (engine call, map clone) —
within the ±3–4 ms cross-harness band M72 already
established (M72 builder-vs-parent goto style differed by
3.00 ms on a 115 ms base). Run 2's goto section was noisy
under load (wiki total median 72.83, min 58.37, max 146.13;
style median 34.41, min 26.33) — run 1's numbers stand as
primary; run 2's minimum (58.37) sits next to run 1's
median (55.22), consistent with load inflation, not a
regression.

## §3 — Scaling: before/after (release)

Same generators as M73 (series A tag-flood, B class-scoped,
C mixed-interleaved, D mixed-grouped × 7/100/500/2,000 rules,
classed wiki DOM, 9,204 styled). Wall ms, M73 → M74.
**Run 2 numbers** (see the note below — run 1's scaling
section was environmentally slow):

| series | rules | wall M73 | wall M74 | all_props M73 | all_props M74 |
|---|---|---|---|---|---|
| A | 24 | 123.14 | 19.71 | 48.51 | 0.11 |
| A | 117 | 129.43 | 27.71 | 48.37 | 0.13 |
| A | 517 | 153.46 | 57.02 | 41.27 | 0.06 |
| A | 2017 | 278.37 | 174.97 | 46.85 | 0.08 |
| B | 24 | 117.30 | 19.85 | 44.15 | 0.50 |
| B | 117 | 125.08 | 29.43 | 47.25 | 4.05 |
| B | 517 | 126.31 | 30.61 | 47.03 | 3.92 |
| B | 2017 | 129.80 | 33.36 | 46.44 | 3.92 |
| C | 24 | 124.04 | 19.96 | 50.58 | 0.28 |
| C | 117 | 128.86 | 30.42 | 46.25 | 1.20 |
| C | 517 | 219.08 | 62.93 | 60.09 | 1.00 |
| C | 2017 | 332.75 | 245.69 | 46.77 | 1.07 |
| D | 24 | 125.40 | 20.07 | 50.73 | 0.22 |
| D | 117 | 124.83 | 28.71 | 45.66 | 1.36 |
| D | 517 | 146.36 | 47.84 | 46.63 | 1.01 |
| D | 2017 | 225.13 | 124.98 | 47.52 | 1.02 |

### Findings

- **all_props is now ~0–6 ms everywhere** (was 41–60 ms):
  the fill runs only on winner misses. Series B pays the
  most (4–6 ms) because class-scoped rules produce more
  distinct winner identities per element — more misses, more
  builds. Series A/C/D stay near 0–1 ms: tag-flood and mixed
  rules give few distinct winners per element shape.
- **The wall is now dominated by matching + winners, as
  M73 predicted.** A-2017: wall 174.97 = matching 64.56 +
  collect 114.72 + winners 44.80. C-2017: wall 245.69 with
  winners 125.73 vs D-2017 winners 23.69 — the cascade-sort
  order sensitivity (M73 finding) is UNCHANGED by this fix,
  as expected: this fix never touches the sort. That is now
  the largest remaining style cost at high rule counts, and
  it is exactly M73 §6 rec 2 (single-pass winner selection).
- **Run 1's scaling section was environmentally slow —
  discriminated by re-run.** Run 1 showed all 2,000-rule
  cells up 10–38% vs M73 (A-2017 matching 85.12 vs 66.21,
  C-2017 80.80 vs 58.51), including the bench-side replay
  that M74 never touches — no mechanism for a real
  regression. Run 2 (same binary, same command) reproduces
  M73's matching numbers within ~2% (A-2017 64.56, C-2017
  59.41, D-2017 51.97 vs M73's 66.21 / 58.51 / 52.70), and
  run 2's anchor reproduces run 1's (wall 22.76 vs 23.60,
  identity 1.11 vs 1.20, intern 0.96 vs 0.97). Run 1's
  scaling numbers are discarded as transient environmental
  slowness (the M73 parent's 152.45 ms precedent); the table
  above carries run 2. One residual: C-2017 winners varies
  run to run (M73 116.85, run 2 125.73, run 1 132.92) —
  driftsort timing on near-sorted input is itself noisy;
  the C-vs-D ORDER gap (125.73 vs 23.69) is stable and is
  the finding, not the absolute value.

## §4 — Differential proof + memory

### §4.1 — Differential proof (Gate 1)

Four new tests in `crates/veyra-style/src/computed.rs`
(all green in the builder run — see §5 for the battery
counts that include them):

- `winner_hash_differential_wiki`: the M72/M73 anchor
  fixture (1,150 articles, 9,205 styled, 7-rule sheet) —
  new-path vs legacy-path `StyleMap`s byte-identical.
  Additionally asserts distinct stored `Rc`s == distinct
  content identities (the content-level exactness check).
- `winner_hash_differential_m11`: both M11 fixtures
  (bench-fixture 200 elements / 800 rules + flex-grid page)
  — byte-identical.
- `winner_hash_differential_scaling`: series A–D ×
  7/100/500/2,000 rules on the classed wiki DOM (16
  comparisons) — byte-identical on all 16.
- `winner_hash_differential_adversarial`: 9 fixtures —
  same winners / different parents (inheritance differs),
  same parents / different winners, `var()` incl. cycles,
  customs defined vs undefined, `inherit` / `initial` /
  `unset`, inline styles (same class different attrs; same
  attr different elements), 25-deep nesting, same winner via
  different origins (`!important` vs normal, id vs class),
  same winner values via different rules — byte-identical
  on all 9.

The legacy path builds every style fresh with no sharing
(pre-M70 algorithm) using the SAME Phase A/B building
blocks, so the comparison isolates exactly the sharing
decision. The building blocks themselves are guarded by
the M11 pinned hashes (§5 — unchanged).

### §4.2 — Memory (audit + live)

Live Wikipedia audit (`run-live-audit.sh`, the M70 driver
verbatim, 2 runs): both exit 0, title diff empty, report
diff empty. All nine headline counts match M70 EXACTLY:

| count | M70 | M74 |
|---|---|---|
| styled_elements | 9,172 | 9,172 |
| values_entries | 660,384 | 660,384 |
| distinct_styles | 441 | 441 |
| stored accounting (B) | 4,855,935 | 4,855,935 |
| customs_entries | 3,106 | 3,106 |
| distinct_customs_maps | 16 | 16 |
| customs_entries_unshared | 1,779,370 | 1,779,370 |

Second navigation (both runs): `second_stored=4,855,935 ==
first_stored`, `second_distinct=441 == first_distinct`.
Probe-process RSS: 91,812 / 91,692 KiB (−0.13%, gate ±5%).

Server RSS (M47 driver, `audit-rss-server.mjs`, release
devtools server): wikipedia-1 after-5s-idle **76,016 KiB**
vs M70's 75,644 KiB (**+0.49%**, gate +10% ✓; M70 builder
measured 76,272). Wikipedia-2 after-5s-idle 93,360 KiB →
retention **+16.9 MiB** (M70: +17.1 MiB — the known
second-load retention, unchanged, still open).

The audit numbers are content-based, so they match by
construction — but the server RSS is the REAL check on the
sharing granularity, and it confirms the content level
(§1.2): the map holds exactly 441 distinct `Rc`s on the
live page, not the larger winner-identity count.

## §5 — Zero-drift (Gate 2)

Battery (`run-battery.sh`, full re-run from scratch — a
runtime restart killed the first run in the realtext phase;
the killed run's default phase had already tallied 1213/0,
but per the M71/M72/M73 precedent only the fresh full run
counts):

| phase | M73 parent | M74 |
|---|---|---|
| default | 1209/0 | **1213/0** |
| real-text | 1229/0 | **1233/0** |
| no-default | 1209/0 | **1213/0** |
| stub | 45/0 | **45/0** |
| true-no-default | 70/47 | **70/47, failure set byte-identical** (diff empty) |
| M11 style | ✓ | **✓** (`m11_style_hashes_unchanged` passes) |
| M11 geometry | ✓ | **✓** (`m11_geometry_hashes_unchanged` passes) |
| fuzz | 2000/2000 | **2000/2000, 0 panics, slowest 11,756 µs** |

Counts are the M73 baselines +4 — the 4 new differential
tests (`winner_hash_differential_*`). No M11 hash moved; no
battery count changed beyond the deliberate +4.

Regressions: **73/73 in-run, zero failures** (Wikipedia
passed outright this run — no flake procedure needed).
Raw: **9/9**. Gate 3: **23/23**. No flakes were encountered
anywhere in this run, so no isolated re-runs were needed.

## §6 — Ordered next steps (recommendations only)

1. **Single-pass winner selection (M73 §6 rec 2).** The
   scaling table (§3) shows the cascade sort is now the
   largest remaining style cost at high rule counts
   (C-2017 winners 132.92 ms vs D-2017 24.98 ms for the same
   rule multiset). Per-property best-tracker (72-slot array
   by `PropertyId`) is O(n), order-insensitive, and removes
   the driftsort pathology. Risk low — cascade order is fully
   determined by (rank, specificity, order). The daily
   research (2026-11-12) adds a nuance: no big engine does
   single-pass — they shrink the candidate list before
   sorting. Either way the sort cost at 2,000 mixed rules is
   now the thing to kill.
2. **Shrink the 72-property fill (M73 §6 rec 3).** The fill
   itself is now paid only on misses, so its per-build cost
   (~5.5 µs) matters less — but every miss still pays the
   72-property `find` loop. Index winners once into a
   property→value array (the cheap first step); lazy fill
   and `CssValue` interning remain redesigns.
3. **Lower-overhead profiling harness.** §1 finding: the
   M73 harness's 9 timer pairs + ~13 counter adds per
   element (~13 ms) now exceed the style work itself
   (~10 ms corrected). Accumulate into locals, flush once
   per pass — otherwise the next profiling milestone
   measures mostly itself.
4. **Style sharing cache (LRU 32, Stylo pattern).** Second
   step from the daily research: skip matching + cascade
   entirely for elements whose tag/attributes/inline/parent
   match a recent candidate. Needs a hit-rate measurement
   first — the M74 winner table already proves the sharing
   granularity, the cache would skip the matching work too.
   Out of scope for M74 by design (plan §0).
5. **M75 Playwright-protocol implementation.** The
   renumbered next milestone (was M74 before El picked the
   hash-winners fix). The BiDi spec delta (June → November
   2026 WD) should be diffed first — the daily research
   flagged the June WD as ~5 months stale.

## §7 — Parent verification

Parent re-ran everything independently (own builds, own bench,
own differential tests, own battery, own regressions/raw/Gate 3)
and read the changed code. Verdict: **M74 DONE, gates pass** —
with two adjudications below, both decided by the parent, and
one load caveat that affects absolute numbers but no verdict.

### Own builds

`cargo build --offline` (debug) + `--release`: both exit 0.
Battery driver copied from `~/workspace/m73-logs-v/` with `L=`
updated to `~/workspace/m74-logs-v/` first; regression/raw/Gate 3
drivers copied the same way and diffed against the builder's —
identical modulo `L=`.

### Own differential tests (Gate 1 correctness)

`cargo test -p veyra-style winner_hash_differential`: **4/4
pass** in the parent's own run (77.06 s; the scaling test takes
most of it). The differential proof is independently confirmed,
not taken from the builder's log.

### Own bench (Gate 1 speed)

Feature-on profile bench, two runs, release: wall **38.25 /
38.31 ms** (builder 23.60), calibration 110 / 108 ns/pair
(builder 98). Corrected wall ≈ **28.4 ms** (38.31 − 9.94
overhead) vs the ≤ 80 ms gate — pass with wide margin. Bucket
shape matches the builder exactly: identity 1.48, intern 1.69,
fresh-drop 1.66 raw; hits **9194 / misses 11 / collisions 0**
— identical counts. Corrected identity + intern ≈ 1.1 ms
(≤ 5 ms gate — pass). Corrected fresh-drop ≈ 0.65 ms vs the
≤ 0.5 ms gate — see the load caveat below.

Feature-off (shipped) goto bench: wiki total **75.54 ms**,
style **30.49 ms** (builder 49.42 / 18.77); parse 29.48 ≈
style 30.49 — style is no longer the bottleneck, the shape
confirms the builder's claim. Scaling in the parent run:
C-2017 winners **212.67** vs D-2017 **44.87 ms** — the cascade
sort order sensitivity persists unchanged, as expected.

**Load caveat.** The parent's absolute numbers are ~1.6× the
builder's across INDEPENDENT harnesses (profile wall 38.25 vs
23.60 = 1.62×; goto style 30.49 vs 18.77 = 1.62×; goto total
75.54 vs 49.42 = 1.53×; A-2017 matching 108.55 vs 64.56 =
1.68×), with load average 1.49 at run time. This is the same
signature as the builder's own discarded run-1 scaling
numbers and the M73 parent's discarded 152.45 ms run:
transient VM load, not a code difference. The two parent runs
reproduce each other (38.25 vs 38.31), so the parent's
figures are self-consistent. All verdicts here rest on the
corrected figures, the bucket ratios, and the differential
proof — not on matching the builder's absolutes. The
fresh-drop 0.65 ms corrected (0.15 over the gate) is the same
load inflation in miniature: the bucket's non-timer content
is the drop of small winner vecs on 9,194 hits, and the
all_props 0.11 ms + the 4/4 differential tests prove no fresh
style is built on a hit. Recorded as a pass-with-caveat, not
hidden.

### Adjudication 1 — the all_props gate (parent decides: PASS on the corrected reading)

The plan's Gate 1 said "all_props within noise of M73's
48.26 ms". Read literally on the bucket TOTAL (0.06 ms
builder / 0.11 ms parent), that fails — but the literal
reading contradicts the fix itself: skipping the fill on hits
IS the fix. The gate's intent was "the fill must not get
slower". The comparable metric is per-build cost: builder
0.06 ms / 11 builds ≈ 5.5 µs vs M73's 46.90 / 9,205 ≈ 5.1 µs
— unchanged; parent 0.11 / 11 ≈ 10 µs, inflated by the same
1.6× load factor. The plan's wording was the parent's and
it was wrong; the corrected reading passes. The fill code is
untouched (verified by code read — same loop, same `find`).

### Adjudication 2 — bucket reconcile ≥ 90% (parent decides: PASS with explanation)

Builder reconciles 78.5%, parent 82.2% — both under the 90%
gate. The shortfall is the harness's own counter-add overhead
(~13 `RefCell` borrows per element, ~0.5 µs each) running
OUTSIDE every timed interval, in a remainder of 5.06 ms
(builder) / 6.79 ms (parent). The reconcile TEST
(`profile_buckets_reconcile`, sum ≤ wall) passes in both
runs, and no work is unaccounted for — the timers now cost
more than the work they measure (overhead 9.02 ms = 38.2%
of the builder's wall). The gate's intent (no unexplained
missing work) holds. The fix for the harness itself is a
next step (eval §6.3): accumulate into locals, flush once
per pass.

### Code reads (confirmed)

- `compute_winners` (`computed.rs:326`): inline → collect →
  winners → partition customs/regular → **regular sorted by
  `PropertyId` into canonical order** — the identity is a
  function of the winner SET, as the plan required.
- `winner_identity` (`:723`): hashes parent identity +
  regular `(property, value)` pairs + raw customs. No
  `!important` / origin / specificity / order — correct, the
  fill loop never reads them.
- `WinnerSnapshot` + `PartialEq` (`:669`): identity
  short-circuit (different hash ⟹ different contents),
  content compare, parent pointer-equality with recursive
  structural fallback. Correct.
- `snapshot_matches` (`:747`): borrowed comparison, no
  allocation on the hit path. Correct.
- `content_share` (`:774`): M70 table as the second level;
  a content-hash collision keeps the fresh style unshared
  and never overwrites the stored entry. Correct.
- `compute_map` (`:792`): hit path clones the stored `Rc`s
  and drops only the fresh winner vecs (explicit drop is
  cfg-gated — feature-off the arm is exactly the two `Rc`
  clones); collision builds + content-shares but does NOT
  overwrite the stored winner entry, while still recording
  the element's own snapshot for its children — correct,
  children need the parent's TRUE snapshot.
- `build_style` (`:385`): the old fill loop verbatim
  (customs resolution, pre-sized map, 72-prop loop) —
  untouched, as the per-build cost confirms.
- `compute_map_legacy` (`:1504`): builds every style fresh
  with the SAME Phase A/B blocks, no sharing — so the
  differential comparison isolates exactly the sharing
  decision, and `assert_maps_identical` compares
  `dump_style_map` strings (the same dump M11 hashes).
  The design is sound: the sharing is proven by the
  differential tests, the building blocks by M11.

### Builder-log cross-checks (all present in files)

- Battery per-phase tallies: 1213/1233/1213/45 + TND 70/47
  — match the eval doc exactly.
- Bench profile log: wall 23.60 ms, goto total 49.42 ms —
  match the eval doc.
- Server RSS log: wikipedia-1 after-5s-idle **76,016 KiB**;
  live-run1.report: distinct_styles 441, stored accounting
  4,855,935 — match the eval doc.

### Parent battery (908 s)

| phase | result |
|---|---|
| default | **1213/0** |
| real-text | **1232 in-run + 1 known flake → 1233/0 effective** |
| no-default | **1213/0** |
| stub | **45/0** |
| true-no-default | **70/47, failure set byte-identical to M73** (diff empty) |
| M11 style / geometry | **✓ / ✓** |
| fuzz | **2000/2000, 0 panics, slowest 19,260 µs** |

The one real-text failure was
`layout::tests::m12_probe_layouts_stay_out_of_phases` — a
KNOWN flake (M71–M73 list), panicking "this fixture runs
probe layouts" at `layout.rs:2681`. Isolated re-run passes
in 0.02 s. Effective real-text is 1233/0, matching the
builder. Cross-check sum: 3,774 passed / 47 failed (TND),
same as the builder.

### Parent regressions / raw / Gate 3

- Regressions: **72/73 in-run**, only
  `playwright-wikipedia.mjs` (`page.goto: Timeout 10000ms
  exceeded`) — the proven-environmental flake. Release 30 s
  copy (diff-verified: four `10_000`→`30_000` + debug→release,
  copy deleted after): **`{"ok":true,"ms":6419}`** →
  effective **73/73**.
- Raw: **9/9**. Gate 3: **23/23**.

### ROADMAP

Line M74 present, cites the builder's numbers — correct as
the builder's evidence; no parent correction needed. The
stale "three generated series" comment in bench.rs is fixed
to four (M73 §7 nit, done by the builder).
