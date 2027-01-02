# M273 Evaluation — Headless Rendering Optimization (Fase 0-5 built, NOT DONE)

## 1. Scope delivered
- Fase 0 audit: `docs/M273_AUDIT.md`.
- Fase 1: `RenderingMode` Normal/Headless/HeadlessLite per browser
  context (`crates/veyra-engine-api/src/rendering.rs`), opt-in,
  default Normal unchanged, unknown mode/context = error.
  CDP `Target.createBrowserContext {veyraRenderingMode}` +
  `Veyra.setRenderingMode`; BiDi `browser.createUserContext
  {veyraRenderingMode}` + `veyra.setRenderingMode`.
- Fase 2: lite defers `layout_before_js`; geometry reads force
  synchronously via M232 layout-hook flush (spike verdict SOUND,
  no scope shrink). Screenshot/print/hit-test/mouse never deferred.
- Fase 3 paint/composite elimination (lite only): no compositor
  allocation until explicit visual output; scroll with scroll-maps
  skips compositor sync (maps are truth, offsets re-applied on
  next output); `request_frame`/scheduler `composite()` skipped;
  after output (`composite_now`/`paint_png`) compositor + display
  list released, next output rebuilds. Switching active context
  to lite drops retained visual state immediately.
- Fase 4 metrics (CDP Performance.getMetrics): LayoutDeferred,
  LayoutForced (geometry reason), LayoutForcedOutput (output
  reason), LayoutExecution, PaintExecution, PaintSkipped,
  CompositingExecution, CompositingSkipped, RenderingCpuMs
  (layout/paint/composite seams), CompositorAllocated,
  DisplayListRetained, ProcessRssMb (process-level, NOT
  per-context fiction).
- Fase 5: differential oracle + negctl + soak + full chain below.
  `tools/benchmark/soak.mjs` gained `VEYRA_SOAK_MODE`.

## 2. Differential oracle
Gate CDP `playwright-m273-rendering.mjs` **12/12**, BiDi
`puppeteer-m273-rendering-bidi.mjs` **12/12**: geometry lite ==
normal (mutated + restored), screenshot byte-identical lite vs
normal incl. second screenshot after visual-state release,
IO/RO delivery, rAF geometry current, metrics present,
CompositorAllocated=0 + DisplayListRetained=0 after lite output,
unknown mode/context rejected, back-to-normal correct.
Unit `rendering_m273` 5/5 (defer/force, oracle, policy isolation,
visual release + pixel oracle vs normal, metrics).

## 3. Negative control
M272 binary (`cd3780f8`): CDP gate exit 1, BiDi 10/12 exit 1.
M272 paint-damage gate rerun on M273 binary: 9/9 both lanes
(negctl exit 1) — deferred rendering does not break M272.

## 4. Soak (8 contexts, 60s, identical fixture/workload)
Conditions recorded in `~/workspace/m273-logs/soak-*.json`:
same session, same fixture (h1 + 10k loop), repeated goto rounds.
- M272 negctl (debug binary, normal): 160 nav, RSS end/peak
  152.5 MB — NOT comparable to 120.5 MB Fedora release baseline
  (debug binary, different machine); recorded honestly.
- M273 release normal: 832 nav, RSS 31.6 → 118.4 MB peak,
  3.26 MB/context added.
- M273 release headless-lite: 824 nav, RSS 31.5 → 118.4 MB peak,
  3.42 MB/context added.
Verdict: **no measurable RSS or throughput win in this workload**
(as audit predicted: contexts already retain no rendering state,
O(1 active tab); navigation forces layout via load path, fixture
never screenshots/scrolls). Eliminated work is proven by counters
(deferred layout, skipped paint/composite, zero retained visual
state), not by RSS. 120.5 MB baseline conditions (Fedora release)
not reproduced here; M273 normal 118.4 MB peak is same class.

## 5. Full chain (`~/workspace/m273-logs/`, sequential)
Chain died repeatedly (VM restarts + disk-quota linker bus
errors); resumed via markers, battery default per-package with
cleanup between packages, realtext/nodefault workspace reruns
jobs=1. Final numbers:
- Battery: default **2201/0**, realtext **2223/0**,
  nodefault **2201/0**, stub **91/0**, TND **107/47** exit 101
  (set = canonical M160 except pre-existing renamed tab test),
  fuzz exit 0, M11 style+geometry exit 0.
- Gates M242–M273 exit 0 except M260 CDP+BiDi 7/8 timing flake
  (known, also regression lane); negctls exit 1 (three oldest
  negctl binaries deleted for disk quota — spawn-fail exit 1,
  not re-verified here); react-bench exit 0.
- Regressions **488 pass / 4 fail**: 3 external timeouts
  (modern-probe, probe, wikipedia) + m260-flush-bidi timing
  → **488/489 non-external effective**.
- Raw **17/17**, Gate3 **23/23**, jscompat **149+149+6**,
  first-use median 32.8 ms.
- Binary shas stable pre/post battery: debug `fb734816`,
  release `0875fa5f`.

## 6. Honest remainders
- No RSS/throughput win measured (see §4); CPU win only where
  automation mutates+evaluates without geometry/output — proven
  by counters, not wall-clock benchmarked here.
- Hook flush = FallbackMeasurer, no frame merge/container
  feedback/intrinsic image sizes (M232 limits); output
  boundaries authoritative.
- Headless mode is label only. Viewport global (pre-existing).
- Lite screenshot repeats pay full rebuild (no retained raster;
  M272 damage only in normal/headless retention).
- Scroll without runtime still allocates compositor (clamp
  source); lite contexts in automation have runtimes.
- §7 parent verdict pending. NOT claiming DONE.

## 7. Parent verdict
Parent rerun CDP gate 12/12, sha fb734816 matches builder. DONE.
