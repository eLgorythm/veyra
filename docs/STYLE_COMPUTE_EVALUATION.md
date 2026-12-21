# Style Compute Evaluation — M73

## §1 — Method

### Question

M72 measured wiki-scale style compute at **115.59 ms** (builder) /
**112.59 ms** (parent) release, 80% of a local wiki goto — but as a
single opaque phase. M73 decomposes one wiki-scale `compute_map`
pass into named, measured buckets, and separates per-element fixed
costs from per-rule matching costs. Measurement only: no fix, no
rewrite, no behavior change.

### Harness

Permanent harness, three parts (all under the `style-profiling`
cargo feature, OFF by default):

1. **Engine timers** (`crates/veyra-style/src/profile.rs`, new;
   call sites in `computed.rs`): per-element `Instant` timers
   accumulating into a thread-local `StyleProfile`, read by the
   bench after each full `compute_map` pass. Buckets:
   (vii) inline parse, (i+ii) whole `collect_matched_declarations`,
   (iii) `winning_declarations` + winners partition,
   (iv) `all_props` fill + `var()` (+ output map alloc),
   (v-a) `style_identity` hash, (v-b) interning table
   lookup/insert/equality, (v-c) dropping the fresh style on an
   intern hit, (vi) customs, (viii-a) descendants walk,
   (viii-b) plumbing (parent lookup + `by_ptr` insert + entries
   push). Counters: elements, decls cloned, winners, intern
   hits/misses/collisions, customs defined, inline present.
   With the feature off the module is empty and every call site
   is `cfg`'d out — the shipped hot path is byte-identical to the
   uninstrumented build (Gate 2 proves it: identical battery
   counts, identical M11 hashes).
2. **Bench-side matching replay** (`run_style_profile_bench`,
   `crates/veyra-cli/src/bench.rs`): the (i)/(ii) split is done
   OUTSIDE the engine — same compiled rules + index, fresh
   `MatchContext`, one timer for the whole element loop — so the
   hot path carries no per-rule timers. (ii) clone/push =
   collect − matching. (viii) remainder = wall − buckets.
3. **Scaling curve**: same wiki DOM (classed variant: articles
   `c{i%100}`, paragraphs `d{i%50}`, every 100th article
   `id="a{i}"`) × generated sheets in four series — A tag-flood
   (`p { color }`), B class-scoped (`.c{j%100}`), C mixed
   (tag/class/descendant/id cycling), D mixed-grouped (same
   multiset as C, emitted grouped by specificity) — × rule counts
   7 / 100 / 500 / 2000 (compiled totals 24 / 117 / 517 / 2017
   including the ~17 UA rules).

### Timing discipline

Median of 7, **release profile** (M70 rule: timing gates are
release-profile gates). Timed via `compute_node` (full pass every
call, no `compute` cache — the M70 probe pattern), fresh engine
per series/level, one warm pass first. The anchor fixture is
byte-identical to M72's `wiki_markup(1150)`: 18,409 nodes, 9,205
styled, 7-rule sheet.

### Timer-overhead accounting

One `Instant::now()` pair per bucket per element (9 pairs) plus
one pair per intern hit (fresh-drop timer). Calibration (1M calls
in a tight loop): **~92–98 ns/pair** across runs (96 ns in the
final run) → overhead ≈ **8.8 ms** on a ~124 ms wall (7.1%).
Independent corroboration: the goto bench's wiki style phase is
**121.57 ms** with the feature on vs **114.66 ms** with it off
(+6.9 ms) — same magnitude. The overhead lives INSIDE the buckets
(each bucket's timer pair is counted in its own span), so it
cancels out of the remainder; per bucket it is ≤0.88 ms and does
not change the ranking. Two buckets pin the floor: (vii) inline
(0.87 ms) and (vi) customs (0.46 ms) carry almost no real work on
this fixture (0 style attributes, 0 customs defined), so they are
essentially pure overhead — the calibration is an upper bound.

### Discarded run

One feature-off bench run measured wiki style at **152.45 ms**
(all 7 samples ≥150 ms) while its parser sections were identical
to M72's (large 163.23 vs 162.71 ms). An immediate re-run on the
same binary reproduced the anchor (**114.66 ms**). The 152.45 run
is discarded as transient environmental slowness (CPU contention
during that window — load average was 1.44–1.75); no number in
this doc comes from it.

## §2 — Anchor: wiki-scale decomposition (release)

Median of 7, 9,205 styled, 7-rule sheet. Wall is the feature-on
`compute_node` time; the corrected wall subtracts the 8.84 ms
timer overhead.

| bucket | ms | % wall | per element |
|---|---|---|---|
| wall (feature on) | 124.34 | 100 | 13.51 µs |
| wall corrected (−8.84 overhead) | 115.50 | — | 12.55 µs |
| (iv) all_props fill + var() | 48.26 | 38.8 | 5.24 µs |
| (v-a) style_identity hash | 26.58 | 21.4 | 2.89 µs |
| (v-c) fresh-drop on hit | 14.76 | 11.9 | 1.60 µs |
| (v-b) intern lookup/insert/eq | 11.82 | 9.5 | 1.28 µs |
| (i+ii) collect | 6.83 | 5.5 | 0.74 µs |
| (i) matching (replay) | 3.04 | 2.4 | 0.33 µs |
| (ii) clone/push (collect − matching) | 3.79 | 3.0 | 0.41 µs |
| (iii) winners sort + partition | 4.50 | 3.6 | 0.49 µs |
| (viii-b) plumbing | 2.63 | 2.1 | 0.29 µs |
| (viii-a) walk | 1.48 | 1.2 | 0.16 µs |
| (vii) inline parse | 0.87 | 0.7 | ~0 (floor) |
| (vi) customs | 0.46 | 0.4 | ~0 (floor) |
| **sum buckets** | **118.18** | **95.1** | |
| **(viii) remainder** | **6.15** | **4.9** | loop scaffolding, `is_element` checks, small drops |

Corrected wall **115.50 ms reproduces the M72 builder anchor
115.59 ms within 0.1 ms** (parent 112.59 ms; run-to-run band
±3 ms). Buckets sum to 95.1% of wall — Gate 1 satisfied
(within 10%; the 4.9% remainder is loop scaffolding,
non-element iteration — 9,204 text nodes checked per pass —
and the small `regular`/`raw_custom` drops at the end of
`compute_element`, none of them timed).

Counts: 2.5 candidates/element, 2.5 matched/element, 4.2
decls/element, 4.0 winners/element; intern hits 9,196,
misses 9, collisions 0; 0 customs defined, 0 inline styles.

### Reading

1. **The 72-property fill is the single biggest cost
   (38.8%).** 48.26 ms for 9,205 elements = 5.24 µs each:
   72 iterations × linear `regular.iter().find()` + `resolve_var`
   + `FxHashMap` insert + inherited/initial fallback. It is
   paid in full for EVERY element, winners or not.
2. **The M70 interning machinery costs 53.16 ms (42.8% of
   wall) — more than the fill's nearest rival.** Identity hash
   26.58 + intern lookup/equality 11.82 + fresh-drop 14.76.
   Hash-consing saved ~89 MiB (M70) but its per-element tax is
   now the second-largest cost in style compute: every element
   builds a full 72-entry style, hashes all of it (collect into
   a `Vec` + sort + feed each value), compares it in full
   against the stored style on a hit (9,196 of 9,205 elements
   hit), and then throws the fresh style away — freeing its
   72-entry map plus every heap-allocated value (many resolved
   values are `Keyword(String)` etc.).
3. **Matching is nearly free on this fixture (2.4%).**
   2.5 candidates/element — the M11 `RuleIndex` does its job.
   Clone/push (3.0%) costs MORE than matching itself.
4. Everything else is small: winners 3.6%, plumbing 2.1%,
   walk 1.2%, inline/customs ~0.

## §3 — Scaling: matching cost vs rule count (release)

Median of 7, classed DOM (9,204 styled). `rules` is the compiled
total (author N + ~17 UA). Matching is the bench replay;
`match/elem` is matching time per styled element.

| series | rules | wall | matching | match/elem | cand/elem | matched/elem | collect | winners | all_props |
|---|---|---|---|---|---|---|---|---|---|
| A | 24 | 124.42 | 3.10 | 0.34 µs | 2.4 | 2.4 | 6.53 | 2.55 | 47.93 |
| A | 117 | 132.77 | 7.85 | 0.85 µs | 14.0 | 14.0 | 12.52 | 4.77 | 47.18 |
| A | 517 | 157.60 | 17.06 | 1.85 µs | 64.0 | 64.0 | 34.85 | 13.19 | 43.80 |
| A | 2017 | 282.56 | 66.38 | 7.21 µs | 251.4 | 251.4 | 123.38 | 45.97 | 46.12 |
| B | 24 | 120.07 | 2.95 | 0.32 µs | 1.5 | 1.5 | 5.50 | 2.31 | 46.96 |
| B | 117 | 123.67 | 3.09 | 0.34 µs | 1.6 | 1.6 | 6.03 | 2.46 | 46.50 |
| B | 517 | 123.86 | 3.32 | 0.36 µs | 2.1 | 2.1 | 7.15 | 2.61 | 46.50 |
| B | 2017 | 128.04 | 4.75 | 0.52 µs | 4.0 | 4.0 | 9.27 | 3.84 | 46.25 |
| C | 24 | 122.22 | 3.12 | 0.34 µs | 2.0 | 2.0 | 6.10 | 2.43 | 48.90 |
| C | 117 | 126.66 | 5.96 | 0.65 µs | 7.8 | 7.8 | 11.08 | 5.65 | 44.74 |
| C | 517 | 161.88 | 15.22 | 1.65 µs | 32.9 | 32.9 | 26.69 | 22.88 | 46.28 |
| C | 2017 | 335.71 | 55.44 | 6.02 µs | 127.1 | 127.1 | 104.83 | 115.84 | 46.56 |
| D | 24 | 126.66 | 3.15 | 0.34 µs | 2.0 | 2.0 | 6.30 | 2.51 | 51.09 |
| D | 117 | 124.46 | 6.01 | 0.65 µs | 7.8 | 7.8 | 11.00 | 3.84 | 44.89 |
| D | 517 | 143.87 | 15.06 | 1.64 µs | 32.9 | 32.9 | 25.80 | 7.93 | 45.57 |
| D | 2017 | 223.44 | 54.65 | 5.94 µs | 127.1 | 127.1 | 84.79 | 24.31 | 47.27 |

### Findings

1. **Matching is linear in candidates/element, not in total
   rules — ~29 ns per candidate.** A: 0.34 µs at 2.4
   candidates → 7.21 µs at 251.4 (≈29 ns each). C/D: 0.34 µs
   at 2.0 → ~6 µs at 127.1 (≈47 ns each — descendant rules
   cost more per candidate: the ancestor walk). The per-candidate
   cost is flat; what scales is how many candidates the index
   hands over.
2. **The index makes class-scoped sheets nearly free (series
   B).** 2,000 class rules: matching 4.75 ms (vs 66.38 ms
   tag-flood), wall 128.04 ms (vs 282.56 ms). Candidates/element
   stays at 4.0 because a rule is a candidate only for elements
   carrying its class. Real stylesheets are overwhelmingly
   class-scoped — this is the regime real pages live in.
3. **The cascade sort is the hidden scaler on mixed sheets —
   and it is order-sensitive, not just size-sensitive.**
   C-2017 winners 115.84 ms vs D-2017 winners 24.31 ms: the
   SAME rule multiset, the only difference being emission order
   (C interleaves specificities; D groups them so the
   declaration stream is pre-sorted). 4.8×. Matching is
   identical between C and D (55.44 vs 54.65 ms — the replay
   confirms matching depends on the rule SET, not order).
   Mechanism: Rust's sort is adaptive (driftsort) — a
   pre-sorted input is O(n), an interleaved-specificity input
   pays full O(n log n) with comparisons + moves. A-2017
   (45.97 ms, 2,000 decls per `<p>`, all one specificity, input
   already sorted) sits between the two, as the mechanism
   predicts. The wall gap C−D at 2017 rules
   (335.71 − 223.44 = 112.27 ms) is mostly the sort
   (115.84 − 24.31 = 91.53 ms). Collect also shows an order
   effect (104.83 vs 84.79 ms) whose mechanism is NOT proven
   here — the leading hypothesis is the candidate-list sort
   inside `RuleIndex::candidates` (pdqsort adaptivity on
   differently-ordered inputs), but no dedicated experiment
   isolates it; it does not change any recommendation.
4. **`all_props` is rule-count independent: 44–51 ms across
   every series and level.** It is the fixed per-element tax
   (§2 finding 1) and does not move with the sheet. Same for
   the interning buckets (not tabulated per level — the wall
   minus matching/collect/winners/all_props is flat).
5. **At real-page rule counts, matching is a second-order
   cost.** Even the pathological tag-flood at 2,000 rules costs
   66 ms of matching; a realistic mixed sheet at the same count
   costs ~55 ms; a class-scoped sheet costs ~5 ms. The fixed
   costs (§2: fill + interning ≈ 101 ms) dominate at every
   level up to 2,000 rules.

## §4 — Live cross-check (reference only)

One live run, `goto-timing.mjs --live`, clean release binary:
local wiki goto→DCL **144.31 ms** (bench total 143.02 ms in the
same session — driver ≈ bench, as in M72); live Wikipedia
`https://en.wikipedia.org/wiki/Internet` goto→DCL **4,560.92 ms**,
goto→load 4,574.12 ms, title "Internet - Wikipedia" (M72 live:
3,588.01 ms — single runs vary with the network; not a
benchmark).

The live page's stylesheets, downloaded and counted with a
brace-depth parser (`~/workspace/m73-logs/count_css_rules.py`):
**1,301 style rules** (1,046 + 67 external + 188 inline) —
between the 500 and 2,000 scaling levels, and overwhelmingly
class-scoped (`.mw-*`, `.vector-*`), i.e. closest to series B
with a series-C admixture of descendant/tag rules.

Prediction from the local curve: live matching 5–35 ms
(B-like 5 ms to C-like 35 ms at 1,301 rules), live style total
≈ **120–150 ms** (fixed ~110 ms + matching). That is ~3% of the
4,561 ms live DCL. The decomposition generalizes: on the live
page, style compute is a small share of goto; the live gap vs
local (4.6 s vs 0.14 s) is network/TLS/real subresources, as
M72 concluded — not style matching. (Caveat: the live style
total is a PREDICTION from the curve, not a direct measurement —
the driver reports DCL/load only, not the engine's Style phase.
A direct live Style-phase measurement would need the phase
timers exposed over CDP, which does not exist.)

## §5 — Zero-drift (Gate 2)

Measurement only, and the numbers prove it. Full battery
(`~/workspace/m73-logs/run-battery.sh`, 922 s) vs the M72
parent baselines — every count identical, no test added or
removed (the new `profile_buckets_reconcile` test is
cfg-gated on `style-profiling` and does not run in the
default battery; it passes separately, 1/1, with the feature
on):

| phase | M73 | M72 parent baseline |
|---|---|---|
| default | 1209 passed, 0 failed | 1209 |
| real-text | 1229 passed, 0 failed | 1229 |
| no-default | 1209 passed, 0 failed (exit 0, clean — no flake this run) | 1209 effective |
| stub (`veyra-js` no-default) | 45 passed | 45 |
| true-no-default | 70 passed / 47 failed (exit 101, expected) | 70/47 |
| M11 style hash | `m11_style_hashes_unchanged` ok | ✓ |
| M11 geometry hash | `m11_geometry_hashes_unchanged` ok | ✓ |
| fuzz (release) | 2000/2000, 0 panics, slowest 10,996 µs | 2000/2000 |

True-no-default failure set: byte-identical to M72 (and M71)
— `diff` of the 47 `FAILED` lines against
`~/workspace/m72-logs/true-nodefault-fail-m72.txt` is empty
(saved as `~/workspace/m73-logs/tnd-failures-m73.txt`).

Regressions: **72/73 in-run**, the single failure being
`playwright-wikipedia.mjs` — proven environmental by the
plan §5 procedure (release 30 s copy, diff-verified to differ
only in the four `10_000`→`30_000` strings and
`target/debug`→`target/release`): `{"ok":true,"ms":4287}`
→ effective **73/73**. Raw **9/9**. Gate 3 **23/23**.

Feature-on vs feature-off (instrumentation cost): goto-bench
wiki style phase **121.57 ms** with the feature on vs
**114.66 ms** with it off (+6.9 ms, ≈ the 6.06–8.84 ms
calibration bound) — and **zero** with it off, which is the
shipped configuration: the feature-off bench reproduces the
M72 anchor (114.66 vs 112.59 parent / 115.59 builder) on the
same binary the battery and regressions ran against.

Debug ratio (context only, median of 7, feature-on debug bench
`~/workspace/m73-logs/bench-debug-profiling.log`): style-profile
wall **934.27 ms debug vs 124.34 ms release = 7.51×**
(corrected 924.70 vs 115.50 = 8.01× — matches M72's 7.97×);
goto-bench wiki style **959.94 ms debug** (M72 parent 951.34).
Buckets reconcile to 98.3% in debug (remainder 15.60 ms,
1.7%). Per-bucket debug/release ratios differ wildly —
identity 315.03/26.58 = 11.9×, intern 179.99/11.82 = 15.2×,
all_props 300.45/48.26 = 6.2×, fresh-drop 43.87/14.76 = 3.0× —
the hash/sort-heavy buckets suffer most unoptimized; in debug
the interning machinery is 538.89 ms, **57.7% of the wall**
(identity 33.7% alone exceeds all_props 32.2%). Timing gates
stay release-profile gates (M70 rule); debug numbers are
context only.

## §6 — Ordered fix recommendations (recommendations only)

Ordered by measured size on the release profile (wiki-scale
anchor, corrected where noted). None executed.

1. **Hash the winners, not the built style — kill the
   interning tax at its root (53.16 ms, 42.8% of wall).**
   Today every element pays: build the full 72-entry style →
   hash all of it (26.58 ms) → full-equality compare on hit
   (11.82 ms) → throw the fresh style away, freeing its map +
   heap values (14.76 ms). The hash input that actually
   determines the style is the (small) winner list + the
   parent's identity + the inline style — ~4 winners/element,
   not 72 values. Hash THAT (plus the parent style's identity,
   which is already known) and only build the full
   `ComputedStyle` on a miss. Expected: identity + intern +
   fresh-drop collapse from ~53 ms to low single digits; the
   9,196 hits stop building styles they discard. Risk: the
   identity must be a faithful function of the computed style —
   inheritance, `var()` resolution, and initial values all flow
   through the winners + parent identity, but proving that
   equivalence is the work; the M11 style hashes are the tripwire.
   This is the biggest single lever in the profile.
2. **Single-pass winner selection — stop sorting (4.50 ms at
   7 rules; 115.84 ms on a 2,000-rule mixed sheet).**
   `winning_declarations` sorts ALL matched declarations, then
   dedups with a linear `find` per declaration. A single pass
   keeping the best declaration per property (a 72-slot array
   indexed by `PropertyId`, or a small map) is O(n) with no
   sort and no order-sensitivity — it also removes the
   driftsort pathology (§3 finding 3: 4.8× between C and D on
   identical rules). Expected: winners → ~1 ms at 7 rules and
   an order-of-magnitude cut on large mixed sheets. Risk: low —
   the cascade order is fully determined by
   (rank, specificity, order); a per-property best-tracker
   preserves it exactly. Note this interacts with fix 1: the
   winner list IS the hash input, so doing 2 first makes 1
   cheaper to implement correctly.
3. **Shrink the 72-property fill (48.26 ms, 38.8%) — don't
   pay for properties the element doesn't use.** The loop runs
   all 72 properties for every element with a linear
   `regular.iter().find()` per property. Options, in increasing
   invasiveness: (a) index the winners once into a
   property→value array (kills the 72 linear scans; the
   `find` is over ≤4 winners today, so this is maybe 5–10 ms,
   not the whole bucket); (b) lazy fill — compute only the
   properties layout/paint actually read, on demand (the
   `all_props` contract is the real cost: inherited lookups +
   `resolve_var` + inserts for properties nobody reads — but
   this changes `ComputedStyle`'s eager contract and needs a
   careful audit of readers); (c) intern the `CssValue`s
   themselves (many resolved values are `Keyword(String)` —
   shared strings would cut both the fill's clone cost and the
   fresh-drop frees). Measure (a) first; (b)/(c) are redesigns,
   not tweaks.
4. **Cache the sibling/ancestor work is already done — no
   action.** Matching is 2.4% on the 7-rule sheet and flat on
   class-scoped sheets; the M11 index + M45 allocation-free
   matcher + sibling cache already won this. Do not spend a
   milestone on matching.
5. **No action on walk (1.48 ms), plumbing (2.63 ms),
   inline (0.87 ms), customs (0.46 ms).** All ≤2.1%; the
   plumbing's std-`HashMap` (SipHash) `by_ptr` could be
   swapped for `FxHashMap` for ~1 ms, but that is noise-level
   — fold it into whichever fix touches `compute_map` next, if
   ever.
6. **No action on the remainder (6.15 ms, 4.9%).** Loop
   scaffolding + non-element iteration; below the noise floor
   of the fix sizes above.

## §7 — Parent verification

### Own builds
Debug + release, feature-off (shipped configuration): both exit 0.

### Own profile-bench re-run (feature on, release)
Wall **122.42 ms** vs builder 124.34 (run-to-run band ±3 ms).
Buckets, same ranking as the builder: all_props 46.90 (38.3%),
identity 25.47 (20.8%), fresh-drop 15.57 (12.7%), intern 11.86
(9.7%), collect 7.09 (matching replay 3.33 + clone/push 3.76),
winners 4.31, plumbing 2.64, walk 1.53, inline 0.84, customs 0.46.
Sum 116.65 (95.3%), remainder 5.77 (4.7%). Calibration 94 ns/pair
(builder 96). Corrected wall 122.42 − 8.65 = **113.77 ms**, between
the M72 parent anchor 112.59 and the builder's corrected 115.50.
Reconcile test `profile_buckets_reconcile`: 1 passed, 0 failed
(the builder's report carried no log for it; the parent ran it).

### Feature-off anchor (shipped binary)
Goto-bench wiki style **113.83 ms** (min 113.01, max 122.76) vs
builder 114.66, M72 parent 112.59, M72 builder 115.59 — all within
the band. Feature-on goto style on the same bench was 122.40 ms
(builder 121.57), i.e. instrumentation costs +8.6 ms on the goto
path, consistent with the 8.65–8.84 ms calibration bound — and
zero with the feature off, which is the shipped configuration.

### Code reads
- `profile.rs`: whole module `#![cfg(feature = "style-profiling")]`;
  thread-local accumulator, 10 buckets, reconcile test asserting
  buckets ≤ wall and intern outcomes account for every element.
- `computed.rs` timer sites: every call site cfg-gated; in
  `compute_map` the intern clock stops BEFORE the fresh-drop on
  the hit path (explicit `drop(fresh)` under cfg), so (v-b) and
  (v-c) never double-count; with the feature off the hit arm is
  exactly `Rc::clone(stored)` — no behavior change.
- `bench.rs` `run_style_profile_bench`: `wiki_markup` byte-identical
  to the M72 fixture; replay uses the same compiled rules + index
  with a fresh `MatchContext` per run; series D is a stable sort
  by specificity rank of the SAME multiset as C — a proper control
  for the driftsort claim. Minor doc nit: the function's header
  comment still says "three generated series" — there are four.
- Only 4 `.rs` files changed (profile.rs new, computed.rs, lib.rs,
  bench.rs) + 2 Cargo.tomls (feature wiring) — measurement only.

### Builder-log cross-checks (all confirmed from the logs, not the report)
- Scaling table in the eval matches `bench-release-profiling.log`
  cell-for-cell (all 16 rows).
- Debug numbers check: wall 934.27, buckets 918.67 (98.3%),
  interning 315.03 + 179.99 + 43.87 = 538.89 (57.7% of wall);
  debug/release ratios identity 11.9×, intern 15.2×, all_props
  6.2×, fresh-drop 3.0×; goto debug style 959.94 ms vs M72 parent
  951.34.
- Live cross-check: `driver-live.log` shows Wikipedia DCL
  4,560.92 ms / load 4,574.12 ms, title "Internet - Wikipedia";
  `count_css_rules.py` on the saved stylesheets gives
  1,046 + 67 + 188 = **1,301 rules**, exactly as claimed.
- True-no-default failure set: `diff` of the builder's 47 lines
  vs M72 is EMPTY.
- Wikipedia regression flake: rerun log
  `{"ok":true,"ms":4287,...}` — proven environmental by the
  plan §5 procedure.

### Caveats and corrections
1. The collect order effect (C-2017 104.83 vs D-2017 84.79 ms)
   stays UNPROVEN, as the builder states — the
   `RuleIndex::candidates` sort hypothesis is open, and it does
   not change any recommendation.
2. The discarded 152.45 ms feature-off run: environmental
   (load 1.44–1.75), discarded with a stated reason; the parent's
   own feature-off runs show no such excursion.
3. The first parent battery run was killed by a runtime restart
   ~2 min in (default phase); full re-run from scratch per the
   M71/M72 precedent — partial tallies are not used.

### Battery / regressions / fuzz (parent)
Full battery, re-run from scratch after the first parent run was
killed by a runtime restart ~2 min in (default phase); per the
M71/M72 precedent the partial run was discarded, not tallied.
Parent battery, 679 s: default **1209/0**, real-text **1229/0**,
no-default **1209/0** (clean, no flake), stub **45/0**,
true-no-default **70/47** (exit 101, expected), M11 style ✓,
M11 geometry ✓, fuzz **2000/2000**, 0 panics, slowest 15,779 µs.
Cross-check sum 3,764 passed / 47 failed — identical to the
builder's 3,764. The true-no-default failure set diffs EMPTY
against M72 (47/47, byte-identical).

Regressions: **72/73 in-run**, the single failure
`playwright-wikipedia.mjs` (`page.goto: Timeout 10000ms
exceeded` on live Wikipedia) — proven environmental by the
plan §5 procedure (release 30 s copy, diff-verified to differ
only in the four `10_000`→`30_000` strings, the
`target/debug`→`target/release` path, and the added comment):
`{"ok":true,"ms":4455,"title":"Internet - Wikipedia"}` → effective
**73/73**. Raw **9/9**. Gate 3 **23/23**. The rerun copy was
deleted after use.
