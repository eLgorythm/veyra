# M47 PLAN — Engine-wide memory program (audit → fix in order)

**Status: PLAN (audit Phase 0 DONE by parent 2026-11-09 ~19:30 WIB; Phase 1 DONE by parent 2026-11-09 ~21:10 WIB; Phase 2 DONE by parent 2026-11-09 ~22:00 WIB; Phases 3–4 to build)**
**Authorization:** El 2026-11-09 16:47 WIB ("manajemen/manipulasi memori untuk semua
engine") + 16:48 WIB ("M46 dulu, memori sesudahnya"). M46 DONE 2026-11-09 ~19:15 WIB.
**Repo:** `~/workspace/veyra/` (MIT, not a git repo). **Audit evidence:** `~/workspace/m47-logs/`
(RSS scripts, wiki.html fixture 1,142,843 bytes, probe logs, build logs).

## §0. Parent audit — what was measured (all parent runs, release, idle VM)

### §0.1 RSS baselines (CLI one-shot, `VmHWM` polled; `~/workspace/m47-logs/audit-rss-baseline.txt`)

| Page | Peak RSS (2 runs) |
|---|---|
| about:blank | 2.1–2.7 MB (sampling-limited, process too fast — unreliable, do not cite) |
| example.com | 17.2 MB / 17.2 MB |
| Wikipedia `/wiki/Internet` | **419.1 MB / 420.2 MB** |

### §0.2 Steady-state + cross-navigation RSS (long-lived devtools server,
`~/workspace/m47-logs/audit-rss-server.mjs` — spawns release `veyra devtools`,
navigates via raw CDP, reads `/proc/<pid>/status`)

| Point | VmRSS |
|---|---|
| server start (blank tab) | 15.8 MB |
| Wikipedia load 1, after load / after 5 s idle | 420.7 MB / 421.0 MB — **retained, not transient** |
| Wikipedia load 2, after load / after 5 s idle | 796.3 MB / 796.3 MB — **+375 MB, retained** |
| example.com after that | 796.5 MB — navigating away frees nothing |

### §0.3 Per-load subsystem breakdown (temporary `[m47-audit]` diagnostic in
`Engine::load_html`, REMOVED after — grep 0 verified; log `m47-logs/audit-wiki-cli.txt`)

Wikipedia load 1, RSS 418.7 MB: **nodes=17,862, snap=9,181, customs_entries=1,781,116,
values_entries=661,032**, sheets=23, fetched_sheets=2, script_sources=1, loaded_res=45,
imgcache=42, **http_cache=(53 entries, 2,649,444 bytes)**, layers=0, geo=0.
Example.com: nodes=16, snap=10, customs_entries=0, RSS 19.7 MB.

**The dominant cost is custom properties: 1,781,116 entries = 9,181 styled elements ×
~194 inherited customs each.** Estimated ~350 MB of the ~407 MB steady state
(arithmetic: 407 − DOM ~10 − HTTP cache 2.6 − images ~10 − NetworkLog ~4 − fonts ~1.4
− binary/runtime ~15 ≈ ~360 MB; ≈ ~200 B/entry — an ESTIMATE, label it as such).
The 194 customs are defined once (Wikipedia's sheets, `:root`) and CLONED into every
descendant's map (M45 measured the clone at 0.87 s of `computed_styles` time — the
same 3-clone is both the time cost and the memory cost).

### §0.4 The +375 MB per-navigation jump is TRANSIENT DOUBLE-BUFFERING, not a leak

Proven by the retention probe (temporary `#[cfg(test)]` module
`crates/veyra-engine-api/src/m47_audit.rs`, DELETED after — method + numbers below;
logs `m47-logs/audit-probe*.txt`):

- Full path (`Engine::load_html`, JS on): rss 416 → 792 → 792 MB; root counts (5,4,4),
  style counts (3,2,2); `js_runtimes.len()` stays 1.
- **JS-free path** (direct `browser.load_html_in_active` + `mark_style_dirty` +
  `load_subresources` + `computed_styles`, NO `setup_js_for`, NO `run_scripts`):
  rss **407 → 782 → 782 → 788 → 788 MB** over loads 1–5 (Wikipedia, Wikipedia,
  tiny, Wikipedia, tiny). **Load 4 (Wikipedia again) adds only +6 MB** — the freed
  pages ARE reused. Growth is NOT unbounded per navigation.
- `StyleEngine::version` increments every load (1,2,3,4) — styles are recomputed
  fresh, no stale cache, no pointer reuse (`style_doc_ptr` tracks the current root).
- Sampled old style: counts (4,1,1) — **the old style map IS freed on navigation**
  (snapshot + cached + style_map are all replaced).
- Mechanism: `StyleEngine::compute` builds the new map ENTIRELY (`compute_map`)
  BEFORE `self.cached = Some(map.clone())` replaces the old one, and
  `Engine::computed_styles` does the same for `style_map` + snapshot. During the
  build, old styles (~350 MB) + new styles being built (~350 MB) coexist → the
  ~782 MB high-water mark. glibc keeps the freed pages (RSS is a high-water mark);
  the next big load reuses them (+6 MB).

### §0.5 Small real retention: the old document root (3 holders, UNIDENTIFIED)

- Old document root: strong counts (5,4,4,4,4) across 5 loads, JS-free and with-JS
  alike. After the tab's Document is replaced, **3 engine holders survive**.
- Old `<html>` element: counts (4,2,2) — **1 holder survives**.
- Old style: freed (4,1,1) — NOT retained. Old JS runtime: NOT the retainer
  (JS-free probe reproduces the root counts exactly).
- Eliminated: JS runtime/Boa heap, style maps (root is NOT in the snapshot —
  `root_in_snap1=false`, snapshot = 9,181 elements only), tab Document (replaced),
  layout tree / display list (never ran in the probe), tab history (HTML strings,
  1.1 MB/entry), HTTP cache (capped, counted), image cache (42 entries, keyed
  replace), `js_runtimes` map (len stays 1).
- Open question for Phase 4 (do NOT guess): the 3 holders. Prime suspects to check:
  `ParseOutput` contents, `Document` clones in `Browser`/`Tab`, `Engine::fallback_tree`,
  the preload handle/thread, `navigation_hook`. The builder proves the holders with
  the probe (recreate it — method in §0.4 + probe logs) and the fix must bring the
  old root's count to 1 (the probe's own handle) after a navigation.

### §0.6 Unbounded accumulators (code-read, small — Phase 3)

- Tab history: HTML string (1.1 MB for Wikipedia) stored per entry, unbounded.
- `CookieJar`: no cap. `ImageCache`: no byte cap (keyed replace only).
  `fetched_sheets` / `script_sources`: keyed `(context, URL)` replace, no cap —
  a long-lived context accumulates every distinct sheet/script URL.
- `ImageCache::entries()`: clones the WHOLE map per navigation (architecture review
  rec #1; `entries_for` already exists — remove/avoid the whole-map call sites).
- Capped and FINE (do not touch): HTTP cache (FIFO, 100 entries / 20 MiB per context,
  proven M42), `NetworkLog` (32 MiB cap, `NETWORK_STORE_CAP_BYTES`), resource loader
  (64 resources / 5 MiB / 32 MiB per document). `Box::leak` font cache (M15): bounded
  per distinct font, accounted via `leaked_font_bytes()` — leave it.

### §0.7 Standing rules (do not break)

- M11 equivalence hashes are the guardrail: style fixture `0x6a9085a8656cf962`,
  flex-grid `0xcb0928bc735737b3`, geometry layout-1000 `0x4ce347036db9a169`,
  layout-10000 `0x4b8561e050956a0d`, layout-block `0x8c6fc9f7a14434c7`,
  layout-flex100 `0xbe223f555cf2551a`, layout-grid10x10 `0xd91d7e71817466e3`,
  layout-flex-in-grid `0x096f805fbe8b3dbc`. **If a hash moves, the change is WRONG —
  revert, never update the hash.** Computed VALUES must be byte-identical; only
  STORAGE changes.
- No semantic change to the cascade: `custom()` lookup, `resolve_var`, inheritance
  and `var()` fallback behavior must be identical (prove with the hashes + the
  existing style test suites, not by assertion).
- No new threads for the fix itself (the M46 preload thread stays the only one).
- Temporary instrumentation follows the `[mXX-...]` convention: add, measure,
  REMOVE, grep 0 before and after the gates. Never leave a timer/counter in the tree.
- No `unsafe`, no new dependencies without naming them in the eval.
- The frozen gate scripts are never modified.

## §1. Phases (build in order; each phase verified independently before the next)

### Phase 1 — Custom properties: share, don't clone (H1) — THE big win — **DONE 2026-11-09 ~21:10 WIB (parent-verified; eval `docs/MEMORY_PROGRAM_EVALUATION.md` §7)**

**Problem:** every element clones its parent's ~194-entry customs map (3 clones per
element in M45's measurement: parent→out, customs→out, out→style). 1,781,116 live
entries on Wikipedia; 0.87 s of `computed_styles` time; ~350 MB RSS.

**Design (required shape — the audit's conclusion, not a suggestion):**
`ComputedStyle.custom_properties` becomes a SHARED map: `Rc<HashMap<String, CssValue>>`
(or an equivalent shared handle). An element that defines NO custom properties reuses
its parent's `Rc` (zero clone, zero new entries). An element that defines customs
does copy-on-write: clone the parent map ONCE, apply its own raw customs, resolve.
`custom()` and `resolve_var` keep their signatures (deref the `Rc` at the call site).
`resolve_custom` behavior is unchanged.

**Phase 1a — measure first (before the fix):** count, on the Wikipedia fixture
(`~/workspace/m47-logs/wiki.html` — reuse it; do NOT re-download per run):
(1) elements defining ≥1 raw custom property, (2) total raw customs defined,
(3) inherited-only elements. This sets the expected post-fix entry count
(≈ 194 × (1 + defining elements)). Use a temporary counter, removed after.

**Gates (Phase 1):**
- G0: entries 1,781,116 → the 1a prediction (expect >95% reduction); RSS
  Wikipedia steady-state 407 MB → measure (expect ~-330 MB); `computed_styles`
  release median ≤ M45's 1.804 s (must NOT regress; expect improvement toward the
  matcher-only ~0.4 s + residual customs work).
- G1: battery (default 866, real-text 886, no-default 866, stub 9, paint 35,
  bidi 36, devtools 106 — deltas only for new tests), M11 hashes ✓✓, fuzz 2000/2000.
- G2: 8 Gate 1 + 18 Gate 2 + BiDi + early-DCL + preload fixture, all green.
  Playwright goto release median must not regress vs M46 parent median 4.952 s
  (same-session A/B if the number moves).
- G3 (new regression test, in-repo): a fixture page with inherited customs +
  an element defining its own custom + `var()` fallback — assert the COMPUTED
  VALUES (via the existing style test harness), not the storage. The test must
  fail if the CoW shares a map that later mutation corrupts (i.e., it must catch
  the aliasing bug this design risks).

**Done when:** G0–G3 green, eval §7 written by the builder (numbers, not claims),
temporary instrumentation removed (grep 0).

### Phase 2 — Drop the old maps + tree BEFORE building the new one (transient peak) — **DONE 2026-11-09 ~22:00 WIB (parent-verified; eval `docs/MEMORY_PROGRAM_EVALUATION.md` §7 Phase 2)**

**Problem:** §0.4 — during `compute_map`, old styles + new styles coexist (~700 MB
peak on Wikipedia even after Phase 1 shrinks the maps, the DOM/layout/paint share
of the peak remains).

**Design:** in `Engine::computed_styles()` / `StyleEngine::compute()`, drop the old
`style_map`, old `cached`, old snapshot, old layout tree and old paint cached list
BEFORE `compute_map` builds the new map. Constraints the builder must prove:
- The engine is synchronous and single-threaded; no concurrent reader can observe
  the dropped state (CDP/BiDi calls go through the sequential actor — prove by
  reading the actor path, do not assert).
- The next `layout()` / `paint()` call rebuilds from the new map (the tree is
  lazily rebuilt; `layout_count` increments — the geometry-map refresh this triggers
  is correct, just a rebuild).
- The `fallback_tree` is never the dropped tree (it is a separate empty tree).

**Gates:** G0: peak RSS on the load-2 sequence (audit-rss-server.mjs) — the
load-1→load-2 jump must shrink materially vs the pre-Phase-2 +375 MB (report the
number; no fixed threshold is set here — the parent judges it against the measured
pre-Phase-2 peak in the same session). G1–G2 as Phase 1 (battery, hashes, fuzz,
all gates). **If dropping the tree proves unsafe or the gates fail, Phase 2 STOPS
at a finding** (documented, no fix) — Phase 1's win stands on its own.

### Phase 3 — Cap the unbounded caches — **DONE 2026-11-09 ~23:30 WIB**
(parent-verified; eval `MEMORY_PROGRAM_EVALUATION.md` §7 Phase 3).
Caps: ImageCache 32 MiB FIFO (evict-before-batch-2, current page
protected); fetched_sheets/script_sources per-context 64 + 32 MiB
(CappedMap) + dispose-clearing (disposed contexts' memos leaked);
CookieJar 1,024/jar; history HTML last 20 (22,856,860 B frozen on
25-nav, parent-reproduced); `entries()`/`sizes()` whole-map clones
deleted. Phase 2 suspects refuted by measurement (loaded_resources
cleared per navigation; paint set_images replaces). 25-nav RSS
plateaus (flat 257,636 kB last 5 loads, parent run); load-1→2 jump
+23.4 MB unchanged as predicted. Battery 881/901/881/9/36/36/106;
fuzz 2000/2000; gates 8+18+BiDi+early-DCL+preload green. Caveat:
my whole-method computed_styles median 172 ms vs builder 801.6 ms
— session-load effect measured (1 busy core → 2.3×); cross-session
absolutes of this timer are unreliable, same-session pre/post only.

**Scope (from §0.6):** `ImageCache` byte cap + eviction (reuse the `MemoryCache` FIFO
pattern already proven in `veyra-net` — do not invent a new eviction scheme);
`fetched_sheets` / `script_sources` per-context count + byte caps with oldest-eviction;
`CookieJar` count cap with oldest-eviction; tab history HTML cap (keep `html` only
for the last N entries — builder justifies N from measurement; back/forward for
older entries must fail HONESTLY, never with a stale document); remove/avoid the
whole-map `ImageCache::entries()` clone (use `entries_for`).

**Rule:** every cap is justified by a measurement first (current size on Wikipedia
+ a stated budget), not by a round number pulled from nowhere. Caps must be
per-context where the data is per-context (M42 isolation must not regress —
the contexts gate is the proof).

**Gates:** G0: each capped structure's size on the Wikipedia load + after 5
navigations (audit-rss-server.mjs extended or a small variant — the builder writes
it as a diagnostic, not a frozen gate). G1–G2 as Phase 1, INCLUDING the contexts
gate (Gate 1 `playwright-contexts.mjs`, Gate 2 `cdp-contexts.mjs`, Gate 3
`puppeteer-contexts-bidi.mjs`).

### Phase 4 — Find the old document root's 1 remaining holder — **DONE 2026-11-10 ~01:05 WIB**
(parent-verified; eval `MEMORY_PROGRAM_EVALUATION.md` §7 Phase 4).
Holder: the dead realm's `document` wrapper (eager `wrap_node`
in `install_globals`, native data holds the old root; Boa's
thread-local heap frees nothing on `Context` drop). Fix:
`veyra_js::force_collect()` after the old runtime drops at both
`js_runtimes` removal sites (`setup_js_for` Phase 2 +
`drop_tab_js`); 0.8–3.8 ms/navigation. Probe: root → 1, html → 1
(G3 test `m47_phase4.rs`). RSS load-2 jump +23.4 → +15.6 MB
(parent run). Battery 882/902/882 (+1 test), hash M11 ✓✓, fuzz
2000/2000, regresi hijau. **M47 COMPLETE as designed.**
Biggest remaining open cost: the `values` maps (661,032 entri)
— own audit + El's pick, NOT folded in.

**Problem:** §0.5 as updated by Phase 2 — the old root (and
`<html>`) survive navigations; after `release_document()` the old
root has **1 unknown engine holder left** (builder-probe-measured:
root count 2 after `setup_js_for` = probe handle + 1; the release
freed `document_root` and the hit-test hook's `hit_root`).

**Method:** recreate the retention probe (method in §0.4; the deleted
`m47_audit.rs` — the builder rewrites it as a TEMPORARY test, then deletes it
again). Identify the 3 holders (candidates in §0.5), fix, and prove: old root's
count → 1 (the probe's handle) after a navigation, and the `<html>` element's
count → 1 as well. RSS: the plateau must not regress (load-4 delta stays ~single
MBs). **If the holders turn out to be load-bearing (something genuinely needs the
old document), Phase 4 STOPS at a finding** — document what holds it and why,
do not hack a drop.

## §2. Delivery order + verification (parent)

One subagent per phase, in order 1 → 2 → 3 → 4. After each phase the parent
independently verifies (battery + hashes + fuzz + all gates + own RSS runs with
the audit scripts, same session) before the next phase spawns. Each phase writes
its own eval section (the builder's §§1–6 + parent §7, following the M30–M46
pattern: `docs/MEMORY_PROGRAM_EVALUATION.md`, one section per phase).
Wrap-up after Phase 4 (or after the last green phase if a later phase stops at a
finding): `ENGINE_DECISIONS.md` §55, `ARCHITECTURE.md` §3.50, `ROADMAP.md`,
`COMPATIBILITY.md` Wikipedia row, MEMORY.md, GOAL.md, goal entry, report to El
in Indonesian with measured numbers only.

## §3. What is NOT in this program

- Incremental style (dirty-subtree restyle) — architecture review rec #2, high risk,
  needs El's explicit pick. NOT folded in silently.
- Engine extraction (Navigator/InputDispatcher/ContextRegistry) — review rec #3,
  needs El's pick.
- Parallel decode — REFUTED by M46's split timer (decode ~0.05 s); the draft stays
  shelved (`docs/M45_DECODE_DRAFT_SUPERSEDED.md`).
- 304-revalidation / heuristic freshness (~1.1 s batch-2 cost) and the
  `Page.navigate` reply-at-DCL follow-up — separate named follow-ups, not this program.
- `Element.innerText` / localStorage — queued AFTER this program (El's order).
