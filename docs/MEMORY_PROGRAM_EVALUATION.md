# MEMORY PROGRAM EVALUATION — engine-wide memory (M47)

Program authorized by El 2026-11-09 16:47 WIB ("manajemen/manipulasi
memori untuk semua engine") + 16:48 WIB ("M46 dulu, memori
sesudahnya"). Audit Phase 0 by parent 2026-11-09 ~19:30 WIB (see
`docs/M47_PLAN.md` §0). One section per phase; builder writes §§1–6,
parent writes §7.

---

## Phase 1 — Custom properties: share, don't clone (H1)

**Status: DONE by builder 2026-11-09 ~20:00–21:00 WIB. G0–G3 green
(builder-measured; parent verification in §7).**

### §1. Design

The audit (§0.3) proved the dominant cost: 1,781,116 live custom-property
entries on Wikipedia — 9,181 styled elements × ~194 inherited customs
each — because every element cloned its parent's whole customs map
(3 clones per element in M45's measurement). The fix is exactly the
shape the plan required, nothing more:

- `ComputedStyle.custom_properties` is now `Rc<HashMap<String, CssValue>>`
  (was a plain owned `HashMap`).
- An element defining **no** raw customs reuses its parent's `Rc`
  (zero clone, zero new entries). The root's parent is the empty
  default `Rc`.
- An element defining customs does **copy-on-write once**: clone the
  parent map, resolve its own raw customs into the copy, wrap in a new
  `Rc`. The parent's map is never mutated in place, so a sibling
  sharing it cannot observe the child's customs.
- `custom()` keeps its signature (deref at the call site);
  `resolve_var` / `resolve_custom` / `resolve_var_with_custom` keep
  their `&HashMap` signatures (deref coercion at the call sites) and
  their behavior is untouched — the only semantic input to resolution
  is the same map contents as before, reached through an `Rc`.
- `ComputedStyle::default()` is unchanged in effect (empty map inside
  the `Rc`); `PartialEq` still compares by value.
- No new threads, no `unsafe`, no new dependencies. One file changed:
  `crates/veyra-style/src/computed.rs` (fix + G3 test).
  `crates/veyra-engine-api/src/lib.rs` was touched only for the
  temporary `[m47-g0]` timer, removed before the gates (grep 0).

### §2. Measurements (Phase 1a, before the fix)

Temporary `[m47-1a]` counters in `compute_element` / `compute_map`
(removed after — grep 0), live `veyra navigate
https://en.wikipedia.org/wiki/Internet`, release, idle VM, 3 runs.
Identical counts in all 3 runs (deterministic cascade):

| Metric | Value |
|---|---|
| styled elements | 9,181 |
| elements defining ≥1 raw custom property | **43** |
| total raw customs defined | **680** |
| live customs entries (sum over all elements) | **1,781,116** (matches the audit exactly) |

**Prediction from 1a:** distinct live entries after CoW ≈ 194 ×
(1 + 43 defining elements) ≈ **8,536** — i.e. a >99% reduction.
(Why 1 + 43 and not 44 maps: the root itself is one of the 43
definers, so the distinct-map count is 43, not 44.)

**Pre-fix `computed_styles` baseline, same session** (temporary
`[m47-g0]` timer in `Engine::computed_styles`, 3 runs):
1.424 / 1.262 / 1.291 s → **median 1.291 s**. (Faster than M45's
parent median 1.804 s — same cascade size, so this is VM/session
variance; the same-session pre/post comparison is the honest one,
and the M45 1.804 s figure is also reported as the gate ceiling.)

**Pre-fix RSS baseline** (parent audit, same script
`~/workspace/m47-logs/audit-rss-server.mjs`): server start 15.8 MB;
Wikipedia load 1 **420.7 MB**; load 2 **796.3 MB** (+375 MB);
example.com after 796.5 MB.

### §3. Implementation

`crates/veyra-style/src/computed.rs`, in `compute_element`:

```rust
let parent_customs: Rc<HashMap<String, CssValue>> = parent_style
    .map(|p| Rc::clone(&p.custom_properties))
    .unwrap_or_default();

let customs: Rc<HashMap<String, CssValue>> = if raw_custom.is_empty() {
    parent_customs
} else {
    let mut map = (*parent_customs).clone();
    let names: Vec<String> = raw_custom.keys().cloned().collect();
    for name in &names {
        let mut visiting = Vec::new();
        if let Some(v) = resolve_custom(name, &raw_custom, &parent_customs, &mut visiting) {
            map.insert(name.clone(), v);
        }
        // Cycle/invalid: parent's value (already in `map`) stands.
    }
    Rc::new(map)
};
```

One compile fix during the build: the `ComputedStyle` literal is
built before the `all_props` loop, which still borrows `customs`
for `resolve_var`, so the literal takes `Rc::clone(&customs)` (one
pointer) instead of moving it. No behavior change.

The `dump_style_map` test helper (M11 hash proof) iterates
`custom_properties` through the `Rc` deref — unchanged output.

**G3 test** (`m47_cow_custom_properties_not_aliased`, same file):
fixture with `:root { --c: red }`, `.a { --c: blue }` followed in
document order by `.b` (no own custom), children of both, plus
`var(--missing, green)` fallback, a chained custom
(`--d: var(--c)`), and an own-only custom (`--e: purple`). Asserts
COMPUTED VALUES only (colors + `custom()` lookups), not storage —
but the values are chosen so the aliasing bug must show up: if
`.a` mutated the shared map in place, `.b` and its child would
compute blue instead of the inherited red. Also asserts `--e` does
not leak to `.b` or the fallback element.

### §4. Gates (all builder-measured, sequential, idle VM)

**G0 — entries, RSS, `computed_styles`:**

| Metric | Pre-fix | Post-fix | Delta |
|---|---|---|---|
| distinct live customs entries | 1,781,116 | **8,344** (43 distinct maps) | **−99.53%** (prediction 8,536 — within 2%) |
| `computed_styles` release median (3 runs) | 1.291 s | **0.512 s** (0.573 / 0.491 / 0.512) | **−60%**; also −72% vs M45's 1.804 s gate ceiling |
| RSS Wikipedia load 1 (devtools server) | 420.7 MB | **178.2 MB** | **−242.5 MB (−58%)** |
| RSS Wikipedia load 2 | 796.3 MB | **311.9 MB** | jump +375 → **+133.7 MB** |
| RSS example.com after | 796.5 MB | 312.3 MB | −484.2 MB |

(The sum-over-elements view still prints 1,781,116 — every element
still *sees* ~194 customs through its shared `Rc`; the live
distinct entries are 8,344. That is the point of the fix.)

**G1 — battery, hashes, fuzz (clean tree, instrumentation removed):**

| Suite | Result |
|---|---|
| default | **867 passed, 0 failed** (866 baseline + 1 new G3 test) |
| real-text | **887 passed, 0 failed** (886 + 1) |
| no-default | **867 passed, 0 failed** (866 + 1) |
| stub (`veyra-js --no-default-features`) | **9 passed, 0 failed** |
| paint | **35 passed, 0 failed** |
| bidi | **36 passed, 0 failed** |
| devtools | **106 passed, 0 failed** |
| M11 style hashes | ✓ (`m11_style_hashes_unchanged` passes) |
| M11 geometry hashes | ✓ (`m11_geometry_hashes_unchanged` passes) |
| fuzz release | **2000/2000, 0 panics, slowest 896 µs (#1710)** |

**G2 — regression gates (release binary unless noted), all green:**

- Gate 1 Playwright **8/8**: dom-mo `{"ok":true,"text":"Target
  text","liCount":3,"lateText":"Late text","box":{"x":0,"y":0,
  "width":200,"height":100}}`; stable rect (0,0,200,100); click
  `{"ok":true,"count":"5"}`; keyboard `{"ok":true,"value":"!Efan"}`;
  network `{"ok":true}`; touch `{"ok":true,"ts":5,"te":4,"clicks":3,
  "last":{"x":100,"y":50,"id":0}}`; multitab n1:7/n2:13 (delta +6);
  contexts `{"ok":true}`.
- Gate 2 raw CDP **18/18**: cdp-dom, cdp-get-properties-enumerable,
  cdp-layout-metrics (800×600), cdp-node-dispatch, cdp-node-global,
  cdp-return-by-value, cdp-screenshot-clip (100×100), cdp-timer-tick,
  cdp-node-isconnected, cdp-objectid-fresh, cdp-raf-rect,
  cdp-matches-closest, cdp-input-mouse, cdp-input-keyboard,
  cdp-network, cdp-touch, cdp-multitab, cdp-contexts — all exit 0
  `{"ok":true}`.
- Early-DCL (M44): CDP `{"ok":true,"dclAtMs":41,"navAtMs":3030,
  "loadFiredAtMs":3031,"frameNavigatedAtMs":41}`; Playwright
  `{"ok":true,"dclMs":3013,"loadMs":3046}`.
- Preload fixture `cdp-preload.mjs` (debug binary, M46 practice):
  `{"ok":true,"cssArrivedMs":40,"jsArrivedMs":40,"pngArrivedMs":40,
  "dclAtMs":447,"navAtMs":4510,...}` — overlap ~407 ms preserved.
- BiDi `puppeteer-contexts-bidi.mjs`: `{"ok":true}`.
- Playwright goto Wikipedia release, median 3:
  4524 / 4446 / 4212 ms → **median 4,446 ms** vs M46 parent median
  4,952 ms — **improved, no regression** (no A/B needed: the number
  moved in the good direction). Title "Internet - Wikipedia",
  bodyChars 145,615 identical in all runs.

**G3:** new test `m47_cow_custom_properties_not_aliased` passes
(counted in the battery deltas above); it fails if the CoW shares a
map that a later mutation corrupts (verified by design — the
sibling-after-definer tripwire; the fix never mutates a shared map,
so the test guards the invariant rather than demonstrating a
failure).

**Hygiene:** `grep -rn "m47-1a\|m47-g0" crates/` = 0 before and
after the gates; release + debug rebuilt clean after removal; no
stray `veyra` server processes after the runs (one defunct zombie
`[veyra]` from the RSS script's SIGTERM kill, holding no memory —
same as prior milestone runs).

Logs: `~/workspace/m47-logs/1a-baseline.txt`, `g0-postfix.txt`,
`g0-rss-postfix.txt`, `g1-*.txt`, `g1-fuzz.txt`, `g2-*.txt`,
`g2-summary.txt`, `goto-{1,2,3}.txt`, `g2-run.sh`.

### §5. Limitations (honest, not regressions)

1. **RSS saving is −242 MB, not the plan's ~−330 MB expectation.**
   The audit's ~350 MB customs estimate was arithmetic
   (407 − ~57 MB of accounted subsystems); the measured live cost
   of the customs maps is ~242 MB (~136 B/entry effective, not
   ~200 B). The entries gate (the hard one) beat its prediction;
   the RSS expectation was derived from the rough estimate. No
   gate fails on this — but the number is reported as measured.
2. **Steady-state Wikipedia is still 178 MB.** The audit's other
   counted subsystem, the `values` maps (661,032 entries), is the
   likely largest remaining chunk (~130 MB at ~200 B/entry, by the
   same arithmetic — an estimate, not a measurement). Phase 1
   deliberately does not touch it; it is a candidate observation
   for a future phase, not a Phase 1 failure.
3. **The load-1→load-2 jump is still +134 MB** (was +375 MB).
   The remaining jump is the transient double-buffering of the
   DOM/layout/other maps — exactly Phase 2's territory. Phase 1
   shrank it; it did not eliminate it.
4. **Elements whose raw customs all fail to resolve (cycle/invalid)**
   still pay one CoW clone of the parent map. Semantically
   identical (the copy equals the parent), just a wasted clone for
   those elements. On Wikipedia this is negligible (43 definers
   total); not worth a second resolution pass to avoid.
5. **Debug goto Wikipedia was not re-measured here** (still
   expected >10 s per M44/M45/M46 — out of Phase 1's scope; the
   release gates are the contract).
6. The 1a counts and the post-fix entries are from the live
   Wikipedia page as served during this session; a page edit that
   adds/removes custom-property definitions would move the raw
   numbers, not the mechanism.

### §6. Follow-ups

- **Phase 2** (drop old maps/tree before building the new one) is
  next per the plan — the remaining +134 MB load-2 jump is its
  target. Phase 1's win stands on its own if Phase 2 stops at a
  finding.
- **Phase 3** (caps) and **Phase 4** (old-root holders) follow in
  order; neither is started here.
- **Observation for a future decision (not a commitment):** the
  per-element `values` FxHashMap (72 entries × 9,181 elements,
  661,032 live entries) is now plausibly the biggest single
  memory cost. Sharing/interning it would be a much harder change
  than customs CoW (values differ per element by construction —
  only genuinely equal maps could share), so it needs its own
  audit + El's pick before anyone touches it. Do not fold it into
  Phase 2/3/4 silently.
- No changes to docs (`ENGINE_DECISIONS.md`, `ARCHITECTURE.md`,
  `ROADMAP.md`, `COMPATIBILITY.md`), `MEMORY.md`, or the goal are
  made here — those are the wrap-up step after the last green
  phase (parent, per `M47_PLAN.md` §2).

---

## Phase 2 — Drop the old maps + tree before building the new one

### §1. Design

The plan (`docs/M47_PLAN.md` Phase 2): in `Engine::computed_styles()` /
`StyleEngine::compute()`, drop the old `style_map`, old `cached`, old
snapshot, old layout tree and old paint cached list BEFORE `compute_map`
builds the new map, so the old + new maps never coexist at the peak.
Three constraints, each proven by reading code (not asserted):

- **Single-threaded, no concurrent reader.** `engine_thread_main`
  (devtools `actor.rs:1148`) — ONE dedicated OS thread owns the
  `Engine`; its loop handles ONE `EngineCommand` per iteration serially
  ("runs commands serially until every `EngineActor` clone is dropped");
  the engine thread is spawned at `actor.rs:535` via `thread::Builder`.
  BiDi uses the same `EngineActor` (`veyra-bidi` `dispatch.rs` imports
  `veyra_devtools::actor`). CDP and BiDi calls therefore cannot observe
  the engine mid-drop: the drop and the rebuild happen inside one
  command's synchronous execution on the engine thread.
- **Next `layout()` / `paint()` rebuilds from the new map.**
  `LayoutEngine::layout` (layout.rs:1065) rebuilds whenever `tree` is
  `None` (`layout_count` increments — a rebuild, not a behavior change);
  `PaintEngine::paint` (paint.rs:94) rebuilds when its cache is empty or
  the key (tree root pointer, viewport) changed. `DisplayItem`
  (paint `display.rs:450`) holds NO `Rc<ComputedStyle>` — only resolved
  values — and `Layer` (compositor `layer.rs:72`) holds `node` +
  `DisplayItem`s, no styles, so dropping the tree/list cannot strand a
  style reference in paint/compositor. Compositor layers are rebuilt per
  frame when `compositor_dirty` (set by `mark_style_dirty`).
- **`fallback_tree` is never the dropped tree.** It is a separate field
  (`lib.rs:352`, initialized at `lib.rs:565` as a `LayoutTree { root:
  None, ... }`) — the drops touch only `layout_engine.tree` (via the new
  `drop_tree()`), never `fallback_tree`.

Two hazards found by reading before implementing (both fixed in the
design, not by trial):

- **Tab-switch staleness.** `Browser::switch_to_tab` (veyra-core
  `browser.rs:192`) just flips the active index — NO invalidation at
  all. So on a tab switch the next `computed_styles()` sees
  `style_doc_ptr != ptr` and recomputes, but without setting
  `compositor_dirty` the compositor could keep the PREVIOUS tab's layers
  (same viewport → no rebuild trigger). The Phase 2 drop therefore sets
  `compositor_dirty = true` in `computed_styles` itself, not only in
  `mark_style_dirty`. Covered by the new integration test
  `tab_switch_paints_new_tab_after_style_recompute`.
- **Root-address reuse in the paint cache.** `PaintEngine::paint`
  rebuilds when the tree root pointer changes — but the layout engine
  rebuilds its tree IN PLACE, so a rebuilt tree can reuse the old root's
  address. The existing test
  `viewport_change_rebuilds_despite_stable_tree_address` already guards
  the viewport case; `clear_cache()` (which also sets `dirty = true`)
  plus the new test `clear_cache_forces_rebuild` guard the drop case
  (same tree value, `paint_count` 1→2).

One non-obvious fact that shaped the implementation: on the navigation
path `load_html` (lib.rs:2531) the order is parse → `mark_style_dirty`
(style_map already None) → `setup_js_for` → DCL → `load_subresources`
(batch 1 → `computed_styles()` at lib.rs:2558) → scripts. So by the time
`compute_map` runs, `style_map` is already gone — but
`StyleEngine.cached`, the TabJs snapshot, and the layout tree are still
alive through the rebuild peak. Those are what the drops target.

### §2. Measurements (before the fix — the investigation that found the real holder)

Baseline (post-Phase 1, parent-measured): RSS Wikipedia load 1 **178.2
MB**, load 2 **311.9 MB** — jump **+133.5 MB**; `computed_styles` release
median **576 ms**; Playwright goto Wikipedia release median **4,273 ms**.

**The four drops alone did NOT move RSS.** With `cached = None` +
`style_map = None` + snapshot clear + `drop_tree()` +
`clear_cache()` + `compositor_dirty` in place, the RSS sequence was
essentially unchanged (start 15,564 kB; wiki-1 177,784; wiki-2 311,604 —
jump +133.8 MB). A temporary `[m47-2]` phase diagnostic in `load_html`
localized the peak to `compute()` itself:

| Load | after-parse | pre-compute | post-compute | after-scripts |
|---|---|---|---|---|
| wiki-1 | 32,436 kB | 38,344 | **152,804 (+114.5 MB)** | 177,648 |
| wiki-2 | 184,624 | 184,664 | **294,272 (+109.6 MB)** | 311,708 |

Load 1's compute adds ~114 MB (the new map itself — expected). Load 2's
compute adds ~110 MB MORE despite all four drops running — the old styles
were NOT freed before `compute_map`, or their freed pages were not reused.

**Retention probe (temporary in-crate test, since deleted).** Loads of
`~/workspace/m47-logs/wiki.html` (1,142,843 bytes) via full `load_html`
(JS on) and via the JS-free path, sampling three style `Rc`s (first /
middle / last entries of load 1's map) plus the old document root:

- After load 1: styles 4 (style_map + cached + snapshot + probe sample),
  root 5.
- After load 2: styles 2, root 4. After load 3 (JS-free): styles 2,
  root 4. **Exactly ONE unknown holder of every old `ComputedStyle`
  survives all four drops, in both the JS and JS-free paths.**

**Bisection (manual load 2, step by step):**

| Step | styles | snapshot Rc | root |
|---|---|---|---|
| after load 1 | 4 | 3 (TabJs field + hook + probe clone) | 5 |
| parse (new doc) | 4 | 3 | 4 (old `Document` replaced) |
| `mark_style_dirty` | **3** (style_map dropped ✓) | 3 | 4 |
| `setup_js_for` (old TabJs removed) | 3 | **2** (field dropped, hook survived) | 4 (unchanged!) |
| `load_subresources` (`computed_styles`) | **2** (cached dropped ✓) | 2 | 4 |

So `setup_js_for` removes the old TabJs (one snapshot holder drops) but
the old runtime's style-hook closure — and its `document_root`, and its
`DomRegistry` — do NOT drop. The old `BoaRuntime` is not freed by a plain
drop.

**The mechanism (proven, not inferred).** A temporary in-crate test in
`veyra-js` (`m47_p2_boa_runtime_drop_frees_state`, deleted after use):
create a runtime, add a listener, clone its `state` and `module_loader`
`Rc`s, drop the runtime:

- Before drop: `state_rc=178`, `loader_rc=3`.
- After drop: `state_rc=177`, `loader_rc=1` — the loader frees fully,
  but **~176 native-function closures still hold the `HostState`**.
- After `boa_gc::force_collect()`: `state_rc=177` — **unchanged**.
- After a second runtime ran + another `force_collect()`: still 177.

Root cause, read from the Boa 0.22 sources
(`boa_engine-0.22.0/src/context/mod.rs`, `boa_gc-0.22.0/src/lib.rs`):

1. Boa's GC heap is **thread-local** (`boa_gc::BOA_GC`), shared by every
   `Context` on the thread. `Context` holds no heap — its `Drop` only
   decrements a counter. Dropping a `Context` frees none of its objects.
2. The ~175 native functions installed by `install_globals` each capture
   a clone of the runtime's `HostState` `Rc` (`make_native`,
   `bindings.rs:337`). Those closures live in heap objects.
3. `HostState` holds JS values — listener/observer/timer callbacks, the
   `__veyra_refs` root object (`refs: Option<JsObject>`) — which Boa's
   mark-sweep treats as **roots**: they keep the old realm's global object
   alive, which keeps the natives alive, which keep the `HostState` alive.
   A cross-boundary reference cycle that `force_collect()` cannot break
   (the collector counts the Rust-held handles as roots by design —
   `trace_non_roots`).

Consequence: the old runtime's `HostState` — style hook (→ old snapshot →
old styles), `document_root` (→ old DOM), hit-test hook (→ hit root +
geometry map), fetch/module hooks (→ resource loader + network sink) —
survives every navigation until Boa's GC happens to collect it, which the
measurements show does not happen on this path. This is also the
mechanism behind 2 of the audit's 3 unidentified old-root holders
(§0.5): the release below freed two of them (see §4).

### §3. Implementation

Five files, no new threads, no `unsafe`, no new dependencies.

**1. The four drops (the plan as written).**

- `LayoutEngine::drop_tree()` (veyra-layout `layout.rs`): `self.tree =
  None`. + unit test `drop_tree_forces_rebuild` (`layout_count` 1→2,
  geometry identical via `box_of` + `approx`).
- `PaintEngine::clear_cache()` (veyra-paint `paint.rs`): `cached_list =
  None`, `dirty = true`. + unit test `clear_cache_forces_rebuild`
  (`paint_count` 1→2, same tree value — guards the root-address-reuse
  hazard).
- `StyleEngine::compute` (veyra-style `computed.rs`): after the
  fast-path check, `self.cached = None; self.cached_doc_ptr = 0;` before
  `compute_map` (compiled rules untouched).
- `Engine::computed_styles` (engine-api `lib.rs:1992`, needs path,
  before `compute(doc)`): `style_map = None; style_doc_ptr = 0;`
  snapshot clear via `js_runtimes.get_mut(&tab_id)` (non-creating —
  `tab_js()` would CREATE an entry); `layout_engine.drop_tree();
  paint_engine.clear_cache(); compositor_dirty = true;` — with a long
  comment documenting each drop, the tab-switch hazard, and the actor
  seriality proof. All drops use direct field access, disjoint from the
  `doc` shared borrow of `self.browser` (compiles clean, no borrow
  gymnastics needed).
- Integration test `crates/veyra-engine-api/tests/m47_phase2.rs`:
  `tab_switch_paints_new_tab_after_style_recompute` — two tabs (red
  200×100 div vs blue 50×30 div); asserts paint shows the new tab's
  color only, `layout_count` increments exactly once per switch (1→2→3).

**2. The real fix — `BoaRuntime::release_document()` (the investigation's
finding).** The four drops were necessary but not sufficient: the
surviving holder was the old runtime's `HostState`, kept alive by Boa's
thread-local heap (see §2). New public method on `BoaRuntime`
(veyra-js `runtime.rs:1041`):

```rust
pub fn release_document(&mut self) {
    *self.state.borrow_mut() = HostState::default();
    self.console_logs.clear();
    self.script_errors.clear();
}
```

It resets the whole `HostState` to default — style/layout/hit-test/
fetch/module hooks to `None`, listeners/observers/timers/`refs` emptied,
`document_root` replaced by a fresh empty document — and clears the
owned console/script-error vecs. The method's doc comment records the
full mechanism (thread-local heap, ~175 native closures, the GC-root
cycle, `force_collect` proven ineffective). The runtime MUST NOT be used
afterwards; both call sites drop it immediately after. It compiles in
the stub build too (`HostState`/`state`/log vecs are not `js`-gated).

Called at BOTH TabJs removal sites (engine-api `lib.rs`):

- `setup_js_for` Phase 2 (navigation, lib.rs:892): on the removed old
  `TabJs`, before the preserved fields (`network_log`,
  `current_loader_id`, `max_touch_points`) are moved out.
- `drop_tab_js` (lib.rs:616, the close path used by `close_tab`): same
  release before the removed entry drops. Same bug class on tab close;
  a 3-line addition, no new behavior beyond the release.

**3. Proof the release works (probe re-run after the fix).** Same
bisection, same load-1 samples:

| Step | styles | snapshot Rc | root |
|---|---|---|---|
| after load 1 | 4 | 3 | 5 |
| `mark_style_dirty` | 3 | 3 | 4 |
| `setup_js_for` | 3 | **1 (only the probe clone — the engine holds no reference to the old snapshot)** | **2 (probe clone + 1 unknown holder)** |
| `load_subresources` | 2 | 1 | 2 |

Reading the residual counts correctly (the probe's own clones are
holders too): after `setup_js_for`, the old styles are held ONLY by
`cached` (legitimate — dropped by the Phase 2 clear inside
`computed_styles` before `compute_map`) plus the probe's own snapshot
clone and sample. In the real engine (no probe clones) the old styles
are fully released before the new map is built. The old root went from
3 engine holders to **1** — the release freed `document_root` AND the
hit-test hook's `hit_root`; the last holder is Phase 4's scope (already
defined there, not re-litigated here).

**4. What was deliberately NOT done.** No `boa_gc::force_collect()` call
in the engine — proven ineffective for this cycle (see §2), and a full
heap sweep on every navigation would be a recurring cost with no
benefit. No change to `VeyraModuleLoader` (it frees fully on drop,
`loader_rc` 3→1). No narrowing of the release to "style hook only":
clearing only the hook would free the styles but leave the old realm
rooted (listeners/refs) and the old DOM held (document_root/hit_root) —
the full reset is one method, same cost class, and frees all of it.

### §4. Gates (all builder-measured, sequential, idle VM)

**G0 — RSS, `computed_styles`, goto:**

| Metric | Pre-Phase-2 | Post-Phase-2 | Delta |
|---|---|---|---|
| RSS Wikipedia load 1 (devtools server) | 178.2 MB | **178.2 MB** (178,172 kB) | — (no old map on load 1, as expected) |
| RSS Wikipedia load 2 | 311.9 MB | **201.7 MB** (201,692 kB) | jump +133.5 → **+23.5 MB (−82%)** |
| RSS example.com after | 312.3 MB | **202.0 MB** (202,024 kB) | −110.3 MB retained |
| Load-2 `compute()` phase delta (phases diagnostic) | +109.6 MB | **+1.2 MB** (184,756 → 185,960 kB) | the peak is gone from `compute()` |
| `computed_styles` release median (3 CLI runs) | 576 ms (Phase 1 parent) | **652 ms** (675.2 / 504.6 / 652.3) | +76 ms — see note below |
| Playwright goto Wikipedia release median (3 runs) | 4,273 ms (Phase 1 parent) | **4,586 ms** (4,349 / 4,681 / 4,586) | +313 ms vs that baseline; see A/B below |

(RSS via `~/workspace/m47-logs/audit-rss-server.mjs`, release server:
start 15,640 kB; wiki-1 178,172; wiki-2 201,692; example 202,024. The
plan's G0 text cites "+375 MB" — that is the PRE-Phase-1 jump; the
correct pre-Phase-2 baseline is Phase 1's measured +133.5 MB, used here.)

**`computed_styles` +76 ms — no regression established.** The 3-run
spread here is 504.6–675.2 ms (±85 ms around the median); Phase 1's
576 ms sits inside it. And the timed region now includes work Phase 1's
measurement did not: the FULL free of the old map (~9,181 styles ×
~72-entry value maps, ~661k `CssValue`s) — previously that free never
happened at all (the styles leaked via the Boa cycle), so the old timing
measured a mere refcount decrement. The absolute value (652 ms) is still
2.8× under the 1.83 s gate.

**Goto A/B (interleaved, same session, release binaries built from the
same source with only the two `release_document()` calls toggled):**
ON 3,582 / 3,289 / 3,017 → **median 3,289 ms**; OFF 3,170 / 2,915 /
2,968 → **median 2,968 ms**. The release costs **+321 ms median (+11%)**
on goto — the price of actually freeing the old map + unrooting the old
realm (previously leaked). Two things keep this honest: (1) the earlier
batched A/B showed a spurious +1,139 ms gap that the interleaved runs
refute — the batches were time-confounded (this session's network sped
up ~1.3 s between batches; the batched OFF runs were the fastest
Wikipedia gotos ever recorded here); only the interleaved numbers are
quoted. (2) The interleaved ON median (3,289 ms) is still FASTER than
the Phase 1 parent median (4,273 ms) in absolute terms and 3× under the
10 s gate. `bodyChars` 145,615 identical in nearly every run (two runs, one ON
and one OFF, showed 145,616 — a one-character page drift that varies
independently of the variant, not a behavior change).

**Residual +23.5 MB load-1→load-2 jump — localized, not in `compute()`.**
Phases diagnostic (post-fix): load 2 after-parse +7.2 MB (the new DOM +
history HTML string), post-compute +1.2 MB, after-subresources +15.7 MB
(batch 1 + batch 2 — images/resources), after-scripts +0. Candidates for
Phase 3 (not Phase 2): `loaded_resources` accumulates across navigations
(`push` per load, no clear seen on this path) and image-cache/paint
image retention. Recorded as follow-ups in §6, not chased here.

**G1 — battery, hashes, fuzz (clean tree, instrumentation removed):**

| Suite | Result |
|---|---|
| default | **871 passed, 0 failed** (867 Phase 1 + 4 new tests) |
| real-text | **891 passed, 0 failed** (887 + 4) |
| no-default | **871 passed, 0 failed** (867 + 4) |
| stub (`veyra-js --no-default-features`) | **9 passed, 0 failed** (unchanged) |
| paint | **36 passed, 0 failed** (35 + 1 `clear_cache_forces_rebuild`) |
| bidi | **36 passed, 0 failed** (unchanged) |
| devtools | **106 passed, 0 failed** (unchanged) |
| M11 style hashes | ✓ (`m11_style_hashes_unchanged` passes) |
| M11 geometry hashes | ✓ (`m11_geometry_hashes_unchanged` passes) |
| fuzz release (run 1) | **2000/2000, 0 panics, slowest 3,218 µs (#1462)** |
| fuzz release (run 2) | **2000/2000, 0 panics, slowest 1,757 µs (#1710)** |

(The first fuzz run's #1462 @ 3,218 µs did not reproduce — the second run's
slowest is the usual #1710. One-off scheduling hiccup, not a property of
the input or the fix; 0 panics in both runs. The no-default suite's first
invocation was cut off mid-run by an exec-session interruption at 587
tests (log ends mid-`test262_modules`); re-run clean: 871, 0 failed.)

**G2 — regression gates (release binary where the script allows it,
debug where the frozen script hardcodes it), all green, first try, zero
flakes:**

- Gate 1 Playwright **8/8**: dom-mo `{"ok":true,"text":"Target
  text","liCount":3,"lateText":"Late text","box":{"x":0,"y":0,
  "width":200,"height":100}}`; stable rect (0,0,200,100); click
  `{"ok":true,"count":"5"}`; keyboard `{"ok":true,"value":"!Efan"}`;
  network `{"ok":true}`; touch `{"ok":true,"ts":5,"te":4,"clicks":3,
  "last":{"x":100,"y":50,"id":0}}`; multitab n1:8/n2:14 (delta +6);
  contexts `{"ok":true}`.
- Gate 2 raw CDP **18/18**: cdp-dom (box 230×130), cdp-get-properties-
  enumerable, cdp-layout-metrics (800×600), cdp-node-dispatch,
  cdp-node-global, cdp-return-by-value, cdp-screenshot-clip (100×100),
  cdp-timer-tick, cdp-node-isconnected, cdp-objectid-fresh, cdp-raf-rect,
  cdp-matches-closest, cdp-input-mouse, cdp-input-keyboard, cdp-network,
  cdp-touch, cdp-multitab, cdp-contexts — all exit 0 `{"ok":true}`.
- Early-DCL (M44, release): CDP `{"ok":true,"dclAtMs":41,
  "navAtMs":3031,"loadFiredAtMs":3032,"frameNavigatedAtMs":41}`;
  Playwright `{"ok":true,"dclMs":3021,"loadMs":3060}`.
- Preload fixture `cdp-preload.mjs` (release):
  `{"ok":true,"cssArrivedMs":26,"jsArrivedMs":26,"pngArrivedMs":27,
  "dclAtMs":158,"navAtMs":3075,...}` — overlap preserved.
- BiDi `puppeteer-contexts-bidi.mjs`: `{"ok":true}`.

**G3:** 4 new tests, all passing (counted in the battery deltas above):
`drop_tree_forces_rebuild` (veyra-layout),
`clear_cache_forces_rebuild` (veyra-paint),
`tab_switch_paints_new_tab_after_style_recompute`
(veyra-engine-api integration), `release_document_drops_hooks_and_root`
(veyra-js — kept as a permanent test: it pins the method's contract,
style hook dropped, listeners emptied, document root reset to a fresh
empty document; renamed from its `m47_p2_` probe name).

**Hygiene:** `grep -rn "m47-2\|m47_p2\|TEMP-AB-OFF" crates/` = 0 before
and after the gates (verified after the final rebuilds); the temporary
`[m47-2]` phase/RSS/compute-ms prints in `load_html` +
`computed_styles`, the temporary `m47_p2_probe.rs` module + its `mod`
line, and the temporary no-assertion mechanism test
`m47_p2_boa_runtime_drop_frees_state` are all deleted; release + debug
rebuilt clean after removal (0 warnings); no stray `veyra` server
processes after the runs.

Logs: `~/workspace/m47-logs/2-*.txt` (battery, hashes, fuzz, gates),
`2-rss.txt` (pre-fix phases), `2-rss-phases.txt` /
`2-rss-phases2.txt` (phase diagnostics), `2-rss-final.txt` (G0 RSS),
`2-computed-styles.txt`, `2-probe*.txt` (retention/bisection/mechanism
probes), `2-g2-run.sh` + `2-gates.txt`, `2-build*.txt`.

### §5. Limitations (honest, not regressions)

1. **The load-1→load-2 jump is +23.5 MB, not 0.** The style-map peak is
   gone from `compute()` (+1.2 MB), but the new DOM (+7.2 MB) and the
   subresource phase (+15.7 MB) still add up across a navigation. The
   subresource share is the Phase 3 area (see §6).
2. **Goto costs ~+321 ms median (interleaved A/B) for the release.**
   That is the measured price of freeing what previously leaked. It is
   not a layout/style regression (hashes unchanged, `computed_styles`
   within noise) — but if a future optimization makes the release
   cheaper (e.g. hook-only release + a separate realm-collection step),
   the trade should be re-measured, not assumed.
3. **One old-root holder remains** (root count 2 after a navigation =
   the probe's handle + 1 engine holder). The release freed two of the
   audit's three; the last one is Phase 4's defined scope.
4. **Debug goto Wikipedia was not re-measured this phase.** Prior
   phases (M44/M45/M46) all showed it timing out at 10 s (total debug
   load > 10 s); nothing in Phase 2 targets debug speed, and the gates
   run release/debug as the frozen scripts specify (Gate 1/2 on debug
   are green). Do not cite a debug-goto number for Phase 2 — there
   isn't one.
5. **The emptied `HostState` shell survives until Boa's GC collects the
   natives** (~175 closures holding an `Rc` to a now-default state).
   Measured small (empty maps + a fresh empty document root); it is a
   shell, not the old document — but it is not zero, and a future Boa
   upgrade (or a `JsRuntime` swap, per `ENGINE_DECISIONS.md` §4) should
   re-check the drop behavior rather than assuming it.

### §6. Follow-ups

- **Phase 3** (caps) is next per the plan. Prime suspects from the
  post-fix phase diagnostic: `loaded_resources` accumulation across
  navigations (no clear on this path — verify by reading, then measure),
  image-cache / paint-image retention across navigations (+15.7 MB in
  `load_subresources` on load 2). The `values` maps (661,032 entries)
  remain the biggest single-structure cost and still need their own
  audit + El's pick — do NOT fold them into Phase 3 silently.
- **Phase 4** (old-root holders): one holder left (root count 2 after a
  navigation, probe handle + 1). The release already freed two of the
  audit's three (document_root, hit_root) — Phase 4 starts from one
  unknown holder, not three.
- **Possible future measurement:** whether a hook-only release (style
  hook alone) recovers most of the goto cost without re-rooting the
  realm — only worth testing if goto time becomes the binding
  constraint; the full release is correct as shipped and the +321 ms is
  inside the gate.
- No changes to docs (`ENGINE_DECISIONS.md`, `ARCHITECTURE.md`,
  `ROADMAP.md`, `COMPATIBILITY.md`), `MEMORY.md`, or the goal are made
  here — those are the wrap-up step after the last green phase
  (parent, per `M47_PLAN.md` §2).

---

## §7. Parent verification (independent, 2026-11-09 ~20:15–21:10 WIB)

Logs: `~/workspace/m47-logs/v-*.txt` (parent's own, sequential, idle VM).
Source spot-read: the CoW block in `computed.rs` (lines ~336–372) matches
the eval §3 code exactly; `custom_properties: Rc<HashMap<String, CssValue>>`
(computed.rs:33); `custom()` derefs the `Rc` (line 44); the `dump_style_map`
helper iterates through the deref (line ~871) — output unchanged, which is
what the M11 hash run proves. The only other `custom_properties` hit in the
tree is `veyra-css`'s parser (a different, raw-declaration struct — untouched).
`grep -rn "m47-1a\|m47-g0\|m47-audit\|m47_audit\|v47-check" crates/` = **0**
(checked before the gates and again after the timer removal).

**Battery (mine, first try, zero flakes):** default **867/0**, real-text
**887/0**, no-default **867/0**, stub **9/0**, paint **35/0**, bidi **36/0**,
devtools **106/0** — exact match with the builder on every suite (866/886/866
+ 1 new G3 test each). M11 style + geometry hashes ✓. Builds debug + release
exit 0, 0 warnings. Fuzz release **2000/2000, 0 panics, slowest 1,139 µs
(#1710)** — same slowest iteration as the builder's 896 µs; the delta is VM
timing noise on the same iteration.

**G0 reproduced by me:**
- `computed_styles` release, my own temporary `[v47-check]` timer at
  `Engine::computed_styles` (removed after, grep 0): 697.6 / 549.0 / 576.0 ms
  → **median 576 ms** vs the builder's 512 ms (573/491/512). Same ballpark;
  the 64 ms delta is VM noise, and both are far under the M45 1.83 s gate.
  The pre-fix same-session baseline (builder 1.291 s) is not re-measured
  here — the post-fix absolute (576 ms) plus the RSS drop below is the
  independent confirmation.
- RSS, my own run of `audit-rss-server.mjs` on the clean binary:
  start 15,800 kB; Wikipedia load 1 **178,280 kB**; load 2 **311,792 kB**
  (jump **+133.5 MB**); example.com after **312,120 kB** — essentially
  identical to the builder's 178.2 / 311.9 / 312.3 MB.
- Playwright goto Wikipedia release, 3 runs: 4,111 / 4,798 / 4,273 ms →
  **median 4,273 ms** (builder 4,446 ms; M46 parent median 4,952 ms).
  Title "Internet - Wikipedia", bodyChars 145,615 identical.

**G2 reproduced by me (release binary):** Gate 1 **8/8** (exact JSONs;
multitab n1:8/n2:14, delta +6 — the invariant); Gate 2 **18/18** (dom quad
[35,35,235,35,235,135,35,135], layout-metrics 800×600, screenshot 100×100);
early-DCL CDP `dclAtMs 42 vs navAtMs 3010`; early-DCL Playwright
`dclMs 3014 < loadMs 3041`; preload fixture css/js/png 22 ms vs DCL 129 ms
(overlap preserved; DCL is faster than the builder's 447 ms run because
this session's fixture loaded faster — the assertion is arrival < DCL,
which holds with margin); BiDi `puppeteer-contexts-bidi.mjs`
`{"ok":true}`. No stray servers (`ps aux | grep "[v]eyra"` empty).

**Two corrections/notes of my own:**
1. The audit's ~350 MB customs estimate is now measured: the live cost was
   **~242 MB** (~136 B/entry effective), not ~350 MB. The eval §5 states
   this honestly; the RSS gate is judged on the measured −242 MB, not on
   the plan's ~−330 MB expectation. The plan's estimate is superseded by
   measurement — do not cite 350 MB as the customs cost anywhere.
2. The builder's G3 test claim ("verified by design") is accepted with a
   caveat: the test guards the invariant but was not demonstrated to fail
   on a deliberately aliased implementation. The aliasing risk is real in
   design (a shared map + in-place mutation) but the fix never mutates a
   shared map — the code read above confirms the only mutation path is
   `map.insert` on a freshly cloned `map` owned by the new `Rc`. The
   guard stands as a tripwire, not as a demonstrated failure.

**DONE decision (parent): M47 Phase 1 DONE.** The customs CoW is the single
biggest memory win in Veyra's history (entries −99.53%, RSS −58%,
`computed_styles` −60% same-session), with zero regressions and both M11
hashes intact. The `values` maps (661,032 entries) are now the largest
remaining cost per the eval §6 observation — that is a future decision for
El, not part of Phases 2–4. Phase 2 (drop-before-compute, target: the
remaining +134 MB load-2 jump) spawns next, per the plan order.

---

## §7 (Phase 2). Parent verification (independent, 2026-11-09 ~21:30–22:00 WIB)

Logs: `~/workspace/m47-logs/v2-*.txt` (parent's own, sequential, idle VM).
Source spot-read: `BoaRuntime::release_document()` (runtime.rs:1041) matches
the eval §3 code exactly, including the doc comment recording the mechanism
(thread-local heap, ~175 native closures, `force_collect` proven ineffective);
both call sites confirmed — `drop_tab_js` (lib.rs:616, release before the
removed entry drops) and `setup_js_for` Phase 2 (lib.rs:892, release on the
removed old TabJs before the preserved fields move out); the four drops
confirmed in `computed_styles` (lib.rs:2087–2097: `style_map = None`,
snapshot clear via non-creating `get_mut`, `drop_tree()`, `clear_cache()`,
`compositor_dirty = true`) and `StyleEngine::compute` (computed.rs:591:
`cached = None` before `compute_map`). The tab-switch hazard fix
(`compositor_dirty` set in `computed_styles`) and the root-address-reuse
guard (`clear_cache` setting `dirty = true`) are in the code as described.
`grep -rn "v2-check\|m47-2\|m47_p2\|TEMP-AB-OFF" crates/` = **0**
(checked before the gates and again after the timer removal).

**Battery (mine, first try, zero flakes):** default **871/0**, real-text
**891/0**, no-default **871/0**, stub **9/0**, paint **36/0**, bidi **36/0**,
devtools **106/0** — exact match with the builder on every suite (867/887/867
+ 4 new tests). M11 style + geometry hashes ✓. Builds debug + release
exit 0, 0 warnings. Fuzz release **2000/2000, 0 panics, slowest 1,575 µs
(#1710)** — the builder's first-run #1462 @ 3,218 µs did NOT reproduce in
my run either; the usual #1710 is the slowest in both my run and the
builder's second run, consistent with a one-off scheduling hiccup.

**G0 reproduced by me:**
- RSS, my own run of `audit-rss-server.mjs` on the clean binary:
  start 15,588 kB; Wikipedia load 1 **177,888 kB**; load 2 **201,236 kB**
  (jump **+23.3 MB**); example.com after **201,380 kB** — essentially
  identical to the builder's 178,172 / 201,692 (+23.5 MB) / 202,024.
  The load-2 jump went +133.5 MB (Phase 1) → **+23.3 MB (−83%)**.
- `computed_styles` release, my own temporary `[v2-check]` timer at
  `Engine::computed_styles` (removed after, grep 0): 765.8 / 852.6 / 804.4 ms
  → **median 804 ms** vs the builder's 652 ms (675.2/504.6/652.3) and
  Phase 1's parent median 576 ms. **No regression established:** the
  cross-session spread (504–852 ms across the three sessions) swamps the
  difference, and the timed region now includes the `cached` free inside
  `compute()` — work Phase 1's measurement never did (the styles leaked
  via the Boa cycle then). Both numbers are 2.3× under the 1.83 s gate.
  The +228 ms vs Phase 1 is confounded by session variance, not proven —
  stated as such, not smoothed over.
- Playwright goto Wikipedia release, 3 runs: 4,290 / 4,601 / 4,913 ms →
  **median 4,601 ms** vs the builder's 4,586 ms — corroborated almost
  exactly. The +328 ms vs Phase 1's 4,273 ms matches the builder's
  interleaved A/B (+321 ms) within 7 ms, so the release cost is real
  (~7%) and is the price of freeing what previously leaked. Still 2.2×
  under the 10 s gate, and faster than M46's 4,952 ms.

**G2 reproduced by me (release binary):** Gate 1 **8/8** (exact JSONs;
multitab n1:7/n2:13, delta +6); Gate 2 **18/18**; early-DCL CDP
`dclAtMs 41 vs navAtMs 3018`; early-DCL Playwright `dclMs 3017 < loadMs 3055`;
preload fixture css/js/png 31/32/32 ms vs DCL 171 ms (overlap preserved);
BiDi `puppeteer-contexts-bidi.mjs` `{"ok":true}`. No stray servers (the
one `ps` hit during the gate run was my own shell's command line — the
known trap; a re-check shows 0).

**One caveat of my own:** I did NOT independently re-run the retention
probe, so the "old root went from 3 engine holders to 1" count is
builder-measured, not parent-reproduced. What I did reproduce is the
consequence that matters: the RSS jump collapse (+133.5 → +23.3 MB) and
the compute-phase behavior, which corroborate the mechanism (the Boa
cycle was the holder). The holder count itself stands as the builder's
probe result, recorded as such — Phase 4 starts from "one unknown holder"
on that evidence.

**DONE decision (parent): M47 Phase 2 DONE.** The four drops were
necessary but not sufficient — the real fix was `release_document()`,
and the investigation that found it (the drops not moving RSS at all,
then the bisection to Boa's thread-local heap) is the most valuable
part of this phase: it explains a whole class of "why doesn't dropping
free anything" that would have bitten every later phase. The residual
+23.3 MB jump is localized (new DOM + subresources, per the eval §4) and
is Phase 3's territory. Phase 3 (caps) spawns next, per the plan order.

---

## Phase 3 — Cap the unbounded caches

**Status: DONE by builder 2026-11-09 ~21:30–23:50 WIB. G0–G3 green
(builder-measured; parent verification in §7 — not yet written).**

### §1. Design

The audit (§0.6) + the architecture review (§5) found 4 of 5 caches
unbounded — only the HTTP cache has real eviction (FIFO, 100 entries /
~20 MiB per context) and only the loader has caps (64 resources /
5 MiB per resource / 32 MiB total per document). The caps below are
each justified by a measurement first (see §2), not by a round number
pulled from nowhere. Every cap is a **backstop**: it must never evict
the current document's entries, so the current document's rendering
is byte-identical to the uncapped build (M11 hashes are the proof).

- **ImageCache — byte cap 32 MiB, oldest-first, before batch 2.**
  Measured: Wikipedia decodes 42 images / 11,836,764 bytes (~11.3
  MiB) — 35% of the cap. The value matches the loader's 32 MiB
  per-document total. Eviction runs once per navigation, at the start
  of `load_images`, with the current document's own images (batch 2
  URLs) **protected**: evicting them would blank images on the page
  being loaded. `insert` itself never evicts (an insert that evicted
  would risk the current page). A single page's images may push the
  cache over the cap until the next navigation (display correctness
  wins); a single decoded image larger than the whole cap is still
  stored (the loader's 5 MiB encoded cap bounds the input). Eviction
  is the `MemoryCache` FIFO shape from veyra-net — no new scheme
  invented. The whole-map `ImageCache::entries()` / `sizes()`
  accessors were deleted (zero call sites in the tree; the per-context
  `entries_for` / `sizes_for` are the sanctioned view).
- **`fetched_sheets` / `script_sources` — per-context count 64 +
  bytes 32 MiB, oldest-first.** The caps are derived from the
  loader's own caps, so they can never evict the current document's
  entries: the loader refuses a 65th resource and refuses any load
  whose fetched bytes total over 32 MiB — a single loadable
  document's sheets (or scripts) are therefore at most 64 entries /
  32 MiB of source. The maps are now nested
  `HashMap<Context, CappedMap<Url, V>>` (new small generic
  `CappedMap` in engine-api, oldest-first at insert, caller-supplied
  byte size — the parsed `Stylesheet` does not know its source size,
  so source CSS/JS length is the accounting proxy, a lower bound on
  the parsed value's real size, documented at each call site). The
  M42 retain is kept EXACTLY as today (drop the whole per-context
  map = the same retain, plus its byte accounting). **Dispose
  clearing added:** `dispose_browser_context` closed the context's
  tabs and dropped its jar+cache but never cleared these two maps —
  a real leak (disposed contexts' memos stayed forever until
  `clear_data`); it now removes both maps.
- **CookieJar — count cap 1024 per jar (one jar per context).**
  Measured: Wikipedia sets 12 cookies in the default context. 1024
  is ~85× that — generous for a long session across many sites — and
  bounds a jar to ~0.3–0.4 MB (a cookie is a few hundred bytes at
  most). Chrome caps 180 per domain; 1024 total across all domains
  is the same order as a handful of heavy domains. Enforced in
  `store()` and `set()` after the push (both purge expired cookies
  first, so the length at eviction time is the live count).
  Oldest-first, like `MemoryCache`.
- **Tab history — keep HTML only for the last 20 entries.**
  Measured: Wikipedia's HTML is 1,142,843 bytes per entry; 20
  entries bound retained history HTML to ~22 MB worst-case for such
  pages (typical pages are far smaller: example.com 577 B, Hacker
  News 34 KB), while keeping 20 steps of back history. Implemented
  in `History::push` (entries older than the last 20 lose `html`;
  `len()` unaffected — the entries still exist with url/title).
  Back/forward for older entries fails HONESTLY: the existing
  `restore_entry` `None` arm sets `document = None` with the correct
  url/title — never a stale document. `go_back()` still returns
  `true` for a stripped entry (the entry existed); only the document
  is gone — a documented choice. `last_html` (one entry per tab,
  kept for reload) is deliberately untouched: bounded, and reload
  needs it.
- **No change: `loaded_resources` / paint images.** Phase 2's
  §6 suspects were both refuted before implementation (see §2):
  `loaded_resources` is cleared at the start of `load_subresources`
  on the resources path, and `PaintEngine::set_images` REPLACES
  `self.images` per navigation. No cap was added where the code
  already bounds the structure.
- No new threads, no `unsafe`, no new dependencies. No semantic
  change to the cascade or to navigation behavior.

### §2. Measurements (before the fix)

Temporary `[m47-3]` diagnostic in `Engine::load_html` (end) +
`[m47-3]` timer in `computed_styles` (both removed after — grep 0),
plus a permanent `History::html_bytes()` accessor (already added in
the audit). Release, idle VM, same session for pre/post. Fixture:
`~/workspace/m47-logs/wiki.html` (1,142,843 bytes) for the CLI runs;
live sites for the server runs. Diagnostic script
`~/workspace/m47-logs/3-rss-5nav.mjs` (Wiki → example → Wiki → HN →
example, 1.5 s sleeps).

**Pre-fix computed_styles (CLI, release, 3 runs): 879.5 / 1,015.2 /
918.6 ms → median 918.6 ms.** (Phase 2's parent median was 804 ms —
session variance; the honest comparison is same-session pre/post.)

**Pre-fix Playwright goto Wikipedia (release, 3 runs): 3,951 /
4,557 / 4,697 ms → median 4,557 ms.** (Phase 2 parent median
4,601 ms — same ballpark. bodyChars 145,615/145,616, the known
1-char page drift.)

**Pre-fix per-load structure sizes (Wikipedia, CLI one-shot):**
`fetched_sheets=2 script_sources=1 loaded_res=45 imgcache=42
imgcache_bytes=11,836,764 http_cache=(53, 2,649,444) cookies=12
hist_len=2 hist_html_bytes=1,142,843`, VmRSS ~175.5–175.9 MB.

**Pre-fix 5-nav RSS (run 1):** start 15,796 → wiki-1 176,904 →
example 177,052 → wiki-2 201,948 → HN 201,960 → example 202,024 kB.
(Run 2: 177,608 / 177,748 / 201,540 / 201,552 / 201,616.) **Load-1→
load-2 jump: +25.0 MB** (Phase 2 measured +23.3 MB — same
phenomenon, session variance).

**Pre-fix per-load structure sizes (5-nav, run 1):**

| load | fetched_sheets | script_sources | loaded_res | imgcache | imgcache_bytes | http_cache | cookies | hist_html_bytes |
|---|---|---|---|---|---|---|---|---|
| wiki-1 | 2 | 1 | 45 | 42 | 11,836,764 | (53, 2.65 MB) | 12 | 1,142,843 |
| example | 0 | 1 | 1 | 42 | 11,836,764 | (55, 2.65 MB) | 12 | 1,143,420 |
| wiki-2 | 2 | 1 | 45 | 42 | 11,836,764 | (55, 2.65 MB) | 12 | 2,286,263 |
| HN | 1 | 1 | 3 | 43 | 11,836,768 | (60, 2.70 MB) | 12 | 2,320,247 |
| example | 0 | 1 | 1 | 43 | 11,836,768 | (60, 2.70 MB) | 12 | 2,320,824 |

Readings from this table (all code-checked first, then measured):

- **`loaded_resources` does NOT accumulate — Phase 2's suspicion
  REFUTED by measurement.** 45→1→45→3→1: it is cleared at the
  start of `load_subresources` (lib.rs:2657) on the resources path;
  `run_scripts` extends it with module resources after. No cap
  needed.
- **Image cache / paint images do NOT accumulate — Phase 2's
  suspicion REFUTED.** `imgcache` is flat on the same URLs (keyed
  replace, 42→43 only when HN adds one new image); bytes flat at
  11,836,764. `PaintEngine::set_images` REPLACES `self.images`
  (paint.rs:76–77) — paint images cannot accumulate across
  navigations. The cap is still warranted: the cache is flat HERE
  only because the same 42 URLs recur; distinct image URLs across a
  long session would grow it without bound.
- **Sheets/scripts do NOT accumulate within a context** (the M42
  retain clears the active context's memos per navigation) — but a
  DISPOSED context's memos leaked (code-read, §1): nothing cleared
  them. That is the one real leak in this group, fixed by the
  dispose-clearing.
- **The only growing structure in the 5-nav sequence is history
  HTML: +1.1 MB per Wikipedia navigation** (1,142,843 → 2,286,263
  → 2,320,824). At 100 Wikipedia navigations that is 114 MB of
  retained source — the cap's target.
- **The load-2 jump (+25.0 MB) is NOT these structures** — they are
  flat between wiki-1 and wiki-2 except history (+1.1 MB). It is the
  Phase 2 residual (new DOM + subresource transient + glibc HWM).
  Phase 3's caps bound long-session growth; they were never expected
  to move this jump much. Stated here so nobody misreads the G0
  numbers as a failure.
- **example.com mystery solved by measurement:** the live
  example.com page now includes `<script src=/s.js></script>`
  (verified by curl 2026-11-09 evening; s.js = 1,963 bytes, 200) —
  that is the 1 script + 1 loaded resource on example.com loads.
- **Sheet/script source bytes (measured post-fix; same values
  pre-fix by construction — the caps don't change what is fetched):
  Wikipedia sheets 219,961 bytes** (2 sheets: site.styles 6,881 +
  the big bundle ~213,080), **scripts 71,210** (startup.js);
  example.com script 1,963; HN sheet 7,456 + script 5,217. All far
  below the 32 MiB byte cap — the caps are backstops, not bindings,
  on real pages.

**Loader caps verified (loader.rs:262–264, the derivation base for
the sheet/script caps): 64 resources/doc, 5 MiB/resource, 32 MiB
total** — enforced at loader.rs:348/351/376/456/608/613.

### §3. Implementation

Files changed (all in `crates/`):

- **`veyra-resource/src/cache.rs` — ImageCache cap.** `order:
  VecDeque<(String, String)>` (insertion order, oldest first) +
  `bytes: usize` (sum of `rgba.len()`) alongside the map.
  `insert` is replace-aware (subtracts the old image's bytes,
  removes the old order entry — no double-count, no phantom order
  entry). `evict_except(&protected, max_bytes)` evicts
  oldest-first until `bytes <= max_bytes`, never touching a
  protected key; `bytes()` accessor; `clear()` resets all three.
  `entries()` / `sizes()` (whole-map clones) DELETED — zero call
  sites in the tree. `IMAGE_CACHE_MAX_BYTES = 32 MiB` const,
  exported from `veyra-resource/src/lib.rs`.
- **`veyra-engine-api/src/capped.rs` — NEW.** Generic `CappedMap<K,
  V>` (insertion-ordered `Vec`, oldest-first eviction at insert,
  caller-supplied byte size, oversize single value never stored —
  the `MemoryCache::put` rule). Constants
  `MAX_CACHED_ENTRIES_PER_CONTEXT = 64` /
  `MAX_CACHED_BYTES_PER_CONTEXT = 32 MiB` with the loader-cap
  derivation in the doc comment.
- **`veyra-engine-api/src/lib.rs` — wiring.** `mod capped;`
  Fields are now `HashMap<String, CappedMap<String, Stylesheet>>`
  / `HashMap<String, CappedMap<String, String>>`. `computed_styles`
  External lookup: nested `get(&ctx).and_then(|m| m.get(&url))`.
  `run_scripts` collect: the active context's map `iter()`.
  `load_subresources` retain → `remove(&active_ctx)` on both maps
  (same M42 behavior, plus the map's byte accounting drops with
  it); batch-1 inserts go through `entry().or_insert_with(CappedMap::new(...)).insert(url, value, source_len)`.
  `load_images`: `evict_except(&batch2_urls, IMAGE_CACHE_MAX_BYTES)`
  before `fetch_many_logged(&batch2)`. `dispose_browser_context`:
  `fetched_sheets.remove(id)` + `script_sources.remove(id)` (the
  leak fix). New public diagnostics `cached_sheet_count()` /
  `cached_script_count()` / `cached_sheet_bytes()` /
  `cached_script_bytes()` (the byte accessors exist so the caps
  stay observable without temporary instrumentation — and so
  `CappedMap::bytes` has a production caller). `clear_data` unchanged
  (outer `.clear()` still works).
- **`veyra-net/src/cookies.rs` — CookieJar cap.**
  `MAX_COOKIES_PER_JAR = 1024`; `enforce_cap()` (oldest-first
  `remove(0)` while over) called at the end of `set()` and
  `store()`, after the existing `purge_expired()` + replace.
- **`veyra-core/src/history.rs` — history cap.**
  `MAX_HISTORY_HTML_ENTRIES = 20`; `push()` strips `html` for
  entries older than the last 20. Also corrected the stale
  `HistoryEntry` doc comment (it claimed network entries have
  `html: None` — the audit proved `Tab::load_html` stores the full
  HTML for EVERY navigation, which is exactly why the cap exists).
- **`veyra-core/src/browser.rs`** — one test (go-back honest
  failure; see §4).
- **`veyra-net/src/client.rs` — drive-by, one word.** The M46 fork
  test imported `TcpStream` without using it; the warning surfaced
  when my cookies.rs change recompiled the veyra-net lib-test
  target. Removed the unused import (test-only, no behavior change).

**G3 tests added (10 total):**

| Test | Where | Pins |
|---|---|---|
| `evict_except_oldest_first_and_replace_keeps_bytes_exact` | veyra-resource cache | oldest-first eviction; replace keeps one order entry + exact bytes |
| `evict_except_never_evicts_protected` | veyra-resource cache | protected entries never evicted; all-protected cache may exceed the cap |
| `capped_map_evicts_oldest_by_count` | engine-api capped | count eviction, oldest-first |
| `capped_map_evicts_oldest_by_bytes_and_replace_keeps_one` | engine-api capped | byte eviction; replace keeps one entry with the new size |
| `capped_map_refuses_oversize_single_value` | engine-api capped | oversize single value never stored |
| `capped_map_iter_is_insertion_ordered` | engine-api capped | iteration order (the order `run_scripts` collects in) |
| `dispose_clears_context_sheet_and_script_memos` | engine-api tests/contexts.rs | personal page (1 sheet + 1 script) → dispose → both counts 0; fresh context starts empty |
| `jar_caps_at_max_cookies_oldest_first` | veyra-net cookies | 1025 stores → 1024, oldest gone, newest present; same via `set()`; replace doesn't grow the jar |
| `html_kept_only_for_last_n_entries` | veyra-core history | 21 pushes → len 21, `html_bytes` = 20×100, first entry stripped (url/title intact), newest kept |
| `go_back_past_history_html_cap_is_honest_not_stale` | veyra-core browser | 21 data-URL navigations → back 20 → document `None`, url/title correct; forward 20 → document restores |

**Not done (deliberate):** the `values` maps (661,032 entries) are
untouched — own audit + El's pick. The M42 retain's same-context
sibling-tab sheet loss (see §6) is NOT fixed here. No decoded-image
dimension cap (see §5).

### §4. Gates (all builder-measured, sequential, idle VM)

**G0 — sizes, RSS, timings (same session, pre vs post):**

- `computed_styles` release median: **pre 918.6 ms → post 801.6 ms**
  (801.6 / 828.6 / 776.0). No regression — improved by ~117 ms,
  within session noise.
- Playwright goto Wikipedia release median: **pre 4,557 ms → post
  4,761 ms** (4,761 / 4,703 / 4,891). +4.5% — within the session's
  own spread (pre-fix runs spanned 3,951–4,697 ms); **no regression
  established.** Final-binary smoke goto (after temp removal):
  3,977 ms.
- 5-nav RSS post-fix: start 15,696 → wiki-1 177,388 → example
  178,172 → wiki-2 201,952 → HN 202,148 → example 202,220 kB.
  **Load-1→load-2 jump: +24.6 MB** (pre +25.0 MB) — essentially
  unchanged, as predicted in §2 (the caps bound long-session growth,
  not this jump).
- **25-nav run (new diagnostic `~/workspace/m47-logs/3-rss-25nav.mjs`,
  25× Wikipedia in one tab): `hist_html_bytes` FROZEN at 22,856,860
  (= exactly 20 × 1,142,843) for the last 3 loads while `hist_len`
  grew 25→26→27 — the cap plateaus, the entries still exist.**
  RSS flat at 259,016 kB for the last 5 loads (wiki-19/20: 256,636;
  wiki-21+: 259,016). All per-structure sizes in the [m47-3] lines
  identical to pre-fix (sheets 2 / 219,961 B, scripts 1 / 71,210 B,
  imgcache 42 / 11,836,764 B, cookies 12) — the caps don't bind on a
  single Wikipedia load, by design. Honest note: RSS still grows
  ~202 → ~259 MB across the 25 navigations before plateauing —
  that is the per-navigation residual (new DOM + glibc HWM), not
  one of the capped structures; it flattens at the end, consistent
  with the audit's HWM conclusion.
- All temp `[m47-3]` instrumentation removed after the gates;
  `grep -rn "m47-3" crates/` = 0 (checked before AND after the
  gates). Debug + release rebuilt clean, **0 warnings** in both
  (after adding the `cached_*_bytes` accessors — see §5).

**G1 — battery (first try except the one known flake, §5):**

| Suite | Result | Baseline | Delta |
|---|---|---|---|
| default | **881** | 871 | +10 new tests |
| real-text | **901** | 891 | +10 new tests |
| no-default | **881** | 871 | +10 new tests |
| stub (`-p veyra-js --no-default-features`) | **9** | 9 | 0 |
| paint (`-p veyra-paint`) | **36** | 36 | 0 |
| bidi (`-p veyra-bidi`) | **36** | 36 | 0 |
| devtools (`-p veyra-devtools`) | **106** | 106 | 0 |
| M11 style hash | ok | — | — |
| M11 geometry hash | ok | — | — |
| fuzz 2000/2000, seed 42 | **0 panics** | — | run 1 slowest 7,239 µs (#1439), run 2 slowest 2,052 µs (#1176) |

Logs: `~/workspace/m47-logs/3-battery-*.txt`, `3-fuzz.txt`.

**G2 — gates, all green, first try, zero flakes:**

- **Gate 1 (8/8):** dom-mo (`"Target text"`, liCount 3, box
  200×100), stable (rect 0,0,200,100), click (`"5"`), keyboard
  (`"!Efan"`), network (`ok`), touch (5/4/3, last 100,50,0),
  multitab (markers isolated, n1:9/n2:15 — delta +6, the invariant),
  contexts (`ok`). Log `3-gate1.txt`.
- **Gate 2 (18/18):** all raw-CDP scripts `{"ok":true}`, including
  cdp-contexts (7 steps) and cdp-dom (backendNodeId 8, quad
  [35,35,235,35,235,135,35,135], 230×130). Log `3-gate2.txt`.
- **Gate 3 BiDi:** `puppeteer-contexts-bidi.mjs` → `{"ok":true}`
  (4 steps).
- **Early-DCL:** `cdp-early-dcl` → `{"ok":true,"dclAtMs":41,
  "navAtMs":3030,"loadFiredAtMs":3031,"frameNavigatedAtMs":41}` ;
  `playwright-early-dcl` → `{"ok":true,"dclMs":3034,"loadMs":3216}`
  (ordering holds).
- **Preload:** `cdp-preload` → `{"ok":true,"cssArrivedMs":79,
  "jsArrivedMs":79,"pngArrivedMs":79,"dclAtMs":786,"navAtMs":5943}`
  (overlap ~707 ms).
- **Final-binary smoke (after temp removal + clean rebuild):**
  8/8 Gate 1 + cdp-contexts green, goto release 3,977 ms.
- No stray servers (`ps aux | grep "[v]eyra"` — only my own shell).

**G3 — new tests:** the 10 tests in §3 all pass (visible in the
default battery log). The dispose test additionally proves the
M42-isolation path still works end-to-end (personal page in a
non-default context, cookie-personalized sheet + script).

### §5. Limitations (honest, not regressions)

1. **The +24.6 MB load-1→load-2 jump is essentially unchanged**
   (pre +25.0 MB). The caps were never expected to move it — it is
   the Phase 2 residual (new DOM + subresource transient + glibc
   HWM). The 25-nav run shows RSS still grows ~202 → ~259 MB
   across 25 navigations before plateauing. Phase 3 bounds
   long-session growth; the per-navigation residual is Phase 4's
   territory (root holder) and the values-map audit's.
2. **Eviction never triggers on a single Wikipedia load** (11.3 MiB
   < 32 MiB; 2 sheets / 1 script < 64). The caps are backstops,
   proven by unit tests + the 25-nav history plateau — not by a
   Wikipedia eviction event. A page that actually exceeds a cap in
   the wild (e.g. >32 MiB decoded images) was not measured.
3. **ImageCache eviction is before-batch-2 only.** A single page's
   images can push bytes over the cap until the next navigation
   (display correctness wins). A single decoded image larger than
   the cap is kept (loader's 5 MiB encoded cap is the only input
   bound; there is **no decoded-dimension cap** — a decode-bomb
   gap, pre-existing, not fixed in Phase 3).
4. **Sheet/script byte accounting uses source length** — a lower
   bound on the parsed `Stylesheet`'s real size. The caps are
   therefore conservative in the safe direction (they trigger no
   earlier than the real size would).
5. **Real-text first run: 1 FAILED** — `text::tests::measurer_counters_add_up`
   (veyra-layout, real-text only). This is the KNOWN pre-existing
   probe-counter race flake (listed in the project notes): isolated
   re-run 3/3 green, full battery re-run 901 green. Not a
   regression, not retried silently — recorded here.
6. **Fuzz run 1 slowest 7,239 µs (#1439)** vs the usual ~1–2 ms.
   Did NOT reproduce (run 2: 2,052 µs, #1176) — same class as
   Phase 2's one-off 3,218 µs (#1462): a scheduling hiccup, not a
   regression.
7. **Real-text battery shows 1 pre-existing warning** (veyra-paint
   tests/raster.rs:241 `unused_mut` — the known blemish; counted
   twice in my grep because cargo prints the warning + the summary
   line). Not mine — I touched no paint code. The default
   debug/release builds are 0 warnings.
8. **Two of my own mistakes, fixed in the open:** (a) my CookieJar
   test borrowed `&str`s from a temporary `jar.list()` — a
   compile error (E0716), fixed by binding the list first; (b)
   after removing the `[m47-3]` diagnostic, `CappedMap::bytes`
   had no production caller (dead-code warning) — fixed by adding
   the `cached_sheet_bytes()` / `cached_script_bytes()` accessors
   instead of deleting the method, so the byte caps stay observable.
9. **History cap choice:** `go_back()` still returns `true` for a
   stripped entry (the entry existed); only the document is gone.
   A caller that treats `true` as "the page is back" will see a
   title-only tab — that is the honest state, documented in §1.
10. **CookieJar cap is total per context, not per domain** (Chrome:
    180/domain). A context with 6 heavy domains × 180 cookies would
    evict; 1024 was chosen as the same order of magnitude, not as
    Chrome parity.

### §6. Follow-ups

- **Phase 4** (one unknown old-root holder; plan §1 Phase 4) — the
  next step in the program order.
- **The `values` maps (661,032 entries)** — still the biggest
  single-structure cost; needs its own audit + El's pick. NOT
  folded into Phase 3.
- **Multi-tab same-context external-sheet loss on tab switch**
  (code-read finding, Phase 3): the M42 retain wipes the ACTIVE
  context's sheets on every navigation — so tab A loads page 1,
  tab B (same context) loads page 2 → A's sheets are gone;
  switching back to A recomputes styles and the missing sheet is
  skipped. Relaxing the retain would fix that AND make the
  sheet/script caps load-bearing — but it changes
  staleness/navigation behavior, so it needs its own decision. Do
  NOT fix silently inside a later phase.
- **304 revalidation (~1.1 s in batch 2, M46 finding)** — heuristic
  freshness (Chrome-style 10%-of-age) or sharing the connection
  pool with the main client. Unchanged by Phase 3 (the preload's
  entries are still stored-but-stale; batch 2 still pays the
  conditional GETs).
- **Decoded-image dimension cap / decode-bomb gap** — no limit in
  decode today; the loader's 5 MiB encoded cap is the only bound.
  A cap on decoded pixels (e.g. `MAX_DECODED_PIXELS` is already a
  const — check whether decode enforces it) belongs to a future
  hardening step, not to this phase.
- **Cap-trigger coverage:** no measured page yet exceeds the 32 MiB
  image cap or the 64-entry sheet/script caps in the wild. If a
  future probe finds one, the eviction paths (unit-tested) get
  their first live exercise — re-measure then.

## §7 (Phase 3). Parent verification (independent, 2026-11-09 ~22:52–23:30 WIB)

**Verdict: M47 Phase 3 DONE.** Every cap the builder claimed is
present in the code I read, the battery matches the builder exactly
(first try, zero flakes in my run), the 25-nav plateau reproduces,
and the history cap's headline number is now parent-measured, not
just builder-measured. The load-1→load-2 jump does not move
(+23.4 MB vs Phase 2's +23.3 MB) — as the builder predicted in §2,
the caps bound long-session growth, not this jump.

### What I checked

- **Temp instrumentation: gone.** `grep -rn "m47-3|m47_p3"
  crates/` = 0 before the gates and 0 after my own timer work
  (below). My own temporary pieces — a `[v3-check]` timer pair in
  `Engine::computed_styles` and a temporary `v3_check.rs`
  integration test — were both removed; grep 0 verified after each
  removal.
- **Builds:** debug + release exit 0, **0 warnings** in both
  (final rebuild after temp removal).
- **Battery (first try, zero flakes):** default **881/0**,
  real-text **901/0**, no-default **881/0**, stub **9/0**, paint
  **36/0**, bidi **36/0**, devtools **106/0** — an exact match with
  the builder on every suite. The builder's real-text flake
  (`measurer_counters_add_up`, the documented probe-counter race)
  did NOT reproduce in my run.
- **M11 hashes:** style + geometry both ok.
- **Fuzz:** release 2000/2000, 0 panics, slowest 1,476 µs (#1710).
- **Code reads (all matched the eval):** `dispose_browser_context`
  removes `fetched_sheets` + `script_sources` for the disposed id
  (lib.rs:693); `History::push` strips `html` older than the last
  20 (history.rs:51); `evict_except` is called in `load_images`
  before batch 2 (lib.rs:2840); cap constants exist where the eval
  says (`IMAGE_CACHE_MAX_BYTES`, `MAX_CACHED_ENTRIES_PER_CONTEXT =
  64`, `MAX_COOKIES_PER_JAR = 1024`, `MAX_HISTORY_HTML_ENTRIES =
  20`); the whole-map `ImageCache::entries()` / `sizes()` are gone
  (zero call sites).

### RSS — 25-nav plateau reproduced (my own run)

Ran the builder's `~/workspace/m47-logs/3-rss-25nav.mjs` myself
(release devtools server, 25× Wikipedia in one tab):

- start 15,864 kB; wiki-1 **178,016**; wiki-2 **201,384**
  (jump **+23.4 MB** — Phase 2 parent: +23.3 MB, builder: +24.6 MB;
  all three agree the jump is unchanged).
- wiki-21…wiki-25: **257,636 kB flat for the last 5 loads**
  (builder: flat at 259,016 — same shape, 1.4 MB session delta).
- The climb 178 → 258 MB across the 25 navigations is the
  per-navigation residual (new DOM + glibc HWM), not one of the
  capped structures — the flat tail is the plateau.

### History cap — headline number parent-reproduced

The builder's `[m47-3]` diagnostic was already removed when I ran
the 25-nav script, so its `hist_html_bytes` lines were not
available from the server. I reproduced the number directly with a
temporary in-crate test (deleted after): 25 loads of the Wikipedia
fixture (1,142,843 bytes) through `Engine::load_html`:

- load 1: `hist_len=2 hist_html_bytes=1,142,843`
- load 20: `hist_len=21 hist_html_bytes=22,856,860`
- load 21: `hist_len=22 hist_html_bytes=22,856,860`
- load 25: `hist_len=26 hist_html_bytes=22,856,860`

**`hist_html_bytes` frozen at exactly 22,856,860 = 20 × 1,142,843
while `hist_len` keeps growing** — the builder's number, now
measured by me too. (Their server run showed hist_len 25→26→27
for the last 3 loads; mine shows 21→22→26 — the one-entry offset
is the server tab's pre-existing blank entry, not a discrepancy.)

### computed_styles — my number differs from the builder's, and
the discrepancy is addressed, not smoothed over

- Builder (same-session pre/post): 918.6 → **801.6 ms**.
- Mine (temporary `[v3-check]` timer, CLI navigate, release):
  compute-only 144–156 ms, **whole-method 165–180 ms over 6 idle
  runs (median 172 ms)** — whole-method = the same placement the
  builder's timer most plausibly used.
- **My own goto ×3 (release): 4,508 / 4,133 / 4,815 ms → median
  4,508 ms** (Phase 2 parent: 4,601 ms; builder post-fix:
  4,761 ms) — no regression, and the goto numbers agree across
  sessions to within ~5%.
- I tested the mechanism directly: with **one busy core** running
  alongside the CLI navigate, compute-only rose to 226–355 ms and
  whole-method to 251–385 ms (up to ~2.3×) while goto barely
  moved — this timer is CPU-bound and the goto is network-bound,
  so session CPU load inflates exactly this number and almost
  nothing else. The builder's session load cannot be
  reconstructed, so I cannot prove their 801.6 ms was contention —
  but the direction and the mechanism are measured, and the
  builder's own same-session pre→post (918.6 → 801.6) shows no
  regression either. **The gate criterion is no-regression vs
  Phase 2's parent median 804 ms; 172 ms passes it by a wide
  margin, and both sessions agree on the verdict.** What this
  episode establishes as a standing rule: **cross-session absolute
  comparisons of this CPU-bound timer are unreliable** — only
  same-session pre/post (or the goto, which is stable across
  sessions) may be quoted as a comparison. I will not cite 172 ms
  as "Phase 3 made style 4.6× faster" — that would be the same
  error in the other direction.

### Gates (final binary, after temp removal)

- **Gate 1: 8/8**, exact JSONs (multitab n1:9/n2:15, delta +6).
- **Gate 2: 18/18**, including cdp-contexts (7 steps).
- **Gate 3 BiDi:** `puppeteer-contexts-bidi` → `{"ok":true}`.
- **Early-DCL:** CDP dclAtMs 42 vs navAtMs 3,040; Playwright
  dclMs 3,049 < loadMs 3,318.
- **Preload:** css/js/png 93 ms vs DCL 1,092 ms (~999 ms overlap).
- No stray servers after the gates (see the process note below).

### Caveats (recorded, not hidden)

1. **The 5-nav per-structure table (§2) is builder-measured.**
   I did not independently reproduce the per-load sheet/script/
   imgcache/cookie counts — they came from the removed `[m47-3]`
   diagnostic. What I reproduced end-to-end is the consequence
   that matters: the 25-nav RSS plateau + the frozen history
   bytes. The table's readings (loaded_resources cleared per
   navigation, image cache flat on recurring URLs) are consistent
   with the code I read (`load_subresources` clears at lib.rs:2657
   per the eval; `set_images` replaces per navigation).
2. **Eviction never triggers on Wikipedia** (11.3 MiB < 32 MiB;
   2 sheets / 1 script < 64) — same as the builder's §5. The caps
   are proven by the 10 unit tests (all in the battery) + the
   25-nav history plateau, not by a live eviction event.
3. **The §6 multi-tab same-context sheet-loss finding is real
   and stays open.** The M42 retain wipes the active context's
   sheets on every navigation, so tab B's navigation can drop tab
   A's external sheets. Relaxing the retain changes staleness
   behavior — it needs its own decision, correctly not folded into
   this phase or the next.
4. **Parent process note (my own mistake):** during the
   contention experiment I ran a bare `while :; do :; done &`
   busy loop; the exec session hit an output-drain timeout and
   the loop's shell (PID 76676) stayed alive burning a core after
   the command returned. I found it with `ps`, killed it by exact
   PID, and re-verified 0 strays + a clean top. Lesson: never run
   an unbounded busy loop in an exec call — use `timeout` or a
   self-terminating loop, and always `ps`-check after a drain
   timeout. No gate or timing run happened while it was alive
   except the two contention runs themselves (which was the point).

### DONE decision

**M47 Phase 3 DONE.** The four unbounded caches are now capped
with measured backstops (32 MiB images, 64 + 32 MiB per-context
sheets/scripts, 1,024 cookies/jar, last-20 history HTML), the one
real leak in the group (disposed contexts' sheet/script memos) is
fixed, the two Phase 2 suspects are refuted by measurement, and
the 25-nav session plateaus instead of growing ~1.1 MB per
Wikipedia navigation forever. Nothing regressed: battery,
hashes, fuzz, and all 8 + 18 + BiDi + early-DCL + preload gates
green on the final binary. Next: **Phase 4** (one unknown
old-root holder).

## Phase 4 — Collect the dead realm (the last old-root holder)

**Status: DONE by builder 2026-11-09 ~23:30 WIB – 2026-11-10 ~00:25 WIB.
G0–G3 green (builder-measured; parent verification in §7 — not yet
written).**

### §1. Design

Starting position: after Phase 2's `release_document()`, the old
document root had exactly **one unknown engine holder** left after a
navigation (Phase 2 probe: root count 2 after `setup_js_for` = the
probe's own handle + 1; `html1_counts=(4,2,2)` pre-Phase-2). The
audit's elimination list had already ruled out the JS
runtime/HostState/hooks/DomRegistry (mostly), the TabJs map, style
maps, layout tree/display list/layers, NetworkLog, tab/global
history, HTTP cache, and image cache. The plan's remaining prime
suspects were ParseOutput contents, Document clones in Browser/Tab,
`Engine::fallback_tree`, the preload handle/thread, and
`navigation_hook`.

The identification method was the same probe-and-bisect discipline
as Phases 1–2: recreate the retention probe as a temporary in-crate
test, reproduce the "1 unknown holder" baseline first, then use a
forced Boa GC collection as the decisive test — if the holder is a
Boa heap object in a dead realm, `force_collect()` frees it; if it
is a Rust-side strong reference, the count does not move. A
JS-free control path (load 1 full, loads 2–5 without any JS
runtime replacement) distinguishes a dead-realm holder from a
live-realm one.

The fix follows directly from the identification: run a full Boa
heap collection **after** the old runtime is dropped, at both
`js_runtimes` removal sites (`setup_js_for` Phase 2 and
`drop_tab_js`). The collection must run after the drop, not inside
`release_document()`: a live `Context` roots its own realm, so
collecting while the old runtime is still alive collects nothing.
No narrower fix works: clearing `global.document` /
`__veyra_refs` would only unroot the wrapper — the free still
needs a GC cycle — and reaching into a heap object's native data
from Rust is fragile Boa-internals work. `boa_gc::force_collect()`
is the public API (boa_gc 0.22, already a direct `js`-gated
dependency of veyra-js); no new dependency, no new thread, no
`unsafe`.

### §2. Measurements (before the fix — the identification)

Probe: temporary in-crate test `m47_audit4.rs` (deleted after use),
Wikipedia fixture `~/workspace/m47-logs/wiki.html` (1,142,843
bytes), 5 loads, `Rc::strong_count` of the old root / `<html>` /
three style Rcs. Two runs, identical.

**Path A — full `load_html` (JS on):**

| step | rss (kB) | root | html | styles |
|---|---|---|---|---|
| load 1 | 157,904 | 5 | 4 | (4,4,4) |
| load 2 | 169,368 | **2** | 2 | (1,1,1) |
| load 2 + force_gc | 169,432 | **1** | 2 | (1,1,1) |
| load 3 / 4 / 5 | 178,228 / 187,500 / 196,272 | 1 | 2 | (1,1,1) |
| load 5 + drop probe's root handle | 196,272 | 0 | **1** | (1,1,1) |

Load 1 reproduces the audit baseline exactly (5/4/(4,4,4)). Load 2
reproduces the "1 unknown holder" (root 2, styles already
probe-only — Phase 2 holds). The forced collection drops root
2 → 1: **the holder is a Boa heap object in a dead realm**. It
stays at 1 through loads 3–5. The `<html>` count reaches 1 only
once the probe's own root handle is dropped — the root's children
vec holds `<html>` strongly as long as the root itself is alive,
so html = 1 after the drop is the proof that `<html>` has no
engine holder besides the root (the task's criterion, read
correctly).

**Path B — load 1 full, loads 2–5 JS-free (control):**

| step | rss (kB) | root | html | styles |
|---|---|---|---|---|
| load 1 | 292,136 | 5 | 4 | (4,4,4) |
| load 2–5 jsfree | 306,288 → 323,040 | **4** | 2 | (1,1,1) |
| load 5 + force_gc | 323,040 | **4** | 2 | (1,1,1) |
| load 5 + drop probe's root handle | 323,040 | 0 | **2** | (1,1,1) |

The control validates the experiment: the old runtime is never
removed on the JS-free path, so its realm is still live and
`global.document` still roots the wrapper — `force_collect()`
correctly collects nothing (root stays 4 = probe + `document_root`
in HostState + hit-test hook's `hit_root` + the live wrapper), and
html stays 2 after the probe's root handle is dropped (the
engine-held root keeps it).

**The holder, identified:** the old realm's `document` wrapper.
`install_globals` (veyra-js bindings.rs:4768) EAGERLY wraps the
document root — `wrap_node(&doc_root, ...)` creates a JS object
whose native data is `NodeData { node: node.clone() }`
(bindings.rs:880–920), stored in the `__veyra_refs` wrapper cache
and set as the global `document` (bindings.rs:4882–4890). That
wrapper is reachable from the dead realm's global object, so it
survives the `Context` drop: Boa's GC heap is thread-local, a
`Context` holds no heap, and dropping it frees none of its
objects — only a collection frees them. Phase 2's
`release_document()` broke the Rust-side cycle (which is why
`force_collect()` was proven ineffective there — the cycle was
still rooted through HostState); here the cycle is already broken,
so the wrapper is plain garbage and the collection frees it.
This also explains why the audit's JS-free probe reproduced the
counts: its load sequence had JS on load 1, so the OLD runtime's
heap residue held the root.

**Direct cost of the collection** (temporary `[m47-4]` timer in
`setup_js_for`, release server, 3 runs): blank realm 0.96 / 0.83
ms, first Wikipedia realm 1.80 / 1.76 ms, second Wikipedia realm
3.81 / 3.12 / 2.62 ms. **0.8–3.8 ms per navigation** — the
collection is not a cost center.

**Pre-fix baselines (same session, release):** RSS
(audit-rss-server.mjs) start 15,308 kB; wiki-1 177,584; wiki-2
201,184 (**jump +23.6 MB**); example.com 201,384. Playwright
goto Wikipedia median 4,389 ms (4,389 / 4,108 / 4,551).
`computed_styles` whole-method (temporary timer, CLI navigate)
median 168.9 ms (173.0 / 168.9 / 167.0).

### §3. Implementation

Changed files: `crates/veyra-js/src/lib.rs`,
`crates/veyra-engine-api/src/lib.rs`,
`crates/veyra-engine-api/tests/m47_phase4.rs` (new).

- **New public API — `veyra_js::force_collect()`** (veyra-js
  lib.rs:87). One line under `#[cfg(feature = "js")]`
  (`boa_gc::force_collect()`), no-op in the stub build. Its doc
  comment records the full mechanism: thread-local heap, the
  `document` wrapper as the last holder, call-after-drop.
- **`setup_js_for` Phase 2** (engine-api lib.rs:943): a
  `released_old_runtime` flag is set when the removed TabJs had a
  runtime; after the match (the old `TabJs` drops at the end of
  the match arm) the collection runs. Only when an old runtime was
  actually released — the first load collects nothing.
- **`drop_tab_js`** (engine-api lib.rs:643): the same release +
  collect, same bug class on tab close (`tab` drops at the end of
  the if-let; the collection runs after it). `close_tab` and
  `dispose_browser_context` both funnel through here.
- Deliberately NOT done: no collection inside
  `release_document()` (the `Context` is still alive there — it
  would collect nothing); no change to `VeyraModuleLoader` (frees
  fully on drop, Phase 2); no clearing of `global.document` /
  `__veyra_refs` (unroots only, does not free); no per-navigation
  collection when there is no old runtime. The two `remove` sites
  above are the only `js_runtimes` removal sites in the tree
  (`clear_data` does not touch runtimes) — there is no third path
  that could drop a runtime uncollected.

### §4. Gates (all builder-measured, sequential, idle VM)

**G0 — probe counts + RSS + timers + goto (same session):**

- Probe re-run on the fixed tree: `A load2: root=1` **before**
  the probe's own `force_gc` (the engine's collection did it);
  the probe's subsequent collection changes nothing; `A load5 +
  drop root handle: html=1`. Path B control unchanged (root 4 —
  live realm, by design).
- RSS (audit-rss-server.mjs): start 15,488 kB; wiki-1 177,132;
  wiki-2 **192,880 (jump +15.7 MB, was +23.6 MB — −7.9 MB)**;
  example.com 193,144. The old tree's ~8 MB no longer stacks on
  the peak; the remaining +15.7 MB is the new load's own DOM +
  styles + subresources.
- Playwright goto Wikipedia release median ×3: **4,045 ms**
  (4,045 / 3,548 / 4,625) vs pre-fix 4,389 ms — no regression.
  (The goto path spawns one server per run and navigates once, so
  it does not execute the fix at all; it confirms nothing else
  regressed.)
- `computed_styles` whole-method, CLI: post-fix median **192.8
  ms** (204.5 / 192.8 / 163.2) vs pre-fix 168.9 ms. The fix does
  not execute in the CLI path either (single navigation, no old
  runtime), so the +24 ms is session noise, not a fix cost — the
  fix's own measured cost is 1–4 ms.
- **Server-path A/B (the honest same-path comparison):** the
  `compute_map` split timer (temporary, removed after) with the
  fix DISABLED: compute_map 1,090 / 756 ms, whole-method 1,113 /
  846 ms; with the fix ENABLED: compute_map 850 / 732 ms,
  whole-method 874 / 848 ms (plus two earlier enabled runs at
  888 / 791 and 1,007 / 863 ms). Same range both ways — **no
  regression**. The server numbers (~730–1,113 ms) vs the CLI
  numbers (~167–256 ms) are a contention effect, not a fix
  effect: this CPU-bound timer's historical CLI range alone is
  167–828 ms (Phase 3 builder 801.6 ms vs parent 172 ms on the
  same command), and the Phase 3 parent proved one busy core
  inflates it up to 2.3×. The server runs the tokio multi-thread
  runtime + the preload thread + the engine thread on 1.5 shared
  CPUs; the CLI runs fewer hot threads. Cross-path absolutes of
  this timer are meaningless — only same-path pre/post counts,
  and the A/B says no regression.

**G1 — battery (final binary, after temp removal; first try,
zero flakes):** default **882/0**, real-text **902/0**,
no-default **882/0** (each +1 = the new G3 test), stub **9/0**,
paint **36/0**, bidi **36/0**, devtools **106/0**. M11 style +
geometry hashes ok. Debug + release builds exit 0, **0
warnings**. Fuzz `./target/release/veyra fuzz --iterations 2000
--seed 42`: **2000/2000, 0 panics** — run twice; slowest
iteration 4,262 µs (#834) then 8,263 µs (#292). Different
iterations, both far above the usual ~1,500 µs: VM scheduling
noise, same class as Phase 2 (#1462 @ 3,218 µs, not reproduced)
and Phase 3 (#1439 @ 7,239 µs, not reproduced). The gate is the
panic count: 0 in both runs.

**G2 — gates (final binary, release):** Gate 1 **8/8**
(dom-mo, stable, click "5", keyboard "!Efan", network, touch
5/4/3, multitab n1:7/n2:13 delta +6, contexts). Gate 2 **18/18**
(incl. cdp-contexts). BiDi `puppeteer-contexts-bidi`
`{"ok":true}`. Early-DCL CDP dclAtMs 41 vs navAtMs 3,034;
Playwright dclMs 3,032 < loadMs 3,082. Preload css/js/png 27 ms
vs DCL 155 ms (overlap preserved). No stray servers after
(`pgrep "veyra (devtools|bidi)"` empty, nothing on 9222/9223).

**G3 — permanent regression test:**
`crates/veyra-engine-api/tests/m47_phase4.rs`,
`old_root_released_after_navigation`: tiny inline fixtures,
load A, capture root + `<html>` + one style Rc, load B, assert
root == 1 and style == 1, drop the root handle, assert html ==
1. Passes on the fixed tree; without the fix the root assert
reads 2 (the dead wrapper). In the no-`js` stub build it passes
vacuously (no wrapper is ever created).

Temporary instrumentation (`[m47-4]` timers, the `m47_audit4`
probe module, the `m47_4_force_gc` helper, the split timer) was
all removed and verified: `grep -rn "m47-4\|m47_4\|m47_audit4"
crates/` = 0 before and after the gates. The cost-measurement
script `~/workspace/m47-logs/4-gc-cost.mjs` and all `4-*.txt`
logs are kept in `~/workspace/m47-logs/`.

### §5. Limitations (honest, not regressions)

1. The load-1→load-2 RSS jump is **+15.7 MB, not 0**. The fix
   removes the old tree from the peak; what remains is the new
   load's own allocation (new DOM + styles + subresources). Zero
   would require the new load to allocate nothing.
2. The collection runs once per navigation that replaces a
   runtime and once per tab close. Its measured cost (0.8–3.8
   ms) is on a 1–2 tab Wikipedia heap; a full sweep traces every
   live tab's realm on the thread, so the cost scales with total
   live heap. Not measured beyond 2 tabs — re-measure if tab
   counts grow large.
3. The JS-free path still holds the old root at 4 — by design.
   The old runtime is never removed there, its realm is live,
   and the wrapper is legitimately reachable. That path is a
   diagnostic construction, not a product path; no fix applies.
4. The emptied `HostState` shell (Phase 2 limitation 5) still
   survives until a collection — now bounded to the next
   navigation/close, which collects immediately. Any future
   runtime-drop path must collect too; today the two `remove`
   sites are the only ones.
5. `computed_styles` cross-session absolutes remain unreliable
   (Phase 3 §7 rule, re-confirmed here: historical CLI range
   167–828 ms, server range 730–1,113 ms). Quote only
   same-path, same-session pre/post — or the goto, which is
   stable across sessions.

### §6. Follow-ups

1. **The `values` maps (661,032 entries) are still the largest
   remaining structure** — now plausibly the biggest
   single-structure cost in the engine. Sharing/interning them is
   much harder than the customs CoW (values differ per element by
   construction — only genuinely equal maps could share). Needs
   its own audit + El's pick; NOT part of M47, do not fold in
   silently.
2. 304 revalidation ~1.1 s in batch 2 (M46 finding) — untouched.
   Heuristic freshness or sharing the pool with the main client;
   a new milestone design, not authorized.
3. Multi-tab same-context external-sheet loss (Phase 3 §6) —
   untouched; needs its own decision.
4. **The memory program is now complete as designed**: audit +
   Phases 1–4 all DONE by builder measure (parent §7 pending).
   Steady-state Wikipedia RSS went 420.7 MB (audit) → 178.2 MB
   (Phase 1) → 177.9 MB (Phase 2) → 178.0 MB (Phase 3) →
   177.1 MB (Phase 4); the load-2 jump went +375 MB → +133.5 MB
   → +23.3 MB → +23.4 MB → **+15.7 MB**; `computed_styles`
   release went 2.62 s (M44) → 1.80 s (M45) → 0.58 s (Phase 1)
   → ~0.17–0.20 s (Phase 3–4 CLI medians, session-dependent).
   Remaining known costs: the `values` maps, the +15.7 MB
   per-navigation jump (new-load allocation, not retention), and
   the debug-build goto > 10 s (not re-measured in M47).

## §7 (Phase 4). Parent verification (independent, 2026-11-10 ~00:25–01:05 WIB)

**Verdict: M47 Phase 4 DONE — and with it the memory program as
designed (audit + Phases 1–4) is COMPLETE.** The last old-root
holder is identified in code I read, the fix is two call sites with
the ordering proven by the code, the battery matches the builder
exactly, the RSS jump shrank +23.4 → +15.6 MB in my own run, and
all gates are green on the final binary.

### What I checked

- **Temp instrumentation: gone.** `grep -rn "m47-4|m47_4|
  m47_audit4" crates/` = 0 before the gates and 0 after my own
  timer work (below). My own temporary pieces — a `[v4-check]`
  timer pair in `Engine::computed_styles` — were removed; grep 0
  verified after removal.
- **Builds:** debug + release exit 0, **0 warnings** in both
  (final rebuild after temp removal).
- **Code reads (all matched the eval):**
  - `veyra_js::force_collect()` (veyra-js lib.rs:87): one line,
    `#[cfg(feature = "js")] boa_gc::force_collect();` — no-op in
    the stub build. Doc comment records the mechanism.
  - `drop_tab_js` (engine-api lib.rs:630–644): `tab` drops at the
    end of the if-let; `force_collect()` runs after it, only when
    a runtime was actually released.
  - `setup_js_for` Phase 2 (engine-api lib.rs:914–945): `old`
    drops at the end of the match arm; `force_collect()` runs
    after it, only when an old runtime was released.
  - The two `js_runtimes.remove` sites above are the ONLY removal
    sites in the tree (grep) — the "no third path" claim holds.
  - The holder mechanism in code: `install_globals`
    (bindings.rs:4768) eagerly wraps the document root
    (`wrap_node(&doc_root)` at :4885) and sets it as global
    `document` (:4887) — exactly the heap object the collection
    frees.
- **Battery:** default **882/0**, real-text **902/0**,
  no-default **882/0**, stub **9/0**, paint **36/0**, bidi
  **36/0**, devtools **106/0** — an exact match with the builder
  on every suite. One first-run failure in MY no-default run:
  `m12_probe_layouts_stay_out_of_phases` — the KNOWN
  pre-existing probe-counter race flake (documented in the
  project notes). Confirmed by the established pattern: isolated
  3/3 green + full re-run 882/0. Not a regression, not retried
  silently — recorded here.
- **M11 hashes:** style + geometry both ok.
- **Fuzz:** release 2000/2000, 0 panics, slowest 1,594 µs
  (#1710). The builder's 4,262 µs (#834) / 8,263 µs (#292) did
  NOT reproduce in my run — same one-off scheduling class as
  Phases 2–3.
- **G3 test** (`m47_phase4.rs`, part of the 882): asserts
  root == 1, style == 1 after navigation, and html == 1 after
  the probe's root handle drops. It passed in my battery run —
  the probe's counts reproduced through the permanent test.

### RSS — jump shrank (my own run)

`audit-rss-server.mjs`, release devtools server: start 15,948 kB;
wiki-1 **177,524**; wiki-2 **193,140 (jump +15.6 MB)**;
example.com after 193,276 (flat). Builder: +15.7 MB — the same
number. Phase 3 parent: +23.4 MB. The old tree's ~8 MB no longer
stacks on the peak; the remaining +15.6 MB is the new load's own
allocation.

### Timers + goto (my own, temp `[v4-check]` timer, removed after)

- `computed_styles` whole-method: 187 / 165 / 169 ms → **median
  169 ms** (compute-only 148 ms); Phase 3 parent median 172 ms
  — no regression. Builder post-fix 192.8 ms — same ballpark.
- Playwright goto Wikipedia release ×3: 3,921 / 3,673 / 4,772 →
  **median 3,921 ms** (Phase 3 parent 4,508 ms; builder
  post-fix 4,045 ms) — no regression.

### Gates (final binary, after temp removal)

- **Gate 1: 8/8**, exact JSONs, contexts isolation lines all OK.
- **Gate 2: 18/18**, including cdp-contexts.
- **Gate 3 BiDi:** `puppeteer-contexts-bidi` → `{"ok":true}`.
- **Early-DCL:** CDP dclAtMs 42 vs navAtMs 3,038; Playwright
  dclMs 3,044 < loadMs 3,246.
- **Preload:** css/js/png 57/57/58 ms vs DCL 780 ms (~722 ms
  overlap).
- No stray servers after the gates (a first `ps` showed 2 hits
  that were my own shells' command lines — the known trap;
  re-check showed 0).

### Caveats (recorded, not hidden)

1. **The probe's pre-fix baseline (root = 2, then force_gc → 1)
   is builder-measured, not parent-reproduced.** I did not
   re-run the temporary probe with its forced-collection step.
   What I reproduced is the consequence that matters: the G3
   test's three count assertions passing in my battery + the RSS
   jump shrinking by the same ~8 MB the builder measured. Same
   caveat class as Phase 2's holder count.
2. **The handoff's `recorded_execution_results` showed one
   `exec` with exitCode 1 during the builder's work.** I grepped
   the `4-*.txt` logs for FAILED/panicked lines: none. The most
   likely cause is a `grep -c` returning 0 during the builder's
   checks (the standing pattern) — but I could not identify the
   exact command from the logs, so I record it as unidentified
   rather than explaining it away. Nothing in the final state
   reflects a failure: builds, battery, fuzz, and gates are all
   green in both the builder's and my runs.
3. **The collection's cost scales with total live heap** (a full
   sweep traces every live tab's realm) — measured 0.8–3.8 ms on
   1–2-tab Wikipedia heaps, not beyond 2 tabs. Re-measure if tab
   counts grow large (eval §5.2, stands).
4. **The JS-free path still holds the old root at 4 — by design**
   (live realm, never removed). Diagnostic construction, not a
   product path.

### DONE decision

**M47 Phase 4 DONE.** The audit's last unknown holder — the dead
realm's `document` wrapper — is identified, proven by the
forced-collection test, and freed on the navigation itself by a
3-line collection at each runtime-drop site. The memory program's
arc is now: Wikipedia steady-state RSS 420.7 MB (audit) →
177.5 MB (my run); load-2 jump +375 MB → +15.6 MB; `values`
maps remain the largest known open cost (own audit + El's pick —
NOT folded in). Next: the M47 final wrap-up (plan flip,
ENGINE_DECISIONS §55, ARCHITECTURE §3.50, ROADMAP, COMPATIBILITY,
MEMORY/GOAL), then the queued innerText/localStorage work.
