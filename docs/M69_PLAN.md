# M69 Plan — Audit the `values` maps (661,032 entries)

## §0. Audit (parent-verified, 2026-11-11)

### §0.1 What the `values` maps are

- `ComputedStyle.values: FxHashMap<PropertyId, CssValue>` —
  `crates/veyra-style/src/computed.rs:25`. One map per styled
  element, built fresh in `compute_element` (computed.rs:321) by
  the `all_props` loop (computed.rs:381–414): **all ~72 known
  properties are inserted for every element** — winners first,
  then inherited/initial fill. The map is pre-sized with
  `fx_map_with_capacity(80)` (computed.rs:374; `fxhash.rs:105` —
  std `HashMap` + FxHasher, `with_capacity_and_hasher`).
- `compute_map` (computed.rs:462) walks the document pre-order
  and does `Rc::new(compute_element(...))` per element — **every
  element gets its own distinct `ComputedStyle`**. Only
  `custom_properties` is shared (M47 Phase 1 CoW via `Rc`); the
  `values` map is never shared.
- `StyleMap.entries: Vec<(NodeRef, Rc<ComputedStyle>)>`
  (computed.rs:60) — one `Rc` per element, each pointing to a
  distinct map.
- `CssValue` (`crates/veyra-css/src/value.rs:85`) is an enum:
  `Keyword(String)`, `Number(f64)`, `Length(f64, LengthUnit)`,
  `Percentage(f64)`, `Color(Color)`, `Url(String)`, `Str(String)`,
  `Function(String, Vec<CssValue>)`, `List(Vec<CssValue>)`,
  `Var(String)`, `Initial`, `Inherit`, `Unset`. Several variants
  carry heap `String`/`Vec` payloads — the per-entry cost is
  the hashbrown slot PLUS those heap allocations.
- `PropertyId` (`crates/veyra-style/src/properties.rs:6`) is a
  fixed enum (Display, Color, … ~72+ variants, incl. the M3
  layout and M9 grid sets). The property set is closed — a dense
  index exists implicitly.

### §0.2 The M47 numbers (the claim being audited)

From `docs/MEMORY_PROGRAM_EVALUATION.md` §5.2/§6 and
`docs/M47_PLAN.md` §0.3 (Wikipedia load 1, live, Nov 2026):

- **nodes=17,862, snap=9,181 styled elements,
  values_entries=661,032** (= 9,181 × 72), customs_entries=
  1,781,116 (fixed by M47 Phase 1: 1,781,116 → 8,344).
- Steady-state Wikipedia RSS after M47: **420.7 → 177.5 MB**.
- The values-maps cost was an **ESTIMATE, not a measurement**:
  "~130 MB at ~200 B/entry, by the same arithmetic" (§5.2).
  M47 §6: "Sharing/interning it would be a much harder change
  than customs CoW (values differ per element by construction —
  only genuinely equal maps could share), so it needs its own
  audit + El's pick before anyone touches it. Do not fold it
  into Phase 2/3/4 silently."
- **The M47 count came from a temporary `[m47-audit]`
  diagnostic in `Engine::load_html`, REMOVED after (grep 0
  verified).** There is NO permanent counting harness today.
  M69 builds one — permanently, in-tree — so the numbers are
  reproducible and the fix milestone (M70) can gate on them.

### §0.3 What is NOT in scope (hard boundaries)

- **NO engine behavior change in M69.** No change to
  `ComputedStyle`, `compute_element`, `compute_map`, the
  `values` representation, or any `get()` call site. No new
  dependency. The audit measures; it does not fix.
- The audit's output is a **decision proposal with measured
  numbers**, not a fix. El decides the fix (M70) from it.
- Do NOT touch `MEMORY.md`, `GOAL.md`, `ROADMAP.md`,
  `COMPATIBILITY.md`, `ENGINE_DECISIONS.md`, `ARCHITECTURE.md`
  (parent wrap-up only). Do NOT modify frozen gate scripts or
  regression runner scripts — new scripts only.
- Never fake a measurement: an estimate must be labeled
  ESTIMATE with its arithmetic shown; a measurement must name
  its method, fixture, and run. If a number cannot be measured,
  say so — do not present arithmetic as a measurement.

## §1. Design — what the audit builds

### §1.1 Permanent measurement harness (in-tree)

New module `crates/veyra-style/src/audit.rs` (or the smallest
fitting home — justify the placement in the eval):

- `StyleStats` struct: `styled_elements`, `values_entries`,
  `customs_entries`, `distinct_styles`, `values_bytes_accounting`
  (see §2.3), `heap_values` (count of `CssValue`s holding heap
  payloads), per-property distribution (see §2.4).
- A `StyleMap::audit()` (or equivalent) that walks a finished
  `StyleMap` and returns `StyleStats` — pure, no I/O, no
  mutation. It must work on ANY `StyleMap` (fixtures + live
  loads), so the same code measures both.
- Canonical style identity: a deterministic hash of a style's
  full contents — all 72 `values` entries (sorted by
  `PropertyId` discriminant) + the `custom_properties` map
  contents (sorted by name). Two elements share an identity
  iff their computed styles are byte-identical. (The M47
  customs CoW already shares the `Rc` — the audit must count
  DISTINCT MAPS by content, not by `Rc` pointer identity, or
  the sharing ceiling is understated. State the rule in the
  eval.)
- Unit tests for the harness: hand-built `StyleMap`s with
  known contents (empty map, one element, two identical
  elements → `distinct_styles == 1`, two differing elements →
  `2`, an element with heap values counted correctly).

### §1.2 Live measurement driver (outside the engine)

A script (node or shell, in `~/workspace/m69-logs/`) that:

- Spawns the release `veyra devtools` (or the CLI path M47
  used — `~/workspace/m47-logs/audit-rss-server.mjs` is the
  reference driver; read it first, reuse its RSS-reading
  method: `/proc/<pid>/status` VmRSS), navigates to
  `https://en.wikipedia.org/wiki/Internet` via raw CDP,
  waits for load + 5 s idle, reads VmRSS, and reports the
  `StyleStats` for the loaded document (via a test-only
  engine entry point or a `#[cfg(test)]` probe — see §1.3).
- Records the run in a log file with timestamps, so the
  parent can re-run it verbatim.

### §1.3 How the live `StyleStats` get out (pick one, justify)

The engine has no stats endpoint. The builder picks the
least-invasive mechanism that yields the real numbers:

- Preferred: a `#[cfg(test)]` integration test in
  `veyra-engine-api` that loads a local Wikipedia-sized
  fixture (or the live page, if the test harness allows
  network — check what M47's `m47_audit.rs` probe did; it
  was deleted, but its method is described in
  `M47_PLAN.md` §0.4) and calls the `StyleMap::audit()`
  directly on the engine's live `StyleMap`.
- If a test cannot reach the live `StyleMap`, add the
  smallest possible `#[cfg(feature = "devtools")]` or
  debug-only accessor — and say so in the eval, with the
  exact lines. Do NOT add a production API, endpoint, or
  BiDi/CDP command for the audit.

### §1.4 The audit report (eval doc §§1–6)

`docs/VALUES_MAPS_AUDIT.md` carries: the method, every
measurement with its fixture + run, the accounting arithmetic
(labeled), the fix-option evaluation (§3), and the
recommendation. §7 is the parent's.

## §2. Measurements (all required; each names method + fixture)

### §2.1 Re-count (live Wikipedia, release)

- Styled elements, `values_entries`, `customs_entries` on
  `https://en.wikipedia.org/wiki/Internet` (same page M47
  measured), release binary, after load + 5 s idle.
- Report alongside the M47 numbers (9,181 / 661,032 /
  1,781,116 → 8,344) and explain ANY movement (page edits,
  engine changes M48–M68, counting-method differences).
  If the page changed, note the date and the visible cause
  (e.g. element count moved) — do not silently re-baseline.

### §2.2 Per-entry cost (measured, not assumed)

- `size_of::<CssValue>()`, `size_of::<PropertyId>()`,
  and the hashbrown slot size for
  `FxHashMap<PropertyId, CssValue>` at the real capacity
  (measure the allocated table bytes for a capacity-80 map —
  e.g. via a probe that builds one map and reads its
  allocation, or `capacity() × slot size` with the slot size
  derived from `size_of::<(PropertyId, CssValue)>()` + the
  control byte; state which).
- Heap payloads: from the live `StyleMap`, count how many of
  the 661k entries hold a heap-allocating `CssValue`
  (`Keyword`/`Url`/`Str`/`Function`/`List`/`Var` with a
  `String`/`Vec`) vs inline (`Number`/`Length`/`Percentage`/
  `Color`/`Initial`/`Inherit`/`Unset`), and sample the heap
  bytes (sum of `String` capacities + `Vec` capacities for a
  counted sample — state the sample size; do not claim a full
  heap walk you did not do).

### §2.3 Total accounting (labeled ACCOUNTING)

- `values_bytes_accounting` = (maps × table bytes) +
  (entries × `size_of::<CssValue>()` slot share) + (heap
  payloads from §2.2). Show the arithmetic line by line.
  Compare with the steady-state RSS (177.5 MB post-M47,
  re-measured in §2.1's run) and state the values-maps share
  as a fraction — labeled as accounting against RSS, not as
  "RSS proves X".

### §2.4 Distinct styles (the sharing ceiling)

- Count DISTINCT style identities (§1.1) over the live
  Wikipedia `StyleMap`. Report: distinct count, the top-10
  most-shared identities with their element counts, and the
  entries saved if identical styles shared one map
  (`(elements − distinct) × 72`).
- This number decides option (a) in §3. If distinct ≈
  elements, sharing saves ~nothing and the audit must say so.

### §2.5 Per-property distribution

- For each of the 72 properties: how many elements carry
  the initial value, an inherited value equal to the parent's,
  vs a distinct authored/winning value. Report the top-10
  most-varying and top-10 most-constant properties.
- This decides between sharing (many identical whole maps)
  and sparse storage (few varying properties per element).

### §2.6 Lifetime check

- Confirm the M47 Phase 2 behavior still holds: after a
  second navigation, the old `StyleMap` is dropped before
  the new one builds (read the code at the `computed_styles`
  call site; do not re-prove it with RSS unless the code
  read is inconclusive). State whether the retained cost is
  one live document's maps.

### §2.7 Fixture measurements (deterministic, in-tree)

- A small in-tree HTML fixture (hand-written, < 50 elements,
  mixed: inherited values, authored values, custom
  properties, nested depth) with PINNED expected
  `StyleStats` asserted in a unit test (elements, entries,
  distinct count, heap count). The fixture is the
  regression anchor for M70: the fix must keep its stats
  identical except for the deliberately-changed fields.

## §3. Fix options to evaluate (no implementation in M69)

For EACH option, the eval must state: the mechanism in one
paragraph, the measured saving it would give (from §2.4/§2.5
numbers, not from hope), the implementation risk (which files
+ call sites it touches — count the true
`ComputedStyle.values` access sites first), and what would
falsify it.

- **(a) Hash-consing / style sharing.** Dedupe identical
  `values` maps behind one `Rc<ComputedStyle>` per distinct
  identity (an interning table per `compute_map` pass, keyed
  by the §1.1 canonical hash; the `custom_properties` Rc
  joins the key). The M47 customs CoW is the precedent.
  Decided by §2.4: needs distinct ≪ elements.
- **(b) Sparse values.** Store only non-default values in
  `values`; `get()` falls back to parent (inherited) or
  initial. Touches every `get()`/`get_str()` call site and
  every direct `values` read — count them first.
  Decided by §2.5: needs most properties constant per element.
- **(c) Flat array.** Replace the FxHashMap with a dense
  array indexed by `PropertyId` discriminant (the property
  set is fixed at 72) — kills hashing + per-map table
  overhead. Changes the `values` type everywhere; count the
  sites. Saving = table bytes + hash overhead, NOT entries.
- **(d) Intern `CssValue` strings.** `Rc<str>` (or similar)
  for repeated `Keyword`/`FontFamily`/etc. strings.
  Decided by §2.2's heap fraction: only pays if heap
  payloads dominate.
- **(e) Do nothing.** If §2.4 shows distinct ≈ elements AND
  §2.5 shows most properties varying, the maps are genuinely
  per-element data and no sharing/sparse scheme pays. The
  audit must be willing to recommend this, with the numbers.

### Recommendation

End §6 with ONE recommended option (or (e)), the expected
saving in entries + accounting bytes, the files it touches,
and the gate plan M70 would use (which numbers must move,
which must not). If two options tie, say so and name the
tiebreaker measurement M70 should take first.

## §4. Gates

### Gate 0 — unit tests (Rust)

- New harness tests (§1.1): canonical identity
  (identical → same, differing → different, customs in the
  key), counting (elements/entries/distinct/heap), the
  pinned fixture stats (§2.7).
- Full lib suites green (no engine change — every suite must
  match its M68 count exactly; any movement is a finding,
  not noise): resource 72, net 28, js 125, bidi 64, core 14,
  devtools 5, engine-api 251, intercept 18, style/js/css
  libs at their M68 baselines (record the baseline counts
  in the eval; if a count moved, explain why before
  proceeding).

### Gate 1 — measurement harness (live)

- The §1.2 driver runs end-to-end on the release binary:
  Wikipedia loads, VmRSS read, `StyleStats` reported.
  All §2.1–§2.6 numbers present in the log with method +
  fixture named. Two runs: the counts (§2.1/§2.4/§2.5) must
  be IDENTICAL across runs; RSS within ±5% (state both
  runs' numbers).

### Gate 2 — reproducibility (parent re-runs the driver)

- The parent re-runs the §1.2 driver verbatim from the log
  (same commands, same page). Counts must match the
  builder's exactly; RSS within ±5%. If Wikipedia changed
  between the runs, the element count explains the delta —
  record it, do not fudge it.

### Gate 3 — no behavior change (full suite, unmodified)

- The M59–M68 BiDi scripts + CDP input scripts + M66 form
  script, unmodified: all PASS.
- Full regressions + full battery (parent procedure): **the
  numbers must be IDENTICAL to M68** — battery 1188/1208/
  1188/45, paint 38, bidi 85, devtools 106, true-no-default
  70/47 (failure set identical 47/47), M11 ✓✓, fuzz
  2000/2000, regressions 71/71 + 9/9 = 80/80. **Any movement
  in ANY count is a regression in an audit milestone** — the
  audit changes nothing, so nothing may move. (The only
  accepted variance: the known wikipedia 10 s goto flake,
  proven environmental the same way as M59–M68.)

## §5. Deviations / Tier 2 (what the audit does NOT do)

- No fix implementation, no `ComputedStyle` change, no new
  dependency, no production API/endpoint/command for stats.
- No `#[cfg(test)]`-only probe left in production code
  without the eval naming its exact lines (and the parent
  verifies the grep).
- The RSS share is ACCOUNTING (§2.3), never presented as a
  direct measurement. The M47 "~130 MB" estimate is retired
  by the §2.3 accounting, not repeated.
- If live Wikipedia is unreachable from the sandbox during
  the build, the builder measures against a saved local
  copy of the page (state that explicitly, with the fetch
  date + byte size) and the parent re-measures live. Never
  substitute a small fixture's numbers for the live page's.

## §6. Follow-ups (carried, unchanged)

- M70 (the fix) is El's decision after this audit — the
  audit's recommendation is input, not a commitment.
- The M64 §7 follow-up stands: a CDP gate for
  evaluate-triggered interception (no CDP gate exercises it
  yet).
- Values-maps audit follow-ups from earlier milestones stay
  open until M70: none are closed by measuring alone.
