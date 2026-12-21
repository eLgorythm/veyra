# M78 — Style sharing cache (LRU 32, Stylo pattern)

## §0 — The question

The per-pass winner table (M74) already shares 9,194/9,205 = 99.88%
of styles *within one pass*. A cross-pass sharing cache (Stylo's
`SHARING_CACHE_SIZE = 32`) can only win across *different*
documents — navigation A → B, same stylesheets, different DOM. Per
hit it would skip collect + winners + identity + all_props-on-miss
— at the anchor ~12 ms of ~25 ms wall; at C-2017 it would skip
matching too (81–103 ms). But the cross-document hit rate was
UNKNOWN, and Blink REMOVED sharing (Bugzilla 1370604) — Stylo keeps
it, not universal. Rule (plan §2.1): **hit-rate measurement FIRST;
build ONLY if it clears the bar.**

## §1 — What was measured, and what shipped

### §1.1 The probe (decision instrument, now removed)

Two different wiki-scale documents, same stylesheet
(`wiki_markup(1150)` vs `wiki_markup_text(1150, 10_000)` — text
differs, style inputs identical). Temporary instrumentation:
per-element (sharing key, winner identity) records + key time,
LRU-32 simulation in the bench. Three probes, release, median of 7:

| probe | sens | key cost | unbounded | **LRU-32** | cold | evicted | UNSOUND | projected (corrected) | bar |
|---|---|---|---|---|---|---|---|---|---|
| wiki-anchor | 0 | 0.5 µs/el | 100.00% | **100.00% (9205/9205)** | 0 | 0 | 0 | **14.79 ms (37.2% of wall B)** | **CLEAR** |
| classed-B500 | 0 | 0.4 µs/el | 100.00% | 12.49% (1150/9204) | 0 | 8054 (87.5%) | 0 | −0.91 ms (−1.8%) | NOT CLEAR |
| trap-soundness | 13 | 0.8 µs/el | 65.52% | 65.52% (19/29) | 10 | 0 | 0 | 0.08 ms (18.6%) | raw-only |

Probe v1 (naive key: every position input hashed unconditionally)
failed first: key cost 5.4–12.3 µs/element (more than the per-hit
saving of ~2.1 µs) and LRU-32 hit rate **0%** — the key was strictly
finer than the winner identity (sibling index + preceding-siblings
hash made every key unique), and the preceding-siblings walk was
O(n²) (bench took 294 s). The v2 key fixed both, without moving the
Gate 1 bar:

- **Stylesheet-sensitive key:** a per-compiled-sheet mask — a
  position input enters the key ONLY when the sheet observes it
  (bit 1 sibling index, 2 type index, 4 sibling combinators,
  8 `:empty`; `:root` needs no bit — the parent-key chain already
  distinguishes the Document child). The UA sheet is position-clean
  (only type selectors + `input[type=hidden]`), so the wiki and
  classed probes run with sens 0 and the trap probe with sens 13.
- **O(1) position info:** `MatchContext` gained a per-parent type
  cache (one pass for totals, one for indices); the rolling
  prev-sibling hash is maintained O(1) in `compute_map`. Key cost
  fell 10× to 0.4–0.5 µs/element; the bench is back to ~64 s.

The classed-B500 12.49% is exactly the second-`<li>`-per-article
hits (1,150 of them): ~600 distinct keys cycle with period 100
articles > 32, so capacity — not the key — is the binding
constraint there. The trap probe's 65.52% with UNSOUND 0 is the
soundness evidence: the shifted `<li>`s and the class-`x` `<p>`
got different keys, as designed.

**Decision (plan §2.1/§3): Gate 1 CLEAR on the defined probe**
(wiki-anchor: hit rate 100% ≥ 50%, corrected projected saving
37.2% ≥ 20%). The cache ships. The classed limitation is a
documented finding (§5), not a scope expansion.

### §1.2 The finding that re-framed the gate: the cache shares WITHIN the pass too

The plan's after-implementation Gate 1 assumed a cold first
document (fresh engine, empty cache) vs a warm second document.
That distinction **collapses on the anchor**: the wiki fixture has
only 10–11 distinct sharing keys (html, head, body, article, h2, p,
b, a, ul, li), so a fresh engine hits ~100% after the first
occurrence of each key *inside the first pass itself*. Measured
directly (temporary test, since removed): fresh engine, first
`compute()` on the wiki fixture — cache_hits 9,193, misses 10,
len 10. The bench now prints the cold run's hits: **9,193/9,205
(99.87%)**.

So the cache's real effect is not (only) cross-document — it is
that the **key+lookup hit path is cheaper than the winner-table
path it replaces** (collect + winners + identity + lookup). Per
element the hit path costs ~0.5 µs (key) + one HashMap get + two
`Rc` clones, vs ~2.4 µs for the winner-table path. The cold-vs-warm
cut is therefore small *by construction* (cold already hits ~100%);
the meaningful comparison is cold-vs-anchor (compute with the
cache vs `compute_node` without it):

| run | anchor wall (no cache) | cold wall (cache) | warm wall (cache) | cold-vs-anchor | cold-vs-warm |
|---|---|---|---|---|---|
| 1 | 39.46 ms | 10.82 ms | 10.20 ms | −72.6% | +5.7% |
| 2 | 40.56 ms | 12.37 ms | 15.00 ms | −69.5% | −21.3% (warm slower — load noise) |

Warm buckets (run 2): collect 0.02 → 0.00 ms, winners 0.02 → 0.00,
identity 0.00, intern 0.09 → 0.00, all_props 0.15 → 0.00. The
classed pair is unchanged in shape: cold 49.00/51.95 ms, warm
53.47/52.38 ms (−9.1%/−0.8% — no win, as projected).

**Honest calibration:** the feature-on wall overstates the shipped
saving. On a hit the code also skips ~8 of the 9 `Instant` pairs
per element (~1.0 µs at 114 ns/pair) plus the M77 remainder's
start-call cost — the probe's corrected per-hit saving (2.1 µs,
bucketed time only) is the shipped-scale number, and the feature-on
~70% cut includes ~1 µs/element of harness overhead that the
shipped binary never pays. The shipped effect is measured by the
goto bench (§1.3), not by this table.

### §1.3 Shipped effect (feature-off binary)

| measurement | M77 / M78 baseline | M78 | delta |
|---|---|---|---|
| goto-timing wiki goto→DCL (median 7) | 83.1 ms | **61.56 ms** | **−26%** |
| goto-timing heavy-sub goto→DCL | 51.31 ms | 49.44 ms | −3.6% |
| goto-timing heavy-js goto→DCL | 140.31 ms | 145.16 ms | +3.5% (noise; JS-dominated) |
| engine goto bench wiki cold total | — | 59.89 ms | — |
| engine goto bench wiki **style** | 33.74 ms (M75 parent, loaded) | **13.46 ms** (min 13.07, max 14.03) | **−60%** |
| engine goto bench wiki parse | — | 30.34 ms | **parse is now the largest goto phase** |
| engine goto bench heavy-sub warm total / setup (teardown) | — | 72.55 / 65.38 ms | teardown unchanged (M72 §6 rec 2 territory) |

The −26% shipped goto cut is larger than the probe's corrected
37%-of-style-pass projection would predict on the style phase
alone (33.74 → 13.46 is −60%, not −37%): the probe's per-hit
saving counted bucketed time only, while the hit path also skips
unbucketed work (parent lookups' `Rc` clones are still paid — but
the winner-table `snapshot_matches` comparison and the
`drop_fresh` path are not). The load band differs between the two
measurements (M75 parent loaded vs this run post-restart), so the
−60% should be read as "large, same direction as the projection",
not as a precise figure. What is precise: parse (30.34 ms) is now
the largest wiki-goto phase — style is no longer the bottleneck
on the wiki fixture.

## §2 — Design (what shipped)

`SharingCache` (`computed.rs`): `FxHashMap<u64,
(Rc<ComputedStyle>, Rc<WinnerSnapshot>)>` + `VecDeque<u64>` LRU
order, capacity 32, on `StyleEngine`. Lookup before
`compute_winners` in `compute_map`'s loop; on a hit populate BOTH
maps (`by_ptr` style AND `by_ptr_snapshot` winner snapshot — the
child's parent identity comes from the snapshot) and skip
collect/winners/identity/all_props; on a miss compute normally and
insert under the element's key — **on every resolution** (winner
hit, collision, or miss; a winner-table hit inserts under THIS
element's key, which may differ from the first element's).

- **Key** (`sharing_key`, now permanent): parent key chain +
  tag + all attributes (sorted when > 1, DOM order when ≤ 1) +
  raw inline style + position inputs gated by the sensitivity mask
  (§1.1). `sharing_sensitivity` is scanned from the compiled rules
  in `ensure_compiled`.
- **Invalidation:** the cache is **cleared whenever the compiled
  rules are rebuilt** (`ensure_compiled` — stylesheet change or a
  media-dependent viewport change). The viewport is not in the key:
  the compiled rules already bake it in. No stale styles can be
  served under a live key.
- **Scope:** `compute()` (the production path) passes
  `Some(&mut self.sharing_cache)`; `compute_node` passes `None`.
  `compute_node` is bench/test-only (production uses `compute()` —
  verified by grep: engine-api uses `compute()` only), and opting
  it out keeps the anchor/scaling walls cold-comparable and the
  reconcile test unmodified.
- **Counters:** `sharing_hits` is a separate profile counter
  (NOT folded into `intern_hits` — a sharing hit never consults
  the winner table). `#[cfg(test)]` hits/misses/len on the cache
  for the adversarial tests.
- **What was removed:** all probe instrumentation — `ProbeData`,
  the probe thread-local + `reset/record/take_probe`,
  `set_probe_enabled`/`probe_sensitivity`, the bench `lru_sim` +
  `probe_pair` + probe section, and the lib.rs re-exports. The
  key/sensitivity/`MatchContext` type cache are permanent (the
  cache needs them; the type cache also fixes an O(n²) in
  `type_position`).
- **Files changed:** `crates/veyra-style/src/computed.rs`
  (cache, key permanence, engine fields, `compute_map`
  signature, 5 adversarial tests),
  `crates/veyra-style/src/profile.rs` (probe section removed,
  `sharing_hits` added), `crates/veyra-style/src/lib.rs`
  (probe re-exports removed),
  `crates/veyra-cli/src/bench.rs` (probe section replaced by
  `compute_pair` cold-vs-warm + cold-vs-anchor measurement,
  `sharing_hits` in the (v-b) print).

## §3 — Gates

### Gate 1 — probe bar + shipped effect

- Probe bar (before building): wiki-anchor hit rate 100% ≥ 50%,
  corrected projected saving 37.2% ≥ 20% → **CLEAR**. Classed
  NOT CLEAR (capacity, documented §5); trap CLEAR on raw only
  (corrected 18.6% < 20% — a 29-element fixture, not a gate).
- After implementation, the plan's literal cold-vs-warm ≥ 20%
  **does not apply as written**: cold already hits 99.87% within
  the pass (§1.2), so cold-vs-warm is +5.7% / −21.3% (noise).
  The effect that DID materialize, on the plan's own terms, is
  the per-pass wall cut: cold-vs-anchor −72.6% / −69.5%
  (feature-on; overstated, §1.2) and the shipped wiki goto
  −26% with the style phase 33.74 → 13.46 ms. **Adjudication of
  the re-framed gate is for §7.**
- Scaling (compute_node, cache provably out of the path):
  run 1 C-2017 215.91 / D-2017 191.78 (winners 28.40 / 28.59,
  ratio 0.99× — reproduces the M75 ~1.0×); run 2 C-2017 303.66 /
  D-2017 187.79 (winners 37.48 / 27.90, ratio 1.34×) — the C row
  caught a load spike (same 1.34× shape as M75's parent run 1);
  A-2017 282.27/296.81 and B-2017 61.41/56.05 are in the baseline
  band (281.74 / 56.22). No regression attributable to the cache.

### Gate 2 — zero drift

Battery (1,816 s, one clean run, exit 0; true-no-default exit 101
as expected):

| phase | M77 parent | M78 | delta |
|---|---|---|---|
| default | 1221 | **1226** | +5 (the 5 new adversarial tests) |
| real-text | 1241 | **1246** | +5 |
| no-default | 1221 | **1226** | +5 |
| stub | 45 | **45** | 0 |
| true-no-default | 70/47 | **70/47, failure set byte-identical** (strict-pattern diff vs M77: EMPTY) | 0 |
| fuzz | 2000/2000 | **2000/2000, 0 panics, slowest 20,395 µs** | 0 |
| M11 style + geometry hashes | ✓✓ | **✓✓** (both hash tests pass) | 0 |

Cross-check sum: 1226+1246+1226+45+70 = **3,813 passed / 47
failed** (M77: 3,798 — the +15 is exactly 5 new tests × 3
phases). veyra-style suite alone: 64 passed / 0 failed
(feature-off), 65 / 0 (feature-on, +reconcile).

Regressions: **72/73 in-run** (only `playwright-wikipedia.mjs`,
the known environmental flake) → proven environmental with the
release 30 s copy (`{"ok":true,"ms":5421}`, copy diff-verified
and deleted) → effective **73/73**.
Raw: **9/9**. Gate 3: **23/23**.

### Gate 3 — eval doc consistent with logs

This doc's numbers are taken from `~/workspace/m78-logs/`:
`bench-probe2-profiling.log` (probe v2),
`bench-cache-profiling.log` + `bench-cache-profiling2.log`
(bench runs 1–2), `bench-shipped-goto.log`,
`bench-shipped.log`, `bench-baseline-profiling.log` /
`bench-baseline-shipped.log` (M78 baselines).

## §4 — Tests

- veyra-style suite: **64 passed / 0 failed** (feature-off),
  **65 passed / 0 failed** (feature-on, +reconcile). The 5 new
  tests are the adversarial set below; the pre-M78 count was 59
  (+reconcile under the feature) — the arithmetic is 59 + 5 = 64.
- M74 differential 4/4, cascade 11/11, reconcile 1/1 — all
  **UNMODIFIED and green** with the cache live (the differential
  tests run through `compute()`, so they exercise the cache).
- New adversarial tests (all green):
  1. `sharing_cache_cross_document_shares_styles` — A then B,
     same sheets: B's dump byte-identical to A's, cache hits > 0,
     len ≤ 32, and B's dump equals a fresh engine's.
  2. `sharing_cache_same_attrs_different_sibling_position` —
     the probe's trap sheet as a unit test: the shifted `<li>`
     is blue (`#0000ff`, nth-child(2)), the first `<li>` is red
     (`#ff0000`, :first-child); dump equals a fresh engine's.
  3. `sharing_cache_same_attrs_different_parent_style` — same
     `.k` child under `.r` vs `.b` parents: inherits blue
     (`#0000ff`); dump equals a fresh engine's.
  4. `sharing_cache_stylesheet_change_invalidates` —
     `set_stylesheets` red → blue: recompute is blue, misses
     increase (no stale serve), dump equals a fresh engine's.
  5. `sharing_cache_lru_eviction_still_correct` — 40 distinct
     keys > capacity 32: len == 32; the evicted first key (c0)
     misses on recompute and still computes `#100000`; dump
     equals a fresh engine's.

## §5 — What this does NOT do (findings, not scope)

1. **Class-cycling documents (~600 distinct keys, period > 32)
   get ~0% from LRU-32** (classed-B500: 12.49% hits, −0.8% wall).
   Capacity is the binding constraint, not the key. A bigger
   cache is NOT proposed here — it is a finding, not scope
   expansion (and Blink's removal of sharing is a standing
   caution that bigger is not obviously better).
2. **The winner table is still there.** The sharing cache
   subsumes its within-pass sharing for repeated keys (the hit
   path is cheaper), but the winner table still resolves
   same-winner-different-key elements (e.g. same winners via
   different tags) and still backs the differential tests.
   Removing it is a separate decision, not taken here.
3. **The plan's literal cold-vs-warm gate is retired by the
   finding in §1.2** — cold already hits ~100% within the pass,
   so "warm second document" adds ~5% at most on the anchor.
   The cross-document win that remains is for documents whose
   keys do NOT repeat within themselves (each key seen once per
   document, repeated across documents) — the probe's 100%
   unbounded hit rate is that case, and the shipped goto
   (−26%) is its measured effect on a real navigation-shaped
   fixture.
4. **No change to the per-pass winner table, no rule-tree work,
   no bucket redefinition.** The `sharing_hits` counter is new
   but the ten buckets are untouched; the reconcile test's
   assertion (every element does exactly one intern lookup) is
   untouched because it runs through `compute_node` (no cache).
5. **Viewport/media invalidation is by rebuild, not by key.**
   A viewport change that is NOT media-dependent does not
   rebuild the rules and does not clear the cache — correct,
   because such a change cannot change any computed style.

## §6 — Ordered next steps

1. **M79 Playwright-protocol implementation** (chain step 5;
   El's 2026-11-11 assignment; research done). Diff the BiDi
   spec delta June → November 2026 WD first (the 2026-11-11
   research used the 22 June 2026 WD; WDs were published 9, 10,
   11 Nov 2026 — per-section delta not yet diffed).
2. The (b) lazy fill / (c) `CssValue` interning choice (M76 §6
   rec 3) is still El's decision, not a chain step. The cache
   does not change its arithmetic much: all_props is already
   0.10–0.15 ms at the anchor; (b)/(c) now matter only at
   B-2017-scale distinct-winner counts (6.2–6.5 ms).
3. Parse is now the largest wiki-goto phase (30.34 ms vs style
   13.46 ms) — the next profiling target if El wants more goto
   wins (M72 §6 rec 4 territory: profile first composite).
4. Heavy-sub warm teardown (65.38 ms setup, ~90% of warm goto)
   is still open (M72 §6 rec 2).

## §7 — Parent verification (2026-11-13 ~04:35 WIB)

### §7.1 — What the parent did

Own debug + release builds (exit 0). Own differential tests
(4/4, 77.15 s), cascade tests (11/11), reconcile test (1/1,
feature-on), and the 5 new adversarial tests (5/5) — all
unmodified. Code reads: `SharingCache` (`computed.rs:742`,
FxHashMap + VecDeque, CAPACITY 32, stores
`(Rc<ComputedStyle>, Rc<WinnerSnapshot>)`); `sharing_key`
(:923, parent-key chain + tag + all attrs via `feed_attrs`
(sorted when > 1, DOM order when ≤ 1) + raw inline style +
sens-gated position inputs — bit 1 sibling index/total,
bit 2 type index/total, bit 4 rolling prev-sibling hash,
bit 8 `:empty`); `sharing_sensitivity` (:840, recurses into
`:not(...)`, sibling combinators set bit 4, `:root` needs no
bit — the parent-key chain distinguishes the Document child);
hit path populates BOTH maps (`by_ptr` + `by_ptr_snapshot`)
and pushes to `map.entries` before `continue`; miss path
inserts into the cache on every resolution; invalidation is
`sharing_cache.clear()` in `ensure_compiled` (:1429) when
the compiled rules are rebuilt; `compute_node` passes no
cache (:1076, :1470); production (`engine-api`) uses
`compute()` only. Probe instrumentation is fully removed
(grep for `ProbeData|probe_sensitivity|set_probe_enabled|
lru_sim|probe_pair` across veyra-style + bench.rs: no hits).
The rolling `prev_hash` advances for every element (the
update sits before the hit check), and `by_ptr_key` is
inserted before the lookup — so a hit cannot corrupt the
next sibling's key or a child's parent key. Own profile
bench (feature-on) + own shipped goto (feature-off). Own
battery (904 s), regressions, raw, Gate 3. All drivers
copied from `~/workspace/m77-logs-v/` and diff-verified
identical except `L=`.

### §7.2 — The win, reproduced on the parent's own run

The parent's profile bench (load avg ~1.0, relatively idle)
reproduces the builder's numbers almost exactly:

- Anchor (no cache, `compute_node`) wall **39.63 ms** vs
  the builder's 39.46 / 40.56 ms.
- Cold (cache, first `compute()`) **10.89 ms**
  (sharing_hits 9193/9205 = 99.87%) vs warm **10.68 ms** —
  cold-vs-anchor **−72.5%**, cold-vs-warm **1.9%**.
- Warm buckets: collect 0.02 → 0.00, winners 0.01 → 0.00,
  identity 0.00, intern 0.09 → 0.00, all_props 0.14 → 0.00.
- Classed warm sharing_hits **1150/9204 (12.5%)** —
  reproduces the builder's 12.49% exactly.

The shipped effect (feature-off, parent's own numbers):
wiki goto→DCL median **59.11 ms** vs the M77 parent's
loaded 83.45 ms — **−29%**, in the same band as the
builder's −26% (83.1 → 61.56). Heavy-sub 49.75 ms
(builder 49.44) and heavy-js 152.18 ms (builder 145.16,
JS-dominated) are within noise. The engine goto bench's
style phase (33.74 → 13.46 ms, builder) is not re-measured
here — the driver-level goto cut is the shipped-scale
evidence, and it agrees in direction and size.

### §7.3 — Adjudication: Gate 1 PASS on the re-framed reading

The plan's literal Gate 1 (second-document wall cut ≥ 20%
vs the same document computed cold) **does not apply as
written** — and the builder is right that it collapses.
The finding in §1.2 is real and reproduced above: the wiki
fixture has only 10–11 distinct sharing keys, so the cold
run already hits 99.87% *within the first pass itself*.
Cold-vs-warm was never going to measure anything on this
fixture; it measures 1.9%, which is noise. The plan's gate
was written before the within-pass sharing was understood —
the parent's plan error, owned here (same pattern as the
M74 all_props and M75 absolute-threshold adjudications).

What the gate was *for* — the cache earns its keep — is
satisfied on the evidence that did materialize: the probe
bar cleared on the defined probe (wiki-anchor hit rate
100% ≥ 50%, corrected projected saving 37.2% ≥ 20%), and
the shipped effect is a real per-pass wall cut
(cold-vs-anchor −72.5% feature-on, overstated by the
skipped `Instant` pairs as §1.2 honestly notes) plus a
shipped goto cut of −26% (builder) / −29% (parent).
**Gate 1: PASS on the re-framed reading.** The literal
cold-vs-warm formulation is retired — §5.3 already says
so, and this §7 concurs.

Two caveats stay on the record. First, the feature-on
−72.5% overstates the shipped saving (a hit also skips
~8 of the 9 `Instant` pairs per element, ~1.0 µs, that
the shipped binary never pays) — the honest shipped
number is the goto cut, −26% to −29%. Second, the classed
limitation is real: on the classed-B500 fixture the LRU-32
hit rate is 12.5% and the wall does not move, because ~600
distinct keys cycle with period 100 > 32. That fixture is
adversarial by construction (a fresh class every article);
real pages repeat classes within the page, so their
within-pass hit rate would be higher — but that is not
measured here, and no claim about real class-heavy pages
is made. A bigger cache is not proposed; Blink's removal
of sharing remains a standing caution.

### §7.4 — Zero drift (parent)

Battery (904 s, one clean run, no restart kill): default
**1226/0**, real-text **1246/0**, no-default **1226/0**,
stub **45/0**, true-no-default **70/47** with the failure
set byte-identical to M77 (47/47, strict-pattern diff
EMPTY), M11 style ✓ + geometry ✓, fuzz **2000/2000**,
0 panics (slowest 19,972 µs). Cross-check sum
1226+1246+1226+45+70 = **3,813 passed / 47 failed** —
exactly the builder's totals (+15 vs M77 = the 5 new
adversarial tests × 3 phases). Regressions: the first
parent run was killed by a runtime restart at 60/73 —
full re-run from scratch per the M71 precedent (1,076 s):
**73/73 in-run** (Wikipedia passed outright this time,
no flake procedure needed); raw **9/9**; Gate 3 **23/23**.
Differential 4/4 + cascade 11/11 + reconcile 1/1 +
adversarial 5/5 on the parent's own run.

### §7.5 — Verdict

**M78 DONE. Gate 1 PASS (re-framed), Gate 2 PASS,
Gate 3 PASS.** The style sharing cache ships: the style
phase is no longer the bottleneck on the wiki fixture
(parse, 30.34 ms, is now the largest goto phase), and the
shipped wiki goto is ~29% faster on the parent's own
numbers. The classed-capacity limitation and the
feature-on overstatement are documented, not hidden.

Next: STOP — El 2026-11-13 04:04 WIB ("kalau M78 sudah
selesai berhenti dulu, jangan lanjut M79"). M79
(Playwright-protocol implementation, BiDi spec delta
June → November 2026 WD diffed first) is NOT started;
the chain is parked until El says otherwise.
