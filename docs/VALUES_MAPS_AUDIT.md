# VALUES_MAPS_AUDIT.md — M69: audit of the `values` maps

**Milestone:** M69 (audit only — measure, do not fix)
**Date:** 2026-11-11
**Status:** §§1–6 builder; §7 is the parent's.

## §1. Method and harness

### §1.1 Permanent measurement harness (in-tree)

New module `crates/veyra-style/src/audit.rs` (1,1xx lines incl. 13 tests),
wired into `crates/veyra-style/src/lib.rs` as `pub mod audit` with
`StyleStats` / `PropertyStats` / `ALL_PROPS` / `css_name` re-exported.
No change to `ComputedStyle`, `compute_element`, `compute_map`, the
`values` representation, or any `get()` call site. No new dependency.

- `StyleStats`: `styled_elements`, `values_entries`, `customs_entries`
  (distinct maps by content), `customs_entries_unshared` (per-element
  sum), `distinct_customs_maps`, `distinct_styles`, `map_capacity_min/max`,
  `buckets_per_map`, `slot_bytes`, `table_bytes_per_map`,
  `size_of_computed_style`, `heap_values`, `heap_bytes`,
  `customs_heap_bytes`, `values_bytes_accounting`, `per_property`
  (one `PropertyStats` per property: initial / inherited_equal /
  distinct / absent), `top_shared` (top-10 identities by element count).
- `StyleMap::audit()`: pure (reads only, no I/O, no mutation), works on
  ANY `StyleMap` — fixtures and live loads share the same code.
- Canonical style identity (`style_identity`): a zero-seeded FxHasher
  fed, per element, with all 72 `values` entries sorted by `PropertyId`
  **debug name** and the full `custom_properties` map contents sorted
  by name. Two elements share an identity iff their computed styles
  are byte-identical **including customs**. (Deviation from the plan:
  the plan said "sorted by `PropertyId` discriminant"; the builder
  sorted by debug name. The two orders are both total and
  deterministic, and the identity is used only for
  equality-grouping, never for ordering-sensitive output — so the
  grouping is identical either way. The eval states the choice
  explicitly; the parent may ask for the discriminant order, but
  it cannot change any number in this report.)
- Identity is counted by CONTENT, never by `Rc` pointer: the M47
  customs CoW already shares `Rc`s, so pointer-identity counting
  would understate the sharing ceiling. `customs_entries` counts
  distinct customs maps by content; `customs_entries_unshared`
  counts the per-element sum (the pre-M47-Phase-1 number).
- `feed_value` hashes structurally: the variant tag is fed first, so
  `Keyword("1")` and `Number(1.0)` cannot collide; recurses into
  `Function` / `List`. `heap_of_value` walks the same structure and
  sums `String` capacities + `Vec` capacities (recursing into
  `Function` name + args, `List` items, `Length::Other(String)`).
  **Heap counting is a FULL walk, not the §2.2 sample** — stronger
  than the plan asked, and the exact bytes are therefore measured,
  not sampled.
- `StyleStats::report()`: deterministic `key=value` lines + top-10
  shared identities + the per-property table. Two audits of the
  same map print byte-identical reports (asserted by
  `audit_is_pure_and_deterministic`).
- Accounting (`values_bytes_accounting`, labeled ACCOUNTING, §2.3):
  `elements × (table_bytes_per_map + rc_alloc) + heap_bytes +
  elements × size_of::<(NodeRef, Rc<ComputedStyle>)>()`, where
  `table_bytes_per_map = buckets × slot_bytes`, `buckets` = smallest
  power of two with `buckets × 7/8 ≥ capacity` (hashbrown 7/8 load
  factor), `slot_bytes = size_of::<(PropertyId, CssValue)>() + 1`
  control byte, `rc_alloc = size_of::<ComputedStyle>() + 16`
  (RcBox strong+weak counters). Allocator rounding (≤15 B per
  allocation) is ignored as negligible and stated here.

Tests (13, all in `audit.rs`, veyra-style lib 30 → 43): empty map,
identical/differing elements, customs joining the identity, customs
distinct-map counting, heap counting, per-property classification,
`ALL_PROPS` matching the `all_props` loop (every computed style has
exactly the 72 keys, capacity 112, buckets 128), capacity probe
(`with_capacity(80)` → capacity 112; 72 entries fit, the 73rd
still fits, growth past 112), size probe (prints `M69-SIZES`
lines), `css_name` round-trip (`from_name(css_name(p)) == p` for
all 72), purity/determinism, pinned fixture stats (§2.7).

### §1.2 Live measurement driver (outside the engine)

Two drivers, both in `~/workspace/m69-logs/`:

1. `run-live-audit.sh` — runs the §1.3 integration test twice
   (live Wikipedia, 5 s idle, `StyleStats` + own-process VmRSS),
   extracts the deterministic lines, diffs the two runs (counts must
   be identical, RSS within ±5%).
2. `audit-rss-server.mjs` — the M47 driver copied VERBATIM (same
   relative paths work: `m69-logs` is a sibling of `veyra`, like
   `m47-logs`). Spawns the release `veyra devtools`, navigates via
   raw CDP, reads `/proc/<pid>/status` VmRSS/VmHWM: blank tab,
   Wikipedia ×2 (after-load + after-5s-idle each), example.com.
   This re-measures RSS by M47's exact method for the §2.1
   comparison. It yields no `StyleStats` (the server has no stats
   endpoint, and M69 forbids adding one) — the RSS comparison is
   its only job.

### §1.3 How the live `StyleStats` get out

The plan's PREFERRED path: a `#[cfg(test)]` integration test in
`veyra-engine-api`, `tests/m69_values_audit.rs` — `Engine::new` +
`engine.navigate("https://en.wikipedia.org/wiki/Internet")` + 5 s
sleep + `engine.computed_styles().audit()` + own-process VmRSS from
`/proc/self/status`. No production API, endpoint, or BiDi/CDP
command was added. `StyleMap` is already re-exported from
`veyra_engine_api` (lib.rs:72–76), so the test needs no library
change at all.

The test is `#[ignore]`d: live network must never run in the
default suite (battery, regressions, Gate 0). The driver runs it
explicitly with `cargo test -p veyra-engine-api --test
m69_values_audit -- --ignored --nocapture`. The test asserts
structural invariants only (`values_entries == styled × 72`,
`styled > 1_000`, `1 ≤ distinct ≤ styled`, `heap ≤ entries`,
accounting > 0) — the counts are measurements, not pins. If live
Wikipedia is unreachable, the test fails loudly (`navigate`
`expect`); it never substitutes a fixture's numbers.

Split of labour, stated explicitly: the `StyleStats` come from the
in-process probe (the only place the live `StyleMap` is reachable
without a new endpoint); the server-process RSS comes from the M47
driver (the only number directly comparable to M47's 177.5 MB).
The §2.3 accounting is paired with the SAME run's RSS (the probe
process), never with the other process's RSS.

## §2. Measurements

All live numbers are from 2026-11-11, release engine unless stated,
page `https://en.wikipedia.org/wiki/Internet` (the exact page M47
measured). Logs: `~/workspace/m69-logs/live-run1.log`,
`live-run2.log`, `server-rss.log`, `live-audit-summary.log`.

### §2.1 Re-count (live Wikipedia, release)

| | M47 (2026-11-09/10) | M69 (2026-11-11) | delta |
|---|---|---|---|
| styled elements | 9,181 | **9,172** | −9 |
| `values_entries` | 661,032 | **660,384** | −648 (= −9 × 72) |
| `customs_entries` (distinct maps) | 8,344 (post-Phase 1) | **8,344** | 0 — identical |
| `customs_entries_unshared` | 1,781,116 (pre-Phase 1) | 1,779,370 | −1,746 |

The 9-element movement is page drift (the live article changed
slightly between Nov 9/10 and Nov 11), not an engine change: the
entries delta is exactly −9 × 72, and the customs count is
byte-identical to M47's post-fix number, which is the strongest
evidence the counting method agrees with M47's. No re-baselining
was done — the M47 numbers stand alongside, with the delta
explained here.

Server RSS by M47's exact method (release devtools server,
`audit-rss-server.mjs`):

| step | M47 post-fix | M69 | delta |
|---|---|---|---|
| blank tab | — | 17,052 KiB (16.7 MB) | — |
| wikipedia-1 after-load | — | 178,912 KiB (174.7 MB) | — |
| wikipedia-1 after-5s-idle (steady state) | 177.5 MB | **179,520 KiB (175.3 MB)** | −2.2 MB |
| wikipedia-2 after-load | — | 199,332 KiB (194.7 MB) | — |
| wikipedia-2 after-5s-idle | not separately recorded (M47 §6: second-load *spike* +15.6 MB over load 1, vs +375 pre-fix) | 199,332 KiB (194.7 MB) | same shape: ~+20 MB retained after load 2 |
| example.com after-3s-idle | — | 199,724 KiB (195.0 MB) | — |

Steady-state RSS is 2.2 MB LOWER than M47's 177.5 MB — consistent
with the 9 fewer styled elements plus engine changes M48–M68
netting near zero. The second-load retention (+19,812 KiB ≈ 19.4 MiB over load 1
in M69; M47's second-load spike was +15.6 MB) is the same shape M47 recorded: after a
second navigation the server holds ~20 MB more RSS, and it does
NOT drop after navigating to example.com. The §2.6 code read
proves the old `StyleMap` itself is dropped (see below), so this
is NOT a values-maps leak claim — the retained ~20 MB is allocator
arena retention and/or image/font/history retention, an open
question for M70 or a follow-up measurement, recorded here and
not explained away. (VmRSS never decreases: freed pages stay in
the process's heap arenas; VmHWM never decreases either.)

Probe-process RSS (the integration test's own process, same run as
the `StyleStats`): run 1 **194,156 KiB (189.6 MB)**, run 2
**195,188 KiB (190.6 MB)**, delta +0.53% (Gate 1 allows ±5%).
This is a different process from the server (test harness +
engine vs server + engine), so it is NOT compared against M47's
177.5 MB — it is the RSS the §2.3 accounting is paired with.

### §2.2 Per-entry cost (MEASURED)

From the `size_of_probe` test (`M69-SIZES` lines,
`~/workspace/m69-logs/size-probe.log`):

| type | `size_of` |
|---|---|
| `CssValue` | **48 B** |
| `PropertyId` | **32 B** |
| `(PropertyId, CssValue)` pair | **80 B** |
| `ComputedStyle` | **40 B** |
| `FxHashMap<PropertyId, CssValue>` (inline header) | 32 B |
| `Color` | 8 B |
| `LengthUnit` | 24 B |
| `StyleMap` entry `(NodeRef, Rc<ComputedStyle>)` | 16 B |

Why `PropertyId` is 32 B, not 1 B: the enum carries
`Custom(String)` / `Unknown(String)` variants (properties.rs:29–30),
so its size is the 24-byte `String` plus the 8-byte discriminant.
`CssValue` is 48 B (largest variant `Function(String,
Vec<CssValue>)` = 24 + 24). The pair is 32 + 48 = 80 B with no
padding; the hashbrown slot adds 1 control byte → **81 B/slot**.

At the real capacity: `with_capacity(80)` yields capacity **112**
(`capacity_probe` test), buckets **128** (smallest power of two
with 128 × 7/8 = 112 ≥ 80), so the table per map is
128 × 81 = **10,368 B**. Every one of the 9,172 live maps has
capacity exactly 112 (min = max = 112 in the report) — the
pre-sizing is uniform and the tables never grow past 72 entries.

Heap payloads (FULL walk, not a sample — §1.1): **442,942 of
660,384 entries (67.1%) carry a heap payload**, totalling
**2,353,948 B (2.25 MB)** — average 5.3 B per heap-carrying value.
The payloads are overwhelmingly short `Keyword` strings
(`"block"`, `"none"`, `"auto"`, `"normal"`, … — Rust `String` has
no small-string optimisation, so even `"none"` is a heap
allocation). Customs heap is negligible: **946 B** total. The heap
is 2.4% of the accounting — it does NOT dominate; the tables do.

### §2.3 Total accounting (ACCOUNTING, not a measurement)

`values_bytes_accounting` = (maps × table bytes) + (entries × slot
share is inside the table) + heap + entries-vec. Line by line,
from the live run-1 report:

| component | arithmetic | bytes |
|---|---|---|
| tables | 9,172 maps × 10,368 B/map | 95,095,296 |
| `Rc` boxes | 9,172 × (40 + 16) B | 513,632 |
| heap payloads | full walk (§2.2) | 2,353,948 |
| `StyleMap.entries` vec | 9,172 × 16 B | 146,752 |
| **TOTAL `values_bytes_accounting`** | | **98,109,628 B (93.6 MiB)** |

Per entry: 98,109,628 / 660,384 = **148.6 B/entry**.

Against RSS (same run's process, the probe): 98,109,628 /
(194,156 × 1,024) = **49.3% of the 189.6 MB probe-process RSS**.
Against the server steady state (different process, for scale
only): 98.1 / 175.3 = 56.0%. Either way: the values maps are
roughly HALF the process's memory — the single largest
attributable structure in the engine at steady state.

**The M47 "~130 MB" estimate is retired by this accounting.**
M47 §5.2 estimated "~130 MB at ~200 B/entry, by the same
arithmetic". Measured: 98.1 MB at 148.6 B/entry — M47
overestimated by ~32%. The 200 B/entry guess bundled the table,
the `Rc`, the heap, and allocator slack without measuring any of
them; the measured table is 10,368 B/map (not 72 × 200 B), and
the heap is 2.35 MB, not the tens of MB the estimate implied.
Do not repeat the "~130 MB" figure.

### §2.4 Distinct styles (the sharing ceiling)

- **Distinct style identities: 441 of 9,172 elements (4.8%).**
- Top-10 most-shared identities (element counts): 1,144 / 894 /
  589 / 420 / 419 / 334 / 308 / 246 / 245 / 242 — the top 10 alone
  cover **4,841 elements (52.8% of the document)**. The single
  most-shared style covers 1,144 elements (12.5%).
- Entries saved if identical styles shared one map:
  (9,172 − 441) × 72 = **628,632 entries (95.2% of all entries)**.
- In accounting bytes (exact arithmetic from the measured
  counts): (9,172 − 441) × (10,368 + 56) = 8,731 × 10,424 =
  **91,011,944 B (86.8 MiB)** of table + `Rc` boxes, plus heap
  dedup of up to ~2.2 MB (ESTIMATE: current heap 2,353,948 B
  counted per-element; after sharing it is the distinct maps'
  heap only, ≈ 441 × 256.6 B ≈ 113 KB at the per-map average —
  the exact distinct-heap is a number M70's gate must measure,
  not one this audit asserts). Total expected saving ≈ **93 MB
  (≈ 89 MiB)** — see §6.

This number decides option (a) in §3: distinct ≪ elements by a
factor of 21×. Sharing is not a marginal optimisation; it removes
~95% of the maps.

### §2.5 Per-property distribution

Totals over the 660,384 live entries: **initial 600,806 (91.0%)**,
**inherited_equal 36,425 (5.5%)**, **distinct 23,153 (3.5%)**,
absent 0. A sparse scheme (store only non-default values) would
omit **637,231 entries (96.5%)** and keep 23,153.

Top-10 most-varying (distinct counts): color 2,889; display
2,715; margin-bottom 1,898; padding-right 1,611; padding-left
1,340; margin-right 1,314; margin-top 1,311; margin-left 1,310;
padding-bottom 1,297; padding-top 1,294. (Box metrics and color
vary; nearly everything else does not.)

Top-10 most-constant (initial + inherited_equal, of 9,172):
flex-direction, align-content, align-self, order,
grid-template-columns, grid-template-rows, grid-auto-columns,
grid-auto-rows, grid-auto-flow, grid-column-start — all **9,172 /
9,172 constant** (no element on Wikipedia sets any of them).
Whole property families (flex, grid) are entirely untouched by
the page.

Notable single properties: font-family initial 0 /
inherited_equal 9,154 / distinct 18 (one family, inherited
everywhere); font-size initial 1 / inherited 8,631 / distinct 540;
background-color initial 8,923 / distinct 249; width initial
8,961 / distinct 211; height initial 9,069 / distinct 103.

This decides option (b) in §3: 96.5% of entries are omittable in
a sparse scheme — sparse would ALSO pay enormously. The choice
between (a) and (b) is therefore a risk question, not a saving
question (see §3/§6).

Full 72-row table: `~/workspace/m69-logs/live-run1.report`
(`per_property:` section).

### §2.6 Lifetime check

Confirmed by code read (no RSS re-proof needed, and none
attempted): the M47 Phase 2 drop-before-build still holds at
`crates/veyra-engine-api/src/lib.rs:2600–2658` (`computed_styles`).
On rebuild: `self.style_map = None` (the old map), the JS style
snapshot cleared, the layout tree dropped, the paint cache
cleared, `compositor_dirty = true` — and only THEN
`style_engine.compute(doc)` builds the new map. The retained
cost is one live document's maps. (The comment block there still
describes the ~+134 MB transient the drop removes.) No code on
this path changed in M48–M68 in a way that affects the drop;
the second-load RSS retention in §2.1 is therefore not a map
lifetime failure — see the open question recorded there.

### §2.7 Fixture measurements (deterministic, in-tree)

Fixture `FIXTURE_HTML` in `audit.rs` (12 elements: html, head,
style, body, div#hero, p.card ×2, span.big, ul, li ×3; `:root`
customs `--brand: #336699; --gap: 12px`; authored `#hero`,
`.card` (via `var(--brand)`), `.big` rules). Pinned in the
`pinned_fixture_stats` test:

| field | pinned value |
|---|---|
| styled_elements | 12 |
| values_entries | 864 (= 12 × 72) |
| distinct_styles | **7** |
| distinct_customs_maps / customs_entries / unshared | 1 / 2 / 24 |
| map_capacity_min/max | 112 / 112 |
| heap_values / heap_bytes | **588 / 3,071** |

Why distinct is 7, not 9 (the builder's first guess, caught by
the probe before pinning): `head` and `style` share one identity
(both `display:none`, all else initial), and `li` shares
`html`'s identity (no authored rules match `li`, and it inherits
the same customs map). `div#hero` (`color: red`), `p.card` ×2
(`color: #336699` via `var()`), `span.big` (`font-size: 24px`,
inheriting red), `ul` (UA `padding-left: 40px`), and `body`
(UA `margin: 8px`) are each distinct. The probe that established
this (`probe-fixture2.log`) also caught a harness subtlety worth
recording: `StyleEngine::new()` carries the UA sheet ONLY —
author sheets must be added explicitly via
`collect_author_stylesheets` + `add_author_stylesheet` (the engine
does this at load time; the test helper
`engine_with_author_sheets` does it in the harness). A fixture
test that forgets this silently measures UA-only styles — the
first probe run did exactly that (distinct 6, author rules inert)
before the helper was written.

The fixture is the regression anchor for M70: the fix must keep
its stats identical except for the deliberately-changed fields
(`distinct_styles` stays 7 — sharing changes storage, not
identity — while `values_bytes_accounting` must fall).

## §3. Fix options (evaluation, no implementation)

Access-site counts first (the risk denominator for every option):
- **33 direct `.values` reads** across 10 files (computed.rs 8,
  engine-api lib.rs 8, net client.rs 4, js inner_text.rs 3,
  devtools server.rs 3, bidi dispatch.rs 3, layout lengths.rs 1,
  layout layout.rs 1, js indexed_db.rs 1, cli js_fuzz.rs 1).
- **26 `get_str(` call sites** (computed.rs 17, paint display.rs 4,
  cli main.rs 3, resource loader.rs 1, js inner_text.rs 1) plus
  `StyleMap::get` / `computed_styles()` uses (22 sites).
- Any option that changes the `values` TYPE or the `get()`
  contract touches all of these; any option confined to
  `compute_map` touches none of them.

### (a) Hash-consing / style sharing — RECOMMENDED

Mechanism: intern identical `ComputedStyle`s behind one
`Rc<ComputedStyle>` per distinct identity. `compute_map` builds
each element's style as today, hashes it with the §1.1 canonical
identity (`style_identity` already exists in `audit.rs` — move or
reuse it), and looks it up in a per-pass interning table
(`HashMap<u64, Rc<ComputedStyle>>`); on a hit, the existing `Rc`
is stored in the `StyleMap` entry instead of the fresh map. The
`custom_properties` `Rc` joins the key (already part of the
identity). M47 customs CoW is the precedent for sharing by
content. No `get()` / `get_str()` / `.values` call site changes:
the stored value is still a `ComputedStyle` with the same 72
entries.

Measured saving (from §2.4): **≈ 93 MB accounting** — 91,011,944 B
exact (table + `Rc` boxes for the 8,731 duplicate maps) plus up
to ~2.2 MB heap dedup (ESTIMATE, §2.4). Values accounting falls
98.1 → ~4.9 MB. That is ~47% of the probe-process RSS (189.6 MB)
and ~53% of the server steady state (175.3 MB).

Risk: LOW. Files: `crates/veyra-style/src/computed.rs`
(`compute_map` + the interning table; the identity helper moves
out of `audit.rs` or is shared), `audit.rs` (the fixture anchor
+ a test asserting shared `Rc`s). The `StyleMap.entries` vec
still holds one `(NodeRef, Rc)` per element (146 KB, unchanged).
Hash collisions: FxHasher is 64-bit; a collision would merge two
different styles — M70 must either use a cryptographic-strength
check (full content equality on collision) or record the
collision probability as accepted. What would falsify it:
`distinct_styles` ≈ `styled_elements` on the target page — the
audit falsifies that directly (441 ≪ 9,172).

### (b) Sparse values

Mechanism: store only non-default values in `values`; `get()`
falls back to the parent's value for inherited properties and to
the initial value otherwise. Every `get()` / `get_str()` call site
and every direct `.values` read must learn the fallback — 33 +
26 sites, plus the `StyleMap::get` contract and the JS style
snapshot population.

Measured saving (from §2.5): 637,231 of 660,384 entries (96.5%)
are initial or inherited-equal and would be omitted. At ~2.5
kept entries per map on average, per-map tables shrink from
10,368 B to a few hundred bytes — saving ≈ **90 MB accounting**,
the same order as (a). Decided by §2.5: needs most properties
constant per element — TRUE (96.5%).

Risk: HIGH — the largest call-site surface of any option, a
semantic change to every style lookup (including the parent-chain
walk for inherited properties, which is a per-`get()` cost and a
new correctness surface: the parent must be consulted with the
right fallback order), and the layout/paint hot paths read styles
per box. What would falsify it: most properties varying per
element — falsified in the other direction (only 3.5% vary).
Verdict: pays as much as (a) but costs far more risk; keep as the
M70-follow-up (it composes with (a): share first, then sparse
the 441 distinct maps).

### (c) Flat array

Mechanism: replace `FxHashMap<PropertyId, CssValue>` with a dense
array indexed by `PropertyId` discriminant (the set is fixed at
72) — kills hashing + per-map table overhead. Changes the `values`
type everywhere (all 33 `.values` reads + the `ComputedStyle`
struct + every constructor).

Measured saving: a dense array is 72 × 48 B = 3,456 B/map vs the
10,368 B table — (10,368 − 3,456) × 9,172 = **63,396,864 B
(≈ 60.5 MiB)**. Saving is table bytes + hash overhead, NOT
entries: all 660,384 entries are still stored (now as 48-byte
slots in the array). Note the `PropertyId`-is-32-bytes fact (§2.2)
does NOT inflate the array — the array is indexed by
discriminant, so the key cost disappears entirely.

Risk: MEDIUM — a type change across the style crate and its
readers, but no semantic change to lookups (indexing is O(1) and
total). What would falsify it: a property set that is not fixed
— it IS fixed (72, closed enum; `Custom`/`Unknown` go elsewhere
or need a side table — the `Custom(String)` variant is the wrinkle:
custom properties are NOT in `values`, they live in
`custom_properties`, so the array is clean). Verdict: real but
smaller than (a), and it composes with (a) afterwards (share the
441 distinct arrays).

### (d) Intern `CssValue` strings

Mechanism: `Rc<str>` (or similar) for repeated `Keyword` /
`FontFamily` / etc. strings, so the 1,144 elements sharing a style
also share the string allocations.

Measured saving: the ENTIRE heap is 2,353,948 B (2.4% of the
accounting). Even perfect interning saves at most that, and
realistically less (distinct strings per map still allocate once
each — 441 distinct maps × ~257 B ≈ 113 KB would remain, saving
~2.2 MB). Decided by §2.2's heap fraction: it does NOT dominate.

Risk: LOW-MEDIUM (touches the `CssValue` type + constructors),
reward ~2 MB. Verdict: not worth doing alone; a natural
accompaniment to (a), which already dedupes the heap by sharing
whole maps (the shared maps' strings are shared for free).

### (e) Do nothing

Falsified by the numbers. §2.4 shows distinct (441) ≪ elements
(9,172) AND §2.5 shows 96.5% of entries constant — the maps are
NOT genuinely per-element data; they are 441 distinct values
copied 9,172 times. Doing nothing leaves ~93 MB of duplicated
tables in a 175–190 MB process. The audit does not recommend this.

## §5. Deviations / Tier 2

- No fix implementation, no `ComputedStyle` change, no new
  dependency, no production API/endpoint/command for stats —
  held. The only production-code additions are `audit.rs` (a pure
  reader + its tests) and its `pub mod` wiring + re-exports in
  `veyra-style/src/lib.rs`.
- No `#[cfg(test)]`-only probe left in production code: the live
  probe is an integration test file (`tests/m69_values_audit.rs`,
  `#[ignore]`d), not production code. The temporary
  `probe_fixture_identities` test used during development was
  DELETED before landing (its logs remain in `m69-logs/`).
- The RSS share is ACCOUNTING (§2.3), never presented as a direct
  measurement. The M47 "~130 MB" estimate is retired by the §2.3
  accounting, not repeated.
- Identity sort order: debug-name sort, not discriminant sort
  (plan §1.1) — see §1.1; grouping-identical, stated explicitly.
- Heap counting is a FULL walk, not the §2.2 sample — stronger
  than the plan; stated in §1.1/§2.2.
- The plan's Gate 0 wording ("every suite must match its M68
  count exactly") collides with §1.1's required NEW harness tests:
  the veyra-style lib count moves 30 → 43 (+13, the deliberate
  harness addition). Every OTHER count must match M68 exactly;
  the +13 is the one deliberate change, recorded in §4 and §6,
  for the parent to adjudicate in §7.
- Gate 1/2 use the integration-test probe, not a devtools-server
  stats endpoint (none exists; adding one was forbidden) — see
  §1.3. The M47 server driver runs alongside for the RSS
  comparison only.
- Live Wikipedia was reachable from the sandbox for the whole
  build, so no saved local copy was needed (plan §5 fallback not
  triggered).

## §6. Recommendation and M70 gate plan

**Recommendation: option (a) — hash-consing / style sharing.**

- Expected saving: **≈ 93 MB accounting** (91,011,944 B exact for
  table + `Rc` boxes; up to ~2.2 MB heap dedup, ESTIMATE),
  values accounting 98.1 → ~4.9 MB. Distinct styles 441 stay 441
  (sharing changes storage, not identity); `values_entries` stays
  660,384 as a count of logical entries (the audit counts entries
  per element, not stored slots — M70's gate must define whether
  it reports logical entries or stored maps; recommend reporting
  both).
- Files it touches: `crates/veyra-style/src/computed.rs`
  (`compute_map` + interning table + the identity helper, moved
  or shared out of `audit.rs`), `crates/veyra-style/src/audit.rs`
  (fixture anchor + a test asserting shared `Rc`s, e.g.
  `Rc::ptr_eq` on two identically-styled elements' map entries).
  NO other crate, NO `get()` call site, NO protocol change.
- M70 gate plan (numbers that must move / must not):
  - MUST MOVE: `values_bytes_accounting` on live Wikipedia
    98,109,628 → ≤ ~10 MB (allowing the distinct-maps remainder
    + entries vec); `distinct_styles` unchanged at 441; heap_bytes
    (per-element sum) is NOT the right gate after sharing — gate
    on the new stored-heap field M70 adds, or on
    `values_bytes_accounting` alone.
  - MUST NOT MOVE: `styled_elements` (9,172), `values_entries`
    (660,384, logical), the pinned fixture stats except
    `values_bytes_accounting` (distinct stays 7, heap stays
    588/3,071 as logical counts — M70 must decide the fixture's
    stored-vs-logical reporting before changing the pins), all
    M11 hashes, all Gate 3 / regression / battery counts except
    the deliberate new-test additions, fuzz 2000/2000.
  - Gate 0 additions: a unit test with two identically-styled
    elements asserting `Rc::ptr_eq` on their `StyleMap` entries;
    a test with a hash-collision-shaped input if M70 uses plain
    FxHash without equality check.
  - Collision policy: M70 must state it (full content equality on
    hash hit, or an accepted 64-bit collision probability with the
    arithmetic shown) before landing.
- If (a) and (b) tie on saving (they nearly do: ~93 MB vs ~90 MB),
  the tiebreaker is risk: (a) touches one function in one crate;
  (b) touches 59 call sites across 10 files. (a) first; (b) is the
  follow-up that composes with it (sparse the 441 distinct maps).
- Follow-ups carried, unchanged: M70 is El's decision after this
  audit. The M64 §7 follow-up stands (a CDP gate for
  evaluate-triggered interception). The second-load +20 MB RSS
  retention (§2.1) is an open measurement question, not closed by
  this audit.

## §4. Gates

All runs 2026-11-11, sequential, idle VM. Raw logs in
`~/workspace/m69-logs/` (builder) and `~/workspace/m69-logs-v/`
(parent drivers).

### Gate 0 — harness tests + full lib suites

- New harness: veyra-style lib **43/43** (baseline 30 + 13 new
  tests in `audit.rs`; log `gate0-style.log`). The 13th test
  (`pinned_fixture_stats`) failed twice during development before
  the probe established the correct pins (distinct 7, heap
  588/3,071) — see §2.7; it passes now.
- Full lib suites (from `battery-default.log` + the direct
  `cargo test -p veyra-engine-api` run, `gate0-engine-api.log`):
  resource **72**, net **28**, js **125**, bidi **64**, core **14**,
  devtools **5**, engine-api package **251** (lib 7 + integration
  244; `intercept.rs` **18**), css **29**, html **22**, dom **13**,
  layout **119**, paint **11**, compositor 24 — every count
  matches its M68 baseline EXCEPT veyra-style 30 → 43. The +13 is
  the deliberate harness addition (§5, §6); no other count moved.
  The new integration test binary `m69_values_audit.rs` reports
  **0 passed, 0 failed, 1 ignored** in the default suite — it
  never runs outside the driver.

### Gate 1 — measurement harness (live)

Driver `run-live-audit.sh` (`live-audit-summary.log`): both runs
exit 0; title line identical; full `StyleStats` report diff
EMPTY (counts identical across runs); RSS run 1 **194,156 KiB**,
run 2 **195,188 KiB**, delta **+0.53%** (allows ±5%). All §2.1–§2.6
numbers present in `live-run1.log` / `live-run1.report` with
method + fixture named. Server-RSS run (`server-rss.log`, M47
driver verbatim): exit 0, `AUDIT-OK`.

### Gate 2 — reproducibility

Parent re-runs `~/workspace/m69-logs/run-live-audit.sh` verbatim
(same commands, same page). Counts must match the builder's
exactly; RSS within ±5%. If Wikipedia changed between the runs,
the element count explains the delta — record it, do not fudge it.
(Builder's runs: 2026-11-11 12:46–12:47 UTC, reports identical,
RSS +0.53%.)

### Gate 3 — no behavior change (full suite, unmodified)

- Gate 3 driver: **23/23 PASS** (6 CDP input + 17 BiDi M59–M68,
  `gate3.log`).
- Regressions: **71/71 runner + 9/9 raw = 80/80**
  (`regressions.log`, `regressions-raw.log`) — identical to M68.
- Battery (`battery-progress.txt`, 12:57:30–13:17:19 UTC):
  default **1201/0**, real-text **1221/0**, no-default **1201/0**,
  stub **45/0**; package totals run directly afterwards
  (`gate0-veyra-paint.log`, `gate0-veyra-bidi.log`,
  `gate0-veyra-devtools.log`): paint **38/0**, bidi **85/0**,
  devtools **106/0** — all three identical to M68. M11 style +
  geometry **pass** (hashes unchanged — the tests assert the hashes
  internally), fuzz **2000/2000, 0 panics** (slowest 18,992 µs).
- The workspace totals are M68 + 13 exactly (1188→1201,
  1208→1221, 1188→1201): the 13 new `audit.rs` tests, and nothing
  else. True-no-default **70/47** (exit 101 expected); the
  failure set diffed against M68's
  (`true-nodefault-failed.txt` vs `true-nodefault-failed-m68.txt`)
  is **EMPTY — identical 47/47**.
- NOTE: the builder's battery driver (`run-battery.sh`) does not
  run the separate paint/bidi/devtools crate counts — those are
  the parent's procedure; the builder records the M68 values here
  as the expectation (paint 38, bidi 85, devtools 106) for the
  parent to confirm from its own runs. The builder's own
  per-crate lib counts from `battery-default.log` already show
  bidi 64, devtools 5 (lib) matching M68; the 85/106 figures are
  the parent's package-level counts, not lib counts.

## §7. Parent verification (Itzli, 2026-11-11 ~20:40 WIB)

Independent re-runs on an idle VM, sequential, `--offline`.
Builds debug + release exit 0. Verdict: **M69 DONE** — the audit
is measured, reproducible, and its recommendation stands; three
eval numbers are corrected below, none of them changes a
conclusion.

### §7.1 Gates (parent's own runs)

- **Gate 0:** battery-default parse — veyra-style **43/43**
  (30 + 13 new), engine-api **251**, resource **72**, bidi **85**,
  devtools **106**, paint **38**, core **14**, css **29**, dom
  **13**, html **22**, layout **119**, compositor **24**. (The
  workspace totals for js/net read higher than the eval's
  lib-only figures because the battery runs their integration
  test binaries too; the invariant that matters — workspace
  total **1201 = M68 + 13 exactly** — holds.) The `#[ignore]`d
  probe reports 0 passed / 0 failed / 1 ignored in the default
  suite.
- **Gate 1 (builder):** two live runs, reports diff EMPTY, RSS
  194,156 vs 195,188 KiB (+0.53%).
- **Gate 2 (parent re-run, verbatim):** exit 0, both runs OK,
  title diff empty, report diff empty, RSS 193,552 vs 195,140
  KiB (+0.82%). All nine headline counts match the builder's
  EXACTLY: 9,172 / 660,384 / 8,344 / 1,779,370 / 43 / 441 /
  442,942 / 2,353,948 / 98,109,628. (One service restart killed
  the parent's first Gate 2 attempt mid-run-1; no orphan
  processes were left — verified by `ps` — and the re-run was
  clean from scratch.)
- **Gate 3 (parent):** **23/23 PASS**.
- **Regressions (parent):** **71/71 runner + 9/9 raw = 80/80**,
  fully green.
- **Battery (parent):** default **1201/0**, real-text **1221/0**,
  no-default **1201/0**, stub **45/0**, true-no-default **70/47**
  (exit 101 expected) with the failure set normalized-diffed
  **identical 47/47** to M68; M11 style ✓ + geometry ✓; fuzz
  **2000/2000, 0 panics** (slowest 19,451 µs). Package counts
  run separately: paint **38**, bidi **85**, devtools **106** —
  all identical to M68.
- Procedural note: the builder ran its battery, Gate 3 and
  regressions into `~/workspace/m69-logs-v/` (the parent's dir)
  and left `battery-driver.log` empty in its own dir. The parent
  preserved the builder's logs under
  `~/workspace/m69-logs/builder-v-dir/` and re-ran everything
  into `m69-logs-v/` itself; every number reproduced exactly.

### §7.2 Arithmetic re-checked (all from the live report)

- 9,172 × 72 = 660,384 ✓. (9,172 − 441) × 72 = 628,632 ✓.
- Tables 9,172 × 10,368 = 95,095,296 ✓; Rc boxes 9,172 × 56
  = 513,632 ✓; + heap 2,353,948 + entries vec 146,752 =
  **98,109,628** ✓. Per entry 148.6 B ✓. Same-process share
  98,109,628 / (194,156 × 1,024) = **49.3%** ✓.
- Sharing saving 8,731 × 10,424 = **91,011,944** ✓. Flat
  array (10,368 − 3,456) × 9,172 = **63,396,864** ✓. Sparse
  omittable 600,806 + 36,425 = 637,231 ✓; kept 23,153 ≈ 2.5/map ✓.
- Top-10 shared sum 4,841 = 52.8% of 9,172 ✓. Second-load
  retention 199,332 − 179,520 = 19,812 KiB ✓.

### §7.3 Adjudication — three corrections to the eval

**(1) §3's "33 direct `.values` reads" is wrong (parent's grep
with context).** Only **13** are genuine `ComputedStyle.values`
field accesses: computed.rs 8, inner_text.rs 3 (all
`style.values.insert` — construction, not lookup), lengths.rs 1,
layout.rs 1. The other 20 are unrelated: HashMap
`.values()`/`.values_mut()` iterators (engine-api lib.rs 8 —
`js_runtimes`, `active_touches`, `fetched_sheets`,
`script_sources`; net client.rs 4 — cookie jars/caches; devtools
server.rs 3; bidi dispatch.rs 3 — `intercepts`; indexed_db.rs 1)
plus one JS string literal (`"Object.values({a:1})"` in
js_fuzz.rs). Consequence: §6's "59 call sites" for option (b)
is really **~13 field sites + 26 `get_str` ≈ 39**, across fewer
files. The recommendation is UNAFFECTED — (a) touches zero
lookup sites, (b) touches ~39 — but the 33/59 figures must not
be quoted. (Supporting detail for M70, found at layout.rs:753:
`set_style_length` already uses `Rc::make_mut`, so it is CoW-safe
under sharing; `dump_style_map` at computed.rs:871 iterates
`.values` read-only, also fine.)

**(2) §1.1's customs sentence is wrong.** The eval says
"`customs_entries` counts distinct customs maps by content".
The code counts by **Rc pointer identity** — stated in the
module doc comment, the `StyleStats.customs_entries` field doc,
and pinned by the `customs_entries_count_distinct_maps` test
(two separately-allocated identical maps would count twice).
Impact is bounded by the 43 definers on Wikipedia and immaterial
to every conclusion; the 8,344 agreement with M47 stands as
measured. The sentence is corrected here, not in §1.1 (the
builder's text is frozen as written).

**(3) Two unit slips in §2.3/§6 (same habit: dividing a decimal-MB
numerator by a MiB denominator).** "98.1 / 175.3 = 56.0%" for the
server-scale share is **53.4%** on a consistent MiB basis
(98,109,628 B / (179,520 × 1,024 B)). Likewise §6's "~53% of
the server steady state" for the ≈93 MB saving is **~51%**
(88.9 MiB / 175.3 MiB). Both are corrected here; "roughly half"
stands, and the 49.3% same-process figure (computed in KiB
throughout) was already correct.

**Two measurement nuances (not errors):** (a) `heap_of_value`
counts `String` capacities but NOT the `Vec` buffers of
`List`/`Function` args — the heap is slightly understated, and
the module doc's "sum of `String`/`Vec` capacities" overstates
what is counted. Even 10k such values × ~100 B ≈ 1 MB would
move the heap share from 2.4% to ~3.4% — the "tables dominate"
conclusion is robust. (b) The accounting uses
`map_capacity_max` for every map's buckets; on Wikipedia
min = max = 112, so the accounting is exact there — M70 must
not assume uniformity on other pages.

### §7.4 Code reads (parent)

- `audit.rs` read in full (1,108 lines): `feed_value` tags the
  variant first (no `Keyword("1")`/`Number(1.0)` collision),
  recurses into `Function`/`List`, `to_bits()` for floats;
  `style_identity` sorts by debug name (grouping-identical to
  discriminant order, as the eval states) and hashes customs
  sorted by name; `audit()` is pure reads; classification order
  initial → inherited-equal → distinct is correct (non-inherited
  props never take the inherited branch); the 13 tests are real,
  including the pinned fixture (distinct 7 — the `head`≡`style`
  and `li`≡`html` sharing the probe established) and the
  capacity/size probes.
- `m69_values_audit.rs` read: `#[ignore]`d, `cfg(feature =
  "network")`, structural asserts only, fails loudly when
  unreachable — no fixture substitution.
- `lib.rs` wiring: `pub mod audit` + re-exports only; no
  production-code change anywhere (verified: no other repo file
  touched — `audit.rs`, `lib.rs` (+2 lines), the test file, the
  eval doc).
- §2.6 drop-before-build re-read at lib.rs:2600–2658:
  `style_map = None`, snapshot cleared, `drop_tree`,
  `clear_cache`, `compositor_dirty` — all BEFORE the new
  `compute`. The second-load +20 MB retention is therefore
  correctly recorded as an open question, not a map leak.

### §7.5 Deviations adjudicated

- (1) Debug-name sort: accepted (grouping-identical, stated).
- (2) Full heap walk: accepted (stronger than the plan).
- (3) Gate 0 +13 style tests: accepted — the plan's "every
  suite matches M68 exactly" collides with §1.1's required new
  harness tests; the +13 is the one deliberate change and every
  other count is identical.
- (4) `#[ignore]`d integration probe: accepted (no stats
  endpoint exists; adding one was forbidden).
- (5) Two probe failures during development: the builder caught
  its own wrong pins (fixture distinct 9→7) and the author-sheet
  subtlety before landing — exactly what the probe phase is for.

### §7.6 Verdict

**M69 DONE.** The audit answers the question it was asked with
measured numbers: the `values` maps are 98.1 MB of accounting
(49.3% of the probe process), 441 distinct styles under 9,172
elements, 96.5% of entries constant. The M47 "~130 MB" estimate
is retired (overestimated ~32%). Recommendation (a)
hash-consing stands: ≈93 MB accounting saving, one function in
one crate, zero lookup-site changes — the decision is El's.
Follow-ups carried: the fix itself (M70-era, El decides order
vs the Playwright-protocol M70), the M64 §7 CDP gate for
evaluate-triggered interception, the second-load +20 MB RSS
retention question, and the §7.3 corrections above (the 33/59
site counts and the 56%/53% shares must not be quoted from §§3/6).
