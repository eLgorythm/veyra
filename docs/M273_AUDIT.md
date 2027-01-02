# M273 Audit — Headless Rendering Optimization, Fase 0

Audit only, 2027-01-02. Basis: local `2b758bd` (M272), public main
`477bfb0`. No production code changed. Spec: `docs/M273_PLAN.md`
(per-context normal/headless/headless-lite opt-in; eliminate, not
just postpone; differential oracle; M272 negctl; 8-context soak vs
120.5 MB; RSS = per-process delta, soak conditions identical).

## 1. Pipeline map (as built)

```
navigate/load_html → parse (veyra-html) → DOM (veyra-dom)
  → run_scripts (veyra-js/Boa) → after_js drain → mark_style_dirty
style:  StyleEngine + StyleMap        (veyra-style, persistent M269)
layout: LayoutEngine → LayoutTree     (veyra-layout, cached, dirty-flag)
paint:  PaintEngine → DisplayList     (veyra-paint, cached, dirty-flag)
composite: Compositor layers+raster   (veyra-compositor, lazy, M272 damage)
output: composite_png / print_pdf / screenshot (CDP actor, BiDi dispatch)
```

- **One rendering stack per Engine, for the ACTIVE tab only.**
  `Engine` (veyra-engine-api lib.rs:1494) owns exactly one
  `style_engine/style_map`, `layout_engine`, `paint_engine`,
  `compositor: Option<…>` (lazy), `compositor_dirty`. Tabs/contexts
  (`Tab::browser_context_id`, veyra-core) share it; background tabs
  get JS tick + `after_js_for` invalidation but never layout/paint.
  Consequence: per-context policy resolves via active tab's context;
  retained layout/paint/raster memory is already O(1 tab), not
  O(contexts). Lite's memory win is therefore bounded — see §6.
- **Invalidation chain is already lazy/coarse:** `mark_style_dirty`
  → layout dirty → paint dirty → `compositor_dirty=true`
  (lib.rs:3314). Nothing recomputes until `layout()`/`paint()`/
  `ensure_compositor()` is called; each is cached + dirty-gated,
  `layout_count`/`paint_count` only move on real rebuilds.
- **Layout lifecycle:** `layout(w,h)` → `apply_viewport` (global,
  pushed to every runtime) → `computed_styles()` if dirty →
  `LayoutEngine::layout` (rebuild only if doc/style-version/
  viewport/dirty changed) → on rebuild only: `refresh_geometry_map`
  + `refresh_scroll_info` → `layout_frames` (every call while frames
  exist) → @container feedback relayout (once, guarded).
- **Paint/composite:** `paint()` lays out first, canvas-bitmap resync
  on tab switch, cached display list. `ensure_compositor()` paints,
  rebuilds layers only when dirty/viewport changed; M272
  `set_content` reconciles retained layers, chunk-diff damage rects,
  per-rect patch raster, occlusion skip, `rasterized_pixels`
  accounting (`LastRasterPixels`/`TotalRasterPixels` CDP metrics).
  Scheduler: 16.666 ms budget, explicit Instants, no vsync/thread.
- **Automation sync:** CDP actor screenshot → `composite_png(_clipped)`;
  BiDi captureScreenshot → same actor path; BiDi print → `print_pdf`
  (layout+composite_now). Hit-testing/scrollIntoView read geometry/
  scroll maps. All output paths already force layout+paint+composite
  synchronously — they are natural on-demand boundaries, unchanged.

## 2. The central assumption: layout-before-JS

Geometry APIs do **not** force layout. `getBoundingClientRect`,
`getClientRects`, `clientWidth/Height`, `offsetWidth/Height`, Range
rects read `layout_hook` → the geometry map, which is refreshed only
on layout rebuild. Correctness comes from `layout_before_js()`
(lib.rs:6100) called before every evaluate and every `tick_js`:
if dirty, full style+layout runs *before* script, whether or not the
script ever reads geometry. This is the single largest unnecessary
rendering cost in automation: mutate → evaluate (no geometry) →
layout paid anyway; timer tick with mutation → layout paid anyway.

**Hard constraint:** there is no synchronous force path from inside
a Boa native callback back into `Engine::layout` (runtime is
borrowed; Engine owns the layout stack). Fase 2 must choose:
(a) geometry hook over shared `Rc<RefCell<…>>` state that can run
style+layout on first geometry read (reentrancy audit: DOM/style
borrows during script), or (b) keep pre-JS layout only when a cheap
static/heuristic signal says geometry may be read — rejected as
fragile/fake. Recommendation: (a), scoped to lite mode first;
normal mode keeps `layout_before_js` byte-identical.

Other layout-always-available assumptions to audit in Fase 2:
scroll maps/adjust (M88), IntersectionObserver/ResizeObserver
delivery timing, rAF callbacks (tick-driven), WAAPI/animation
sampling, `elementFromPoint`, selection/caret rects, container
feedback, frame geometry merge (M184), print/screenshot (safe:
explicit force), AX tree (ax.rs reads layout? verify), find-in-page.

## 3. Unnecessary work inventory

| Work | When paid today | Lite elimination |
|---|---|---|
| Style+layout before every evaluate/tick when dirty | any mutation | defer; force on geometry read (§2a) |
| `layout_frames` every `layout()` call | frames exist | only when frame geometry consumed/dirty |
| Display list retained | after first paint | don't build until visual output; drop after |
| Layer rasters retained (M272) | after first composite | no compositor allocation until output |
| Canvas bitmap snapshot on paint | tab switch | only on visual output |
| Geometry+scroll maps retained | after layout | keep (small, needed for force correctness) |
| Image cache / decoded images | shared per Engine | out of scope tier 1 (network semantics) |

Already eliminated (do not re-claim): background-tab rendering,
clean-tree relayout, unchanged-content re-raster (M272, 0 px),
small-mutation full raster (M272 ≤5%).

## 4. Dependency map

```
Fase1 policy ──► Fase2 deferred layout ──► Fase3 paint elimination
      │                    │                        │
      └──── Fase4 metrics (counters at layout/paint/composite seams)
                           │
                    Fase5 oracle+negctl+soak (needs 2+3+4)
```
- Fase 1: `RenderingMode` per browser-context id (map on Engine,
  default normal; headless = current behaviour label), resolve via
  active tab; CDP/BiDi opt-in surface decided with El (no silent
  default change; unknown mode = error, never fallback-fake).
- Fase 2: §2(a) force-on-geometry hook + skip `layout_before_js`
  in lite + invalidation preserved (dirty flags already accurate);
  forced-reason tagging at each boundary.
- Fase 3: lite `paint()`/composite only from output APIs; release
  display list + compositor after output (configurable retain=off);
  M272 damage only computed when a retained raster exists.
- Fase 4: counters `layout_execution/forced/deferred+reason`,
  `paint_execution/skipped`, `compositing_execution`,
  `rendering_cpu_time` (Instant around seams, lite+normal);
  RSS = process delta sampling in soak harness, **not** per-context
  fiction. Expose via existing Performance.getMetrics subset.
- Fase 5: differential oracle (rect/screenshot-pixel/hit-test/DOM/
  computed-style/JS identical normal vs lite), M272 negctl
  (`2dc0d761`, CDP 3/9 expected-fail shape), 8-context soak,
  normal-mode regression battery/gates unchanged.

## 5. Baselines (reproducible)

- Soak harness exists: `tools/benchmark/soak.mjs [binary] [seconds]
  [contexts]` — Playwright connectOverCDP, fixture page (h1 + 10k
  loop script), repeated `goto` rounds across N contexts, RSS from
  `/proc/<pid>/status` VmRSS, reports before/contexts/end/peak +
  per-context delta. **120.5 MB baseline conditions:** 8 contexts,
  release binary, Fedora run 2027-01-01 (31.6→120.5 MB plateau,
  ±3.23 MB/context added, ±35 MB/tab incl. base process). Exact
  seconds/rounds of that run must be re-recorded before Fase 5
  comparison; comparison valid only same binary class, workload,
  duration, machine conditions. Re-run baseline on M272 binary
  first, then lite, same session conditions.
- Counters baseline: `layout_count`, `paint_count`,
  `Last/TotalRasterPixels` already observable — Fase 4 extends,
  does not replace.
- Honest expectation (from §1 O(1-tab) retention): tier-1 lite win
  is mostly **CPU** (skipped style/layout/paint on mutate-evaluate
  loops) + retained raster/display-list release; RSS win per added
  context is likely small because contexts already don't retain
  rendering state. Soak must report that plainly if so — acceptance
  is demonstrable eliminated work + identical outputs, RSS reported
  actual, not promised.

## 6. Risks / remainders

- §2(a) reentrancy is the make-or-break; if hook-force proves
  unsound, lite tier 1 shrinks to paint/composite elimination only
  and layout deferral waits for an Engine/runtime restructure.
- Observer/rAF timing semantics under deferred layout: spec
  rendering steps vs current tick model — differential oracle must
  include IO/RO/rAF fixtures, differences investigated, no tolerance.
- Viewport is global (apply_viewport): per-context viewport already
  not isolated; lite must not worsen or silently claim isolation.
- SW (M270/M271), print raster-only, JS-uninterruptible +
  head-of-line parked items untouched by HRO.

## Verdict

Fase 0 complete. Proposed order Fase 1→2 (hook-force spike first,
gate: geometry oracle) →3→4→5. No production code changed.
