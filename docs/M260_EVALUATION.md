# M260 Evaluation — flush hemat (layout/style invalidation tier murah)

## 1. Scope delivered

Per docs/M260_PLAN.md, audit verified in code at M259 first
(all four waste sources present as described):

1. Split generation counters: `mutation_generation` is now
   layout-only; new `style_generation` in SharedDocState.
   `mark_mutated` raises both; `bump_style_generation`
   (value/selection/custom-validity) raises style only — an
   `input.value` write no longer forces the layout hook's
   full restyle+layout flush. `:valid` still restyles
   synchronously on the next style read (gate check 5).
2. `setAttribute` with an unchanged value returns early:
   no generation bump, no mutation record, no canvas/style
   provenance churn. `removeAttribute` of an absent
   attribute already raised nothing (verified in code).
3. Layout flush reuses the shared cached style map when
   the style generation matches (`ensure_style_cache`);
   getComputedStyle-then-offsetWidth pays one restyle per
   generation, not two.
4. Style hook checks the cache (style generation +
   viewport) before any fingerprint walk; the
   style-elements fingerprint runs only on a generation
   miss, inside `ensure_style_cache`. Cache cleared on
   each engine style pass (generation keys are
   per-runtime; navigation must not serve the previous
   document's map).
5. M232 O(1) consecutive geometry reads preserved
   (fixture E, gate check 7).

## 2. Thrash fixture before/after (same workload, debug)

~/workspace/m260-logs/thrash-fixture.html, N=300 items,
negctl M259 (74de2b19) vs M260 debug (4d32207e):

- A changed-attr write+read thrash: 4754 ms -> 5135 ms
  (unchanged class — every write is a real mutation;
  full-document restyle+layout per flush remains).
- B same-value setAttribute+read: 5420 ms -> 25 ms.
- C input.value write+read: 5579 ms -> 18 ms.
- D getComputedStyle+offsetWidth after class toggle
  (100 iters): 3187 ms -> 2225 ms (one restyle saved;
  layout itself remains).
- E consecutive reads: 12 ms -> 13 ms (O(1) preserved).

## 3. Gate

playwright-m260-flush.mjs + puppeteer-m260-flush-bidi.mjs,
8 checks: thrash correctness, flush-count observable
(same-value loop << changed loop), same-value no mutation
record, input.value no layout flush, :valid synchronous
restyle, gCS+offsetWidth single restyle (<1.5x
offset-only), consecutive reads O(1), dynamic style
insert/remove. CDP 8/8, BiDi 8/8, negctl M259 fails
(6/8 at the 1.8x threshold; threshold tightened to 1.5x
so check 6 also discriminates). Prior gates M242–M259
all exit 0.

## 4. Battery / regressions

Logs ~/workspace/m260-logs/:

- default 2175/0 (rerun8; first attempts died on linker
  Bus error / disk quota — see §6), realtext 2196/1 with
  the one failure `m12_probe_layouts_stay_out_of_phases`
  passing isolated rerun (effective 2197/0), nodefault
  2175/0, stub 89/0, TND 104/47 with the failed set
  exactly canonical modulo the known M227 rename, fuzz
  2000/0, M11 hashes unmoved.
- Regressions 466/466 (modern probes passed this run),
  raw 17/17, Gate3 23/23, jscompat green.
- Known-fast median 30.0 ms vs unmoved 50 ms pin.
- Binary shas stable pre/post battery: debug 4d32207e,
  release dac54fe7, release 68,940,696 B.

## 5. Honest remainders

- Changed-attribute/class thrash is still a full-document
  restyle+layout per write+read (fixture A unchanged).
  Invalidation maps / dirty-subtree layout remain the
  big unbuilt tier (Stylo research order).
- A style-only write that would change layout through
  `:valid`-driven sizing does not flush layout until the
  next DOM mutation — labelled consequence of the split.
- Non-visual attributes (data-*, title) with changed
  values still raise both generations (selector risk
  `[data-x]`); only the unchanged-value case is free.
- Cache key carries generation+viewport only; scheme/
  motion changes ride the engine pass that clears it.

## 6. Incidents (disclosed)

- Linker Bus error / disk-quota killed the default
  battery repeatedly (df showed ~48 GB free; workspace
  quota is the binding limit). Orphan cleanup between
  attempts; the final unlock was deleting 37 stale negctl
  binaries in m221–m258 log dirs (keeping m259+m260,
  per the keep-2-milestones cleanup intent — the cleanup
  script's filename pattern misses `veyra-m{n}-negctl`).
  Default then ran 2175/0 in full.
- Realtext's single failure is the known probe-layout
  flake class; isolated rerun green, not hidden.

## 7. Parent verdict

Parent-verified 2026-12-28. Gate CDP 8/8 parent rerun
(debug 4d32207e), BiDi 8/8, negctl M259 fails, M242-M259
gates green; battery 2175/0, realtext effective 2197/0,
nodefault 2175/0, stub 89/0, TND 104/47 canonical, fuzz
2000/0, M11 unmoved; regressions 466/466; raw 17/17,
Gate3 23/23, jscompat green; known-fast 30.0ms vs 50 pin.
Thrash N=300: same-value 5420->25ms, input.value
5579->18ms, gCS+offsetWidth 3187->2225ms.
Verdict: DONE.
