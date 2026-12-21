# M70 PLAN — hash-consing / style sharing (fix option (a) from the M69 audit)

**Milestone:** M70 (El picked "Fix (a) hash-consing dulu" 2026-11-11 21:01 WIB, over M70-Playwright-first; the Playwright-protocol implementation El assigned 2026-11-11 19:43 becomes M71.)
**Scope:** implement the M69 audit's recommendation (a) — intern identical `ComputedStyle`s behind one `Rc` per distinct identity. **No protocol change, no engine API change, no `get()`/`get_str()`/`.values` call-site change.**
**Eval doc:** `docs/STYLE_SHARING_EVALUATION.md`, §§1–6 builder, §7 parent.
**Headline (to prove):** live Wikipedia `values_bytes_accounting` (stored) 98,109,628 → ≤ ~10 MB (expect ~4.9 MB); server steady-state RSS 175.3 MB → substantially lower (reported, not pinned); `distinct_styles` stays 441; `page.click()`/everything else still green.

## §0. Baseline numbers (M69, parent-verified — the numbers that must (not) move)

- Live Wikipedia (release, 2026-11-11): styled **9,172**, `values_entries` **660,384** (logical), `customs_entries` **8,344**, `distinct_customs_maps` **43**, `distinct_styles` **441**, `values_bytes_accounting` **98,109,628** (logical/per-element), `heap_values` **442,942**, `heap_bytes` **2,353,948**, probe RSS **193,552 / 195,140 KiB** (parent re-run), server steady-state **179,520 KiB (175.3 MB)** (M47 driver).
- Fixture (pinned in `audit.rs`): 12 elements, distinct **7**, heap **588 / 3,071 B**, capacity 112/112.
- Battery: default **1201**, real-text **1221**, no-default **1201**, stub **45**, paint **38**, bidi **85**, devtools **106**, true-no-default **70/47** (identical 47/47 to M68), M11 ✓✓, fuzz **2000/2000, 0 panics**.
- Gate 3: **23/23**. Regressions: **71/71 + 9/9 = 80/80**.
- M69 audit doc: `docs/VALUES_MAPS_AUDIT.md` (§6 is the fix spec this plan implements; §7 is the parent's corrections — the 33/59 site counts and 56%/53% shares must NOT be quoted).

## §1. Design

### §1.1 Mechanism — one function, one crate

In `compute_map` (`crates/veyra-style/src/computed.rs:462`), keep a **per-pass local** interning table `HashMap<u64, Rc<ComputedStyle>>` (std HashMap — the table itself is tiny, ≤441 entries on Wikipedia; do NOT reuse the FxHashMap type here, no reason to). Per element, in the existing pre-order walk:

1. Compute the fresh style exactly as today (`compute_element`, unchanged).
2. Hash it with the canonical identity (§1.2).
3. On a table hit: compare the fresh style against the stored `Rc` with **full content equality** (`ComputedStyle: PartialEq` — derived; `HashMap` eq is order-independent, `Rc<HashMap>` eq compares by value). Equal → store `Rc::clone(stored)` in `map.entries` AND in `by_ptr` (the parent-lookup map — it only reads, so a shared Rc is correct there). Not equal (a hash collision) → store the fresh `Rc` unshared, do NOT overwrite the table slot.
4. On a miss: `Rc::new(fresh)`, insert into the table, store it.

The table dies with the pass. A persistent table across computes would need invalidation on sheet/viewport changes and buys nothing: `StyleEngine::compute` already caches the whole `StyleMap` (`map.clone()` is Rc clones), so a second compute of the same document reuses the shared map wholesale.

### §1.2 Collision policy — DECIDED: equality-on-hit, not probability

FxHasher is 64-bit and non-cryptographic; a collision that silently merged two different styles would corrupt rendering. The equality check on every hash hit makes collisions **correctness-neutral by construction** (worst case: one element stays unshared). No collision-probability arithmetic is needed and none may be asserted. Cost: after the first 441 distinct styles, nearly every element takes a hit and pays one 72-entry map comparison — O(72) against `compute_element`'s full cascade work; the timing probe (§2.3) measures it.

### §1.3 The identity helper moves to production code

`style_identity` + `feed_value` + `feed_unit` currently live as private fns in `audit.rs` (:370/:434/:499). They are now production logic: **move them to `computed.rs`** as `pub(crate) fn style_identity` (plus its two helpers, private to the crate), with the `FxHasher` + `std::hash::{Hash, Hasher}` imports added there. `audit.rs` calls `crate::computed::style_identity` instead. The identity definition is UNCHANGED (all 72 `values` entries sorted by `PropertyId` debug name + `custom_properties` contents sorted by name) — the M69 numbers (441 distinct) must reproduce exactly, which Gate 1 checks.

### §1.4 Stored vs logical reporting — DECIDED (M69 §6 left this open)

`StyleStats` keeps its current fields with their current (logical, per-element) definitions — `values_entries`, `heap_values`/`heap_bytes`, `values_bytes_accounting` (elements × table + per-element heap) stay as the "what it would cost unshared" baseline, so the M69 pins and §2.3 arithmetic remain comparable. Add THREE stored fields:

- `stored_heap_values: usize` / `stored_heap_bytes: u64` — heap summed over DISTINCT styles only (walk each distinct identity's representative once).
- `stored_values_bytes_accounting: u64` = `distinct_styles × (table_bytes_per_map + rc_alloc) + stored_heap_bytes + entries_vec_bytes`.

`report()` prints the three new lines after the existing ones (deterministic order). The live driver prints them; Gate 1 gates on `stored_values_bytes_accounting`. The fixture test keeps its logical pins (distinct 7, heap 588/3,071, `values_bytes_accounting` unchanged) and gains a NEW pin for the stored accounting, established from the probe (§2.7).

### §1.5 Why nothing else changes (parent-audited, verify again in the eval)

- `StyleEngine::compute` cache: `map.clone()` is Rc clones — sharing composes for free. `compute_node` calls `compute_map` — sharing applies there too.
- JS style snapshot (`lib.rs:2661`): `Rc::clone(style)` per entry — shared Rcs flow in; the JS style hook reads via `StyleMap::get`, values unchanged.
- Layout: consumes the `StyleMap` once per pass, never recomputes; the ONLY mutation of a stored style anywhere is `set_style_length` (`layout.rs:746–753`), which uses `Rc::make_mut` — CoW detaches on first write, and its own comment states the detached copy is private to the node. Sharing is safe there by construction.
- `dump_style_map` (`computed.rs:871`): iterates `.values` read-only.
- `inner_text.rs`: builds its OWN fresh styles (`Rc::new(style)` at :332); reads map styles via node `ptr_eq` only.
- No code anywhere does `Rc::ptr_eq` on STYLES (only on nodes, computed.rs:67/76, inner_text.rs:345) — nothing relies on style-pointer uniqueness.
- `compute_element` is a pure function of (node, parent style, compiled rules); the parent style it reads may now be a shared Rc — reads only.
- Engine is single-threaded; the table is a local. No `Send`/`Sync` question arises.

## §2. Gates

### Gate 0 — unit tests + full lib suites

New tests (all in `audit.rs` unless noted):
1. `shared_styles_share_one_rc`: hand-built map with two identically-styled elements (via `StyleEngine::compute` on a doc with two identical divs) → assert `Rc::ptr_eq` on their `StyleMap` entries, and `distinct_styles` counts them once.
2. `differ_by_one_value_not_shared`: two elements differing in exactly one property value → their entries are NOT `ptr_eq` (proves the equality check does not over-merge) and `distinct_styles` counts them twice.
3. `stored_accounting_falls`: on the pinned fixture — distinct stays 7, logical heap stays 588/3,071, logical `values_bytes_accounting` unchanged, NEW `stored_values_bytes_accounting` pin established from the probe (expected: 7 × 10,424 + stored heap + 192).
4. `compute_timing_probe`: runs `StyleEngine::compute` 5× on a fixed synthetic doc (2,000 identical divs + a handful of distinct ones — exact fixture in the test) and prints `M70-TIMING compute_ms=<median>`, asserting nothing about sharing. **Run this test BEFORE the `compute_map` change (it only needs `StyleEngine::compute`, which exists pre-change) and record the median in the eval; run again after; post-change must not be >10% slower than pre-change in the same session.** The pre/post numbers both go in the eval.
5. `style_identity_unchanged`: the M69 identity definition still yields distinct 441 on the live page — covered by Gate 1, not a unit test.

Full lib suites: **every count identical to M69 except the deliberate new tests** (veyra-style 43 → 43+N; state N in the eval; everything else: resource 72, net 28, js 125, bidi 64, core 14, devtools 5, engine-api 251, intercept 18, css 29, html 22, dom 13, layout 119, paint 11, compositor 24). Any other movement is a finding, not noise — stop and report it.

### Gate 1 — live measurement (driver in `~/workspace/m70-logs/`)

Copy `~/workspace/m69-logs/run-live-audit.sh` to `~/workspace/m70-logs/` FIRST and update only the paths (the probe file is extended, §1.6). Two runs, exit 0/0, title diff empty, full report diff empty, RSS within ±5% across runs. Numbers that MUST move vs M69:
- `stored_values_bytes_accounting` **≤ ~10 MB** (expect ≈ 4,596,984 + 146,752 + stored heap ≈ **4.86 MB**).
- `distinct_styles` **unchanged at 441** (sharing changes storage, not identity).
- `values_entries` (logical) **unchanged at 660,384**; `styled_elements` **9,172** (page drift allowed — any movement explained by the element count, never silently re-baselined).
- Probe-process RSS and server RSS (M47 driver `audit-rss-server.mjs`, copied verbatim to `m70-logs/`, server steady-state vs M69's 175.3 MB): **report both, do NOT pin**. Expect a large drop (≈85–95 MB server steady-state); a drop **<50 MB is a finding** — explain it (allocator arenas retain freed pages; VmRSS never decreases within a process, but a fresh process allocates ~93 MB less in the first place). Never present the accounting drop as an RSS drop.

### Gate 2 — parent re-runs the driver verbatim

Same commands, same page. Counts match the builder's exactly; RSS within ±5%. If Wikipedia changed between runs, the element count explains the delta — record, don't fudge.

### Gate 3 — no behavior change

- M59–M69 BiDi scripts + CDP input scripts + M66 form script, unmodified, **23/23 PASS**.
- Full regressions **71/71 + 9/9 = 80/80**.
- Full battery **identical to M69 except the deliberate new tests** (1201/1221/1201/45 baseline; paint 38, bidi 85, devtools 106; true-no-default **70/47** with the failure set normalized-diffed identical 47/47 to M69; M11 ✓✓; fuzz **2000/2000, 0 panics**). Only accepted variance: the known wikipedia 10 s goto flake, proven environmental the M59–M69 way.

### §1.6 Probe changes (the live egress)

Extend `crates/veyra-engine-api/tests/m69_values_audit.rs` (do NOT rename it — it is the M69 probe file; M70 extends it): print the three new stored lines (they come from `report()` automatically — verify they appear in the driver log), and add a second-navigation timing line: after the first audit, `engine.navigate(URL)` again, sleep 5 s, audit again, print `M70-LIVE second_navigate_ms=<n>` + the second audit's stored accounting (must equal the first's — the recompute must share identically). The test's structural asserts gain: `stored_values_bytes_accounting <= 10_000_000` and `stored_values_bytes_accounting < values_bytes_accounting` and `distinct_styles == 441` is NOT asserted (page drift) — distinct is checked by the driver diff, not the test.

## §3. Fix options considered (already decided by M69 — recorded, not re-litigated)

(a) hash-consing — THIS milestone. (b) sparse — composes AFTER (a) (sparse the 441 distinct maps); do not attempt here. (c) flat array — composes after (a). (d) string interning — ≤2.4 MB, not worth alone; (a) already dedupes the heap by sharing whole maps. (e) do nothing — falsified by M69.

## §4. Deviations / Tier 2

- (a) Identity helper moves from `audit.rs` to `computed.rs` (§1.3) — production code now owns the hash; the definition is unchanged.
- (b) Collision policy is equality-on-hit (§1.2) — no probability arithmetic, no collision test with a forced input (a forced FxHash collision is not constructible in a unit test; the "differ by one value" test is the operative check).
- (c) Accounting splits into logical + stored (§1.4) — the M69 logical pins stay; the stored pins are new.
- (d) Interning table is per-pass local (§1.1) — no persistent table, no invalidation logic.
- (e) Hash-hit inequality falls back to unshared (no Vec-per-hash) — a colliding style simply isn't shared that pass; correctness is never at risk.
- Tier 2 (NOT this milestone): (b) sparse, (c) flat array, a persistent interning table, Vec-per-hash collision slots, `StyleMap::get` returning shared-Rc-aware diagnostics.

## §5. Hard boundaries

- Never present arithmetic as measurement: the ≈93 MB saving is the M69 accounting arithmetic; the measured numbers are the stored accounting + the two RSS readings, each labeled with method + fixture.
- Never touch `ComputedStyle`, `compute_element`, the `values` representation, any `get()` call site, any protocol code, or any frozen gate/regression script. New scripts only, in `~/workspace/m70-logs/`.
- Builder does NOT touch MEMORY.md/GOAL.md/ROADMAP.md/COMPATIBILITY.md/ENGINE_DECISIONS.md/ARCHITECTURE.md (parent wrap-up only).
- If ANY count moves vs M69 beyond the deliberate new tests, stop and report it as a finding — do not explain it away.
- If live Wikipedia is unreachable, the probe fails loudly; never substitute fixture numbers for the live page's.
- Builds `--offline`, debug + release before gates. Suites SEQUENTIAL; never start a second full cargo run beside a live one. Gates run on an IDLE VM.

## §6. Eval doc

`docs/STYLE_SHARING_EVALUATION.md`, §§1–6 builder, §7 parent. §1 method + the moved identity, §2 measurements (Gate 0 timing probe pre/post, Gate 1 live numbers incl. both RSS readings, Gate 2 parent numbers in §7), §3 the stored-vs-logical reporting decision, §4 gates with exact numbers, §5 deviations, §6 the M71 handoff (sparse (b) as the natural follow-up + the Playwright-protocol M71, El's earlier assignment — the order is El's call, this eval does not re-decide it).
