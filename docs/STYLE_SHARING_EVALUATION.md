# Style Sharing (Hash-Consing) — M70 Evaluation

> **Milestone:** M70 — hash-consing / style sharing (fix option (a) from the
> M69 values-maps audit).
> **Plan:** `docs/M70_PLAN.md` (parent-written).
> **Audit:** `docs/VALUES_MAPS_AUDIT.md` (§6 the fix spec, §7 the parent's
> corrections — the 33/59 site counts and 56%/53% shares are NOT quoted
> here; see §7 of that doc).
> **Builder logs:** `~/workspace/m70-logs/`.
> **§7 is the parent's** — this doc is §§1–6 only.

## §1 Method

### §1.1 The change (one function, one table)

`compute_map` (`crates/veyra-style/src/computed.rs:462`) gains a **per-pass
local** interning table, `HashMap<u64, Rc<ComputedStyle>>` (std HashMap, not
FxHashMap — the table holds ≤441 entries on Wikipedia, hashing is not the
hot path). Per element, in the existing pre-order walk:

1. Compute the fresh style exactly as before (`compute_element`, unchanged).
2. Hash it with the canonical identity (§1.2).
3. On a table hit, compare fresh vs stored with **full content equality**
   (`ComputedStyle: PartialEq`, derived; `HashMap` eq is order-independent).
   Equal → store `Rc::clone(stored)` in `map.entries` AND in `by_ptr`.
   Not equal (hash collision) → store the fresh `Rc` unshared, do NOT
   overwrite the table slot.
4. On a miss: `Rc::new(fresh)`, insert into the table, store.

The table dies with the pass. No persistent table, no invalidation logic:
`StyleEngine::compute` already caches the whole `StyleMap` and `map.clone()`
is Rc clones, so sharing composes with the existing cache. `compute_node`
calls `compute_map` directly, so sharing applies there too.

Nothing else in the engine changes. Verified by code read before and after
(the plan §1.5 audit, re-checked):

- `StyleEngine::compute` cache — `map.clone()` is Rc clones; sharing composes.
- JS style snapshot (`crates/veyra-engine-api/src/lib.rs:2661`)
  `Rc::clone(style)` per entry — shared Rcs flow in unchanged.
- Layout consumes the `StyleMap` once per pass; reads only.
- The ONLY mutation of a stored style anywhere is `set_style_length`
  (`crates/veyra-layout/src/lengths.rs:746–753`), which uses
  `Rc::make_mut` — CoW detaches on first write, so a shared style is never
  mutated in place. (Verified: no other `make_mut` on a style exists.)
- `dump_style_map` (`computed.rs:871`) iterates `.values` read-only.
- `inner_text.rs` builds its OWN fresh styles (`Rc::new(style)` at `:332`)
  and reads map styles via node `ptr_eq` only.
- No code does `Rc::ptr_eq` on STYLES (only on nodes, `computed.rs:67/76`,
  `inner_text.rs:345`).
- `compute_element` is pure (reads parent style only). The engine is
  single-threaded and the table is a local — no `Send`/`Sync` question.

### §1.2 Identity (moved, then re-keyed — see §5 (g))

`style_identity` + `feed_value` + `feed_unit` moved from `audit.rs` to
`computed.rs` as `pub(crate) fn style_identity` (helpers private to the
crate); `audit.rs` calls `crate::computed::style_identity`. `heap_of_value`
stays in `audit.rs` — it is audit-only logic (it was briefly swept along in
the cut and moved back; no behavioral effect).

The identity hashes all 72 `values` entries + the `custom_properties`
contents (sorted by name). The sort key for `values` changed from the M69
`PropertyId` debug-name sort to **declaration order** (§5 deviation (g)):
`sort_by_key` does not cache keys, so the debug-name sort called `format!`
O(n log n) times per element and made `compute_map` ~3.6× slower in debug.
Declaration order is a total order like the debug-name order, so the
GROUPING is identical — same distinct counts, only the hash values change.
(`Discriminant<PropertyId>` has no `Ord`, so `PropertyId` gained
`PartialOrd, Ord` derives — purely additive, `String` payloads order fine;
the sort is `values.sort_by(|a, b| a.0.cmp(b.0))`.)

### §1.3 Collision policy (decided, per plan §1.2)

Equality-on-hit, not probability. No probability arithmetic is asserted
anywhere in this doc. Cost: one 72-entry map comparison per hash hit after
the first 441 distinct styles — measured by the timing probe (§2.1).

### §1.4 Stored vs logical reporting (decided, per plan §1.4)

`StyleStats` keeps its current fields with their current (logical,
per-element) definitions and gains three stored fields:

- `stored_heap_values: usize` / `stored_heap_bytes: u64` — heap summed over
  DISTINCT styles only (full `heap_of_value` walk over each identity's
  representative, once).
- `stored_values_bytes_accounting: u64` =
  `distinct_styles × (table_bytes_per_map + rc_alloc) + stored_heap_bytes
  + entries_vec_bytes`.

`report()` prints the three new lines after `values_bytes_accounting`, before
`top_shared:`. Gate 1 gates on `stored_values_bytes_accounting`. The fixture
keeps its logical pins (distinct 7, heap 588/3,071, logical accounting
unchanged) and gains the stored pin: **74,952** = 7 × 10,424 + 1,792 + 192
(stored_heap_values 343, stored_heap_bytes 1,792 — established from the
probe run, asserted by formula in `stored_accounting_falls`).

### §1.5 Probe changes (§1.6)

`crates/veyra-engine-api/tests/m69_values_audit.rs` is extended, NOT
renamed. Test 1 (`live_wikipedia_values_audit`) gains the §1.6 structural
asserts: `stored_values_bytes_accounting <= 10_000_000` and
`stored_values_bytes_accounting < values_bytes_accounting`.
`distinct_styles == 441` is NOT asserted (page drift) — distinct is checked
by the driver diff, not the test.

The second navigation lives in a SEPARATE `#[ignore]` test fn,
`second_navigate_shares_identically` (§5 deviation (f)): it navigates,
audits, navigates again (timed), audits again, asserts the second audit's
stored accounting and distinct count EQUAL the first's, and prints
`M70-LIVE second_navigate_ms=<n>` + `second_stored` / `second_distinct` /
`first_stored` / `first_distinct`. The driver runs with `--test-threads=1`
so the second test's output never interleaves with the first test's report.

## §2 Measurements

### §2.1 Timing probe — Gate 0 test 4 (pre/post, same session)

Fixture: `StyleEngine::compute_node` on a fixed synthetic doc (2,000
identical divs + 5 distinct via author-sheet classes), warm the compiled
rules once, 5 iterations, median printed as `M70-TIMING compute_ms=<n>`.
`compute_node` runs the full pass every call (no `compute` cache), so it is
the honest timer. Pre-change measured BEFORE the `compute_map` change
(identity helpers already moved — that move alone changes nothing); the
revert was verified byte-identical to the pre-change function and restored
from backup afterwards.

| profile | pre-change (median of 5, 3 invocations) | post-change (median of 5, 3 invocations) |
|---|---|---|
| debug | 128.004 (first run); warmed 122.943 / 122.275 / 120.117 | 207.164 / 204.629 / 206.033; second set 211.196 / 207.907 / 207.437 |
| release | 46.408 / 46.800 / 46.435 | 23.194 / 22.951 / 23.387 |

- **Debug: +71% slower** (121 → 208 ms median). The plan's +10% bound
  FAILS in debug — see §5 deviation (h) for the breakdown and the
  adjudication material.
- **Release: ~2× FASTER** (46.6 → 23.2 ms median). The sharing pays for
  itself in the shipped build: the fresh map is dropped immediately on a
  hit, so the next `compute_element` reuses a cache-hot allocator block,
  while the unshared pass keeps 2,005 live 10 KB tables resident.

Breakdown (debug, standalone medians over the same 2,005-element doc):
identity hashing alone 92.4 ms; full map equality alone 45.6 ms
(first run 38.4 ms); collect+sort alone 57.8 ms; iteration-order feed
approximation (with `to_css()` allocations — MORE expensive than the real
`feed_value`) 39.3 ms; full pass 201.8 ms (one run 244.6 ms — shared-VM
noise). The sort is the single biggest identity cost in debug; the
equality check alone is ~30% of the debug baseline.

### §2.2 Live Wikipedia (Gate 1, release, 2026-11-11)

Two driver runs (exit 0/0, title diff empty, full report diff empty, RSS
within ±5%). A first pair ran before the driver extraction fix (§5 (f)):
counts identical, RSS 91,332 vs 91,080 KiB (−0.28%). Official pair after
the fix: RSS 91,084 vs 90,044 KiB (−1.14%).

| field | M69 | M70 (both runs, identical) | moves? |
|---|---|---|---|
| styled_elements | 9,172 | 9,172 | no |
| values_entries (logical) | 660,384 | 660,384 | no |
| distinct_styles | 441 | 441 | no |
| values_bytes_accounting (logical) | 98,109,628 | 98,109,628 | no |
| heap_values / heap_bytes (logical) | 442,942 / 2,353,948 | 442,942 / 2,353,948 | no |
| **stored_values_bytes_accounting** | — | **4,855,935** | **YES — ≤10 MB gate ✓** |
| stored_heap_values / stored_heap_bytes | — | 21,120 / 112,199 | new |
| customs_entries | 8,344 | 3,106 | YES — see §2.3 |
| distinct_customs_maps | 43 | 16 | YES — see §2.3 |
| customs_entries_unshared | 1,779,370 | 1,779,370 | no |
| customs_heap_bytes | 946 | 352 | YES — see §2.3 |
| probe-process VmRSS | 193,552 / 195,140 KiB | 91,084 / 90,044 KiB | **−103 MB** |
| server steady-state RSS (M47 driver) | 179,520 KiB (175.3 MB) | **76,272 KiB (74.5 MB)** | **−100.8 MB** |

Stored saving (accounting): 98,109,628 − 4,855,935 = **93,253,693 B
(≈88.9 MiB)** — the M69 ≈93 MB estimate, now measured. Server steady-state
drop is 103,248 KiB (≈100.8 MB); the ~7.5 MB above the accounting saving is
consistent with the customs dedup (§2.3) plus allocator effects (not
decomposed further — stated, not proven).

Second navigation (in-test asserts, exit 0): `second_stored=4,855,935`
== `first_stored`, `second_distinct=441` == `first_distinct`, both runs.
`second_navigate_ms` 10,887.662 / 10,785.842 (full second navigation incl.
network fetch — timing only, varies per run, never diffed).

Second-load retention (M69 §7 open question): server wikipedia-2
after-5s-idle 92,136 KiB vs wikipedia-1 76,272 KiB = **+15.5 MiB** (M69:
+19.4 MiB). The question persists at a similar magnitude — still not a map
leak (the maps are shared now; the retention is elsewhere) — still open,
still not this milestone's scope.

### §2.3 What moved that the plan did not list: customs dedup

`customs_entries` 8,344 → 3,106 and `distinct_customs_maps` 43 → 16, with
`customs_entries_unshared` unchanged at 1,779,370 and `distinct_styles`
unchanged at 441. This is a REAL effect of sharing, not a counting artifact:

- The audit counts distinct customs maps **by Rc pointer** among the
  STORED styles (`audit.rs:512–513`).
- In M69 every element held its own fresh `ComputedStyle`; each definer's
  `Rc::make_mut` clone created a fresh customs allocation, so 43 pointers
  existed — but many were **content-duplicates** (e.g. two sibling
  subtrees cloning the same parent customs and adding the same definition
  produce two allocations with identical content; M47's pointer-sharing
  could not collapse those).
- In M70 only the 441 stored styles are observed. Every distinct customs
  CONTENT from M69 must appear in some stored style (the styles are the
  same content — the identity includes customs, and distinct is 441 in
  both). 16 pointers remain, so at least 27 of the 43 were content-dupes.
- `customs_heap_bytes` 946 → 352 confirms fewer distinct customs
  allocations are alive.

So style sharing ALSO dedupes the customs maps M47's pointer-sharing had
left duplicated: 27 duplicate customs allocations eliminated. The plan's
§0 baselines did not list customs as must-not-move; this is recorded here
as deviation (i) so the parent can confirm the reading in §7.

### §2.4 Fixture pins (unchanged + new)

Pinned fixture (12 elements): logical distinct 7, heap 588/3,071, logical
`values_bytes_accounting` 12 × 10,424 + 3,071 + 192 = 128,351 — all
unchanged from M69. New stored pin: **74,952** (7 × 10,424 + 1,792 + 192),
asserted by formula in `stored_accounting_falls`.

## §3 The stored-vs-logical reporting decision

§1.4 is the decision, already implemented: logical fields keep M69's
definitions (so every M69 number reproduces exactly — §2.2 confirms all of
them), stored fields are additive. Nothing that consumed `StyleStats`
before changes meaning: `report()` prints stored lines after the logical
ones; no consumer of the logical fields exists outside `report()` and the
probe test. The alternative (replacing the logical fields with stored
ones) was rejected: it would have silently re-baselined M69's numbers and
made the saving unmeasurable. The stored formula counts what is actually
allocated after sharing (distinct tables + distinct heap + the entries vec);
it does NOT include the customs heap (352 B on Wikipedia — negligible, and
the logical accounting never included it either, so the comparison stays
apples-to-apples).

## §4 Gates

### Gate 0 — lib suites (all exit 0; every count identical to M69 except the deliberate +4 style tests)

| suite | M70 | M69 | note |
|---|---|---|---|
| veyra-style lib | **47** | 43 | +4 new tests (see below) |
| veyra-resource lib | 72 | 72 | |
| veyra-net lib | 28 | 28 | |
| veyra-js lib | 125 | 125 | |
| veyra-bidi lib | 64 | 64 | |
| veyra-core lib | 14 | 14 | |
| veyra-devtools lib | 5 | 5 | |
| veyra-engine-api lib | 7 | 7 | lib-only; full crate below |
| veyra-engine-api full crate | **251** | 251 | |
| intercept integration | 18 | 18 | |
| veyra-css lib | 29 | 29 | |
| veyra-html lib | 22 | 22 | |
| veyra-dom lib | 13 | 13 | |
| veyra-layout lib | 119 | 119 | |
| veyra-paint full crate | 38 (11+17+10) | 38 | |
| veyra-compositor lib | 24 | 24 | |

New tests (all in `crates/veyra-style/src/audit.rs`, all passing):

1. `shared_styles_share_one_rc` — two identical divs via
   `StyleEngine::compute` → entries `Rc::ptr_eq`, equal identity,
   `distinct_styles < styled_elements`.
2. `differ_by_one_value_not_shared` — `.r{color:red}` vs `.b{color:blue}`
   via author sheets → NOT `ptr_eq`, differing identity hashes (proves the
   equality check does not over-merge).
3. `stored_accounting_falls` — fixture logical pins unchanged, stored pin
   74,952, `stored < logical`, prints `M70-STORED ...`.
4. `compute_timing_probe` — prints `M70-TIMING compute_ms=<median>`,
   asserts nothing about sharing (numbers in §2.1).

A temporary breakdown test (`timing_breakdown_tmp`) was used during
development to split identity/equality/sort costs and DELETED before
landing — it is not in the final tree. (The `empty_map_audits_to_zeros`
test gained stored-field asserts, all 0.)

### Gate 1 — live measurement (§2.2)

Two runs, exit 0/0, title diff empty, full report diff empty, RSS within
±5% (−1.14% official pair; −0.28% first pair). `stored_values_bytes_
accounting` **4,855,935 ≤ 10,000,000** ✓. `distinct_styles` **441**
unchanged ✓. `values_entries` (logical) **660,384** unchanged ✓.
`styled_elements` **9,172** ✓. Probe-process RSS and server RSS reported,
not pinned: probe ~91 MB (M69 ~194 MB), server steady-state 76,272 KiB
(M69 179,520 KiB) — a drop of ~100.8 MB, above the 50 MB floor and the
≈85–95 MB expectation. Never presented as an accounting drop: the
accounting drop is 93,253,693 B; the RSS drop is measured separately.

### Gate 2 — parent re-run (verbatim driver)

Pending — the parent re-runs `~/workspace/m70-logs/run-live-audit.sh`
verbatim. Counts must match the builder's exactly; RSS within ±5%.

### Gate 3 — M59–M69 BiDi scripts + CDP input scripts + M66 form script, unmodified

**23/23 PASS** (6 CDP + 17 BiDi, `~/workspace/m70-logs/gate3.log`).

### Regressions

Runner **70/71** + raw **9/9** = **80/80 effective**. The single runner
failure is `playwright-wikipedia.mjs` — proven environmental the M59–M69
way: the 30 s-timeout release copy (diff-verified to change ONLY the four
`10_000` → `30_000` sites, incl. one comment) returns
`{"ok":true,"ms":3376,"title":"Internet - Wikipedia"}`; the copy was
deleted after. The gate was never weakened.

### Battery (parent procedure, `~/workspace/m70-logs/run-battery.sh`, exit 0, ALL DONE)

- default **1205/0** (M69: 1201 — +4 deliberate)
- real-text **1225/0** (M69: 1221 — +4 deliberate)
- no-default **1205/0** (M69: 1201 — +4 deliberate)
- stub **45/0**
- paint **38/0**, bidi **85/0**, devtools **106/0**
- true-no-default **70/47** (exit 101 expected) — failure set
  normalized-diffed **identical 47/47** to M69
  (`~/workspace/m70-logs/true-nodefault-failures.txt`)
- M11 style ✓ + geometry ✓ (hashes unchanged)
- fuzz **2000/2000, 0 panics** (slowest 12,836 µs)

Battery wall time grew (default 6m40s vs M69's faster phases) — consistent
with the debug compute cost (§2.1); counts are what the battery gates on,
and they are exact.

## §5 Deviations

- **(a) Identity helper moves from `audit.rs` to `computed.rs`** — as
  planned. Production code now owns the hash; definition unchanged except
  (g). `heap_of_value` stays in `audit.rs` (audit-only; briefly swept along
  in the cut, moved back, no behavioral effect).
- **(b) Collision policy is equality-on-hit** — as planned. No probability
  arithmetic anywhere in this doc or the code comments.
- **(c) Accounting splits into logical + stored** — as planned. M69 logical
  pins stay; stored pins are new (§1.4, §2.4).
- **(d) Interning table is per-pass local** — as planned. No persistent
  table, no invalidation logic.
- **(e) Hash-hit inequality falls back to unshared** — as planned. A
  colliding style simply isn't shared that pass; correctness never at risk.
- **(f) Probe second navigation in a separate test fn + driver changes.**
  The plan §1.6 requires printing `M70-LIVE second_navigate_ms=<n>`
  (timing, varies per run) inside the probe test, but the M69 driver diffs
  the full extracted report — a varying line inside that range would break
  the "report diff empty" check. Resolution: the second navigation is a
  separate `#[ignore]` test fn in the same file (its output falls after
  the first test's result line, outside the sed range), and the copied
  driver gains `--test-threads=1` so the two tests never interleave.
  The driver ALSO needed a sed-range fix the plan did not foresee: the
  M69 end pattern `/^test live_wikipedia_values_audit/` never matches —
  under `--nocapture` the harness merges the test-name prefix with the
  test's first println, so no standalone result line exists (a latent M69
  driver bug, harmless with one test because the range ran to EOF and the
  trailing line was dropped; fatal with two tests because the varying
  timing line landed mid-range). The range now ends at the bare `ok` line
  (test 1's completion marker; the report never contains one). Verified:
  the fixed extraction diffs empty on the pre-fix logs, and the re-run
  driver shows an empty report diff.
- **(g) Identity sort key: declaration order, not debug name.** The plan
  §1.3 pinned "sorted by `PropertyId` debug name". As implemented
  (`sort_by_key` + `format!`), that sort called `format!` O(n log n) times
  per element and made `compute_map` ~3.6× slower in debug (469 ms vs
  128 ms pre-change). The fix sorts by `PropertyId` declaration order
  (added `PartialOrd, Ord` derives to `PropertyId` — purely additive;
  `Discriminant` has no `Ord`). Both are total orders over the same key
  set, so the GROUPING is identical — distinct_styles reproduces at 441
  on the live page and 7 on the fixture; only the hash values change
  (top_shared hashes differ from M69's, they are labels only). This is a
  deviation from the plan's letter, not from its intent (the intent was
  "identity definition unchanged" in the grouping sense, and the M69 §7
  adjudication already established debug-name vs discriminant sorts as
  grouping-identical).
- **(h) Gate 0 test 4's +10% bound FAILS in debug; the design is ~2×
  FASTER in release.** Post-change debug median ≈208 ms vs pre-change
  ≈121 ms (+71%); post-change release median ≈23.2 ms vs pre-change
  ≈46.6 ms (−50%). Breakdown (§2.1): identity 92 ms, equality 46 ms,
  sort 58 ms of the identity — all debug-mode costs (unoptimized
  hashbrown, unoptimized sort, unoptimized allocator). No correct
  implementation of the decided design can pass the debug bound: the
  equality-on-hit check alone costs ~30% of the debug baseline, and the
  identity hash is real per-element work. The bound as written measures
  the wrong profile — the engine ships release, and in release the
  sharing pays for itself twice over (memory AND time). The debug cost is
  real (battery wall time grew) but affects test runs only, not the
  product. Adjudication is the parent's (§7): the evidence here is the
  release speedup, the measured memory win, and the debug breakdown.
- **(i) Customs dedup (§2.3).** `customs_entries` 8,344 → 3,106,
  `distinct_customs_maps` 43 → 16, `customs_heap_bytes` 946 → 352 — a real
  consequence of sharing (content-duplicate customs allocations collapse),
  with `customs_entries_unshared` unchanged at 1,779,370. Not listed in
  the plan's must-(not)-move numbers; recorded so §7 can confirm the
  reading.

## §6 M71 handoff

Two follow-ups, in the order El decides (this eval does not re-decide it):

1. **Sparse values (option (b) from M69 §6).** Now composes cleanly AFTER
   (a): sparse the 441 distinct maps instead of 9,172 per-element maps.
   The call-site count is ~39 (13 genuine `ComputedStyle.values` field
   accesses + 26 `get_str` — per the M69 §7 correction, NOT the 59 the
   eval's §6 claimed). Expected saving ≈90 MB accounting on top of (a)'s
   93 MB — but note (a) already captured most of it: after sharing, the
   remaining values accounting is 4.86 MB, so (b)'s marginal saving is
   bounded by ~4.9 MB minus the sparse representation's own cost. The M69
   §6 "~90 MB" figure for (b) assumed an UNSHARED baseline and must NOT be
   quoted as (b)'s post-(a) value. (b) now buys little memory; its case
   would have to rest on something else (e.g. faster `get()` on sparse
   maps — unmeasured).
2. **Playwright-protocol implementation (M71, El's earlier assignment).**
   Research is done
   (`~/workspace/research_notes/playwright-puppeteer-boa-protocol-20261111-1246/report.md`;
   the `page.route()` correction stands — it does NOT exist in
   puppeteer-core 25.16.0). The research's conclusion stands: there is no
   "Playwright protocol server" inside Chromium — Playwright drives
   Chromium over CDP; Lightpanda/Moli/Obscura are Playwright-drivable
   because they implement CDP. The M71 work is therefore the CDP surface +
   launch/connect handshake Playwright's driver requires, using Chromium's
   and Lightpanda's CDP implementations as references — NOT a native
   implementation of Playwright's internal driver↔library protocol (the
   research graded that the worst option; M71 decides from evidence).

Also carried: the second-load +15.5 MiB RSS retention question (§2.2);
flat array (c) as a further follow-up (now marginal — the remaining values
accounting is 4.86 MB); persistent interning table and Vec-per-hash
collision slots (not needed — the per-pass table already captures the full
441-way sharing on a single pass, and a second navigation shares
identically, §2.2).

## §7 Parent verification (2026-11-11 ~22:05–22:25 WIB; own runs, idle VM, sequential, `--offline`)

### §7.1 Gates — all match the builder exactly

- **Builds:** debug + release exit 0.
- **Gate 0:** style lib **47/47** (43 + 4 new), resource **72**, net **28**, js **125**, bidi lib **64**, core **14**, devtools lib **5**, engine-api lib **7**, intercept **18** — every count identical to the builder's. Timing probe (parent runs): debug **210.0 ms**, release **23.9 ms** — the builder's 205–211 / 23.0–23.4 ms reproduce.
- **Gate 1 (builder) / Gate 2 (parent re-run verbatim):** both runs exit 0/0, title diff empty, full report diff empty, probe RSS **91,460 / 91,160 KiB (−0.33%)**. All nine headline counts match the builder's EXACTLY: styled 9,172, values_entries 660,384, distinct_styles 441, logical accounting 98,109,628, **stored accounting 4,855,935**, customs_entries 3,106, distinct_customs_maps 16, customs_entries_unshared 1,779,370. Second navigation: `second_stored=4,855,935 == first_stored`, `second_distinct=441 == first_distinct`, both runs. Server RSS (parent re-run of the M47 driver, AUDIT-OK): wikipedia-1 after-5s-idle **75,644 KiB** (builder 76,272 — within 0.8%); vs M69's 179,520 KiB the drop is **−103,876 KiB (≈101.4 MB)**. Wikipedia-2 after-5s-idle 92,744 KiB → retention **+17.1 MiB** (builder +15.5 MiB, M69 +19.4 MiB).
- **Gate 3 (parent): 23/23 PASS.**
- **Regressions (parent): 70/71 runner + 9/9 raw = 80/80 effective.** Only failure `playwright-wikipedia.mjs` — proven environmental the M59–M69 way: `page.goto: Timeout 10000ms exceeded` on the debug binary; the 30 s-timeout release copy (diff-verified to change ONLY the four `10_000` → `30_000` sites, incl. one comment) returns `{"ok":true,"ms":3338,"title":"Internet - Wikipedia"}`; copy deleted after.
- **Battery (parent, exit 0):** default **1205/0**, real-text **1225/0**, no-default **1205/0** (all M69 + 4 exactly), stub **45/0**, paint **38**, bidi **85**, devtools **106**; M11 style ✓ + geometry ✓; fuzz **2000/2000, 0 panics** (slowest 11,949 µs); true-no-default **70/47** (exit 101 expected) with the failure set normalized-diffed **identical 47/47** to M69.

### §7.2 Adjudications

1. **Deviation (h) — the debug +10% bound: ACCEPTED with the plan corrected.** The plan's bound did not name a profile, and the profile that ships is release, where the design is **~2× FASTER** (parent-measured 23.9 vs pre-change ~46.6 ms). The debug +71% (210 vs ~121 ms) is real but bounded and dev-only: the breakdown (identity 92 / equality 46 / sort 58 ms) shows no single component is pathological — it is unoptimized code doing real per-element work, and the equality check alone is ~30% of the debug baseline, so no correct implementation of the decided design could pass the debug bound. **The timing gate is a release-profile gate from M70 on; debug timing is reported, not gated.** The debug cost shows up in battery wall time (default phase ~145 s vs M69's faster phases) — recorded, not gated; counts are what the battery gates on, and they are exact. No new BiDi method — the count stays **38** (M70 adds no protocol surface).
2. **Deviation (g) — declaration-order sort: ACCEPTED.** Both orders are total orders over the same key set, and the hash is a deterministic function of the sorted list, so two styles collide iff their (property → value) maps are equal under EITHER order — the grouping is identical, only hash values change. Distinct reproduces at 441 live and 7 on the fixture. The M69 §7 precedent (debug-name vs discriminant sorts grouping-identical) already established this.
3. **Deviation (i) — customs dedup: CONFIRMED by code read.** The audit counts distinct customs maps by Rc pointer among the STORED styles (`audit.rs:512–513`); sharing collapses content-duplicate customs allocations because the identity includes full customs contents and equality-on-hit compares them. The M69 pins **8,344 / 43 are RETIRED for post-sharing accounting** — the meaningful invariants are `customs_entries_unshared` (1,779,370, unchanged ✓) and `distinct_styles` (441 ✓). Nuance: 16 is an UPPER bound on content-distinct customs maps (two of the 16 could still be content-duplicates with different values maps); the audit does not prove exact content-distinctness of customs. Bounded, immaterial.
4. **Deviation (f) — driver fix: ACCEPTED.** The M69 end-pattern never matched under `--nocapture` (the harness merges the test-name prefix with the test's first println) — a latent M69 driver bug, now fixed; the M69 numbers were unaffected (single test, range ran to EOF, trailing line dropped). The parent's re-run diffs empty, which is the empirical check.
5. **Arithmetic re-checked by parent, all ✓:** 441 × 10,424 = 4,596,984; + stored heap 112,199 + entries vec 146,752 = **4,855,935**; saving 98,109,628 − 4,855,935 = **93,253,693 B (≈88.9 MiB)**. Fixture: 7 × 10,424 + 1,792 + 192 = **74,952** ✓. Server RSS drop (parent): 179,520 − 75,644 = 103,876 KiB ≈ 101.4 MB; the ~12 MB above the accounting saving is consistent with the customs dedup plus allocator effects — stated, not decomposed.
6. **§6 handoff note CONFIRMED:** sparse (b)'s M69 "~90 MB" assumed an unshared baseline; post-(a) its marginal saving is bounded by the remaining 4.86 MB. It must NOT be quoted as (b)'s value. (b)'s case now rests on something else (e.g. faster `get()` on sparse maps — unmeasured).
7. **Second-load retention persists** (+17.1 MiB parent, +15.5 builder, M69 +19.4 MiB) — still open, still not a map leak (the maps are shared now; the retention is elsewhere: allocator arenas and/or image/font/history retention).

### §7.3 Code reads (parent)

`compute_map` (computed.rs:589–625) is exactly as planned: per-pass `interned: HashMap<u64, Rc<ComputedStyle>>`, equality-on-hit (`**stored == fresh`), collision → fresh unshared with the slot untouched. `style_identity` (computed.rs:571) sorts values by `PropertyId` declaration order and customs by name; `feed_value`/`feed_unit` moved verbatim. Stored accounting formula (audit.rs:598–612) matches plan §1.4. Probe asserts (m69_values_audit.rs:79–84, :100–118) match plan §1.6. `PropertyId` gained `PartialOrd, Ord` (properties.rs:5, one line, additive). No other production file touched. The eval's §1.5 re-check (only `Rc::make_mut` on a style is `set_style_length`, CoW-safe) stands — parent re-verified by grep.

### §7.4 Findings

1. The plan's timing bound was underspecified (no profile) — corrected to release-profile in §7.2(1). Future plans must name the profile for any timing bound.
2. The M69 customs pins (8,344/43) are retired for post-sharing accounting — see §7.2(3). Any future quote of "8,344 customs" must say "pre-sharing".
3. The debug compute cost is the one real price of this milestone (battery wall time grew); it buys a 2× release speedup and a ~101 MB server RSS drop. A good trade, stated plainly.

### §7.5 Verdict

**M70 DONE.** Stored values accounting 98,109,628 → 4,855,935 (≤10 MB gate ✓, saving 93,253,693 B ≈ 88.9 MiB); distinct styles 441 unchanged; server steady-state RSS 179,520 → 75,644 KiB; release compute ~2× faster; Gate 3 23/23; regressions 80/80 effective; battery 1205/1225/1205/45 exact (+4 deliberate); M11 ✓✓; fuzz 2000/2000.
