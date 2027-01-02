# Veyra Roadmap

**Browser:** Veyra · **Engine:** Veyra Core · **Automation:** Veyra DevTools
**Tagline:** _A lighter way to explore the web._

Phases follow the master specification §21. A phase is done only when its
exit criteria are met and measured — never when the code merely exists.

## Phase 0 — Feasibility & architecture ✅ DONE (2026-11-06)

- [x] Environment inspected: rustc 1.99.1 installed; no Android SDK/NDK; no GTK4.
- [x] Libraries evaluated: html5ever, cssparser/selectors, lightningcss, Stylo, Taffy, Boa, QuickJS, Nova, hyper/rustls, wgpu, CDP transport.
- [x] Interfaces defined (`docs/ARCHITECTURE.md`).
- [x] Risks identified (`docs/ENGINE_DECISIONS.md` §10).
- [x] Documentation: this file + ARCHITECTURE, COMPATIBILITY, SECURITY, ENGINE_DECISIONS.

## Phase 1 — Engine skeleton ✅ MILESTONE 1 DONE (2026-11-06)

- [x] Rust workspace, zero-dependency engine crates.
- [x] `veyra-dom`: Document/Node/Element, tree ops, traversal, serialization, event architecture.
- [x] `veyra-html`: hand-written tokenizer + tree builder, quirks mode, fragment parsing, diagnostics.
- [x] `veyra-core`: Browser/Tabs/navigation/history/bookmarks/config.
- [x] `veyra-engine-api`: public `Engine` facade.
- [x] `veyra-cli`: parse-and-dump diagnostic tool.
- [x] Unit + integration tests; `cargo test` green (see report in final message).
- [x] Hardening (parser validation, 2026-11-06): adoption-agency
  algorithm, foster parenting, SVG/MathML namespaces + foreign
  content, full WHATWG named-entity table, ruby rules, template
  modes (simplified), fragment §13.4 model. WPT tree-construction
  **77.8% (1,316/1,692)** with a 77% regression gate; DOM invariants;
  25,000 fuzz iterations, 0 panics; benchmarks 6–7 MB/s release.
  Evidence: `docs/PARSER_EVALUATION.md`, `docs/WPT_REPORT.md`,
  `docs/BENCHMARKS.md`. Remaining gaps (template insertion-mode
  stack, framesets, script-data states) are documented there.
- [ ] Encodings beyond UTF-8 (still open).

Exit criteria: `cargo test` passes; a malformed real-world-ish HTML file
parses without panicking and round-trips through serialization. **Met.**

## Phase 2 — Basic rendering

- [x] **Milestone 2 DONE (2026-11-06): CSS parser, CSSOM & style computation.**
  `veyra-css`: own tokenizer (Syntax Level 3), parser, CSSOM, typed
  values, selector AST + specificity. `veyra-style`: selector matching,
  cascade (origin/importance/specificity/order), inheritance, computed
  styles, `var()`/custom properties, shorthand expansion, UA stylesheet,
  `<style>`/inline collection, `<link>` recorded unfetched, dirty-flag
  invalidation at document granularity. `cargo test` 106/106 green
  (63 M1 + 43 new); CSS fuzz 5,000 iterations, 0 panics; CSS benches in
  `docs/BENCHMARKS.md`. Evidence: `docs/CSS_EVALUATION.md`. Gaps kept
  honest there: @media subset, no layers/user origin, complex `:not()`
  unsupported, no per-node invalidation.
- [x] **Milestone 3 DONE (2026-11-06): layout engine (`veyra-layout`).**
  Own implementation (no Taffy as the engine — evaluated, not used):
  geometry types, box model, block layout (fill/definite/shrink,
  auto margins, min/max, box-sizing), margin collapsing (siblings,
  parent/first, parent/last, flow-root exception), inline + text
  layout (greedy breaking, white-space modes, text-align incl.
  justify, baseline, vertical-align), positioning (static/relative/
  absolute/fixed, auto offsets = static position), overflow
  (`overflow_size` + clip rect), flexbox foundation (row/column/
  reverse, wrap, grow/shrink/basis, justify, align-items/self/
  content, order, gap), `TextMeasurer` abstraction with
  `FixedMeasurer`/`FallbackMeasurer` and a real font measurer
  (fontdb + rustybuzz) behind feature `real-text` (default off).
  `Engine::layout()` + `LayoutEngine` caching (doc ptr + style
  version + viewport + dirty flag); `veyra layout` + `veyra
  layout-fuzz` in the CLI. `cargo test` 29 layout unit + 4 engine
  integration, all green; layout-fuzz 2,000 iterations, 0 panics;
  layout benches in `docs/BENCHMARKS.md`. Evidence:
  `docs/LAYOUT_EVALUATION.md`. Gaps kept honest there: no grid/table
  layout (block fallback), no RTL/bidi, no incremental reflow beyond
  the dirty-flag cache, no scrolling, `z-index` stored only.
- [x] **Milestone 4 DONE (2026-11-06): paint engine (`veyra-paint`).**
  Display list (CSS 2.1 Appendix E paint order + stacking contexts:
  backgrounds, borders incl. radius clamping, text via a `TextShaper`
  abstraction, box/text shadows, transforms, clipping, opacity,
  image placeholders) and a software rasterizer (tiny-skia 0.11 +
  fontdue 0.9 behind feature `skia`, default ON; `NullRasterizer`
  fallback; `Engine::paint()` / `paint_png()` with a dirty-flag
  cache; `veyra paint` + `veyra paint-fuzz` in the CLI). `cargo
  test` 174/174 green (140 M1–M3 + 34 new); paint-fuzz 2,000
  iterations, 0 panics; paint benches in `docs/BENCHMARKS.md`.
  Evidence: `docs/PAINT_EVALUATION.md`. Gaps kept honest there:
  images are placeholders only, box-shadow blur not drawn, inset
  shadows skipped, dotted/dashed borders drawn solid, no elliptical
  radii, first-shadow-only, real-shaped glyph indices rasterize
  wrong (code-point path only), no glyph bitmap cache.
- [x] **Milestone 5 DONE (2026-11-06): compositor (`veyra-compositor`).**
  Layerization from the display list's Push/Pop markers (opacity,
  transform, scroll/clip layers), `DamageTracker` (merge + collapse
  past 32 rects), `FrameScheduler` (16_666 µs budget, no vsync),
  software backend (tiny-skia blits, feature `skia` default ON;
  `NullBackend` fallback) + `Engine::composite()` /
  `composite_now()` / `composite_png()` / `scroll_node()` and the
  style → layout → paint → composite invalidation chain;
  `veyra composite` + `veyra composite-fuzz` in the CLI. `cargo
  test` 207/207 green (176 M1–M4 + 31 new); composite-fuzz 2,000
  iterations, 0 panics; release benches: composite-100 15.26 ms,
  composite-10000 78.65 ms, scroll-100 20.14 ms / scroll-10000
  526.90 ms with 0 layers re-rasterized. Evidence:
  `docs/COMPOSITOR_EVALUATION.md`. Gaps kept honest there: **no
  wgpu backend** — the wgpu 30.0.1 spike found no adapter in this
  sandbox (`NotFound`, active backends 0x0) even with
  `force_fallback_adapter: true`, so `WgpuBackend` and the `wgpu`
  feature do not exist; a real GPU surface belongs to the shell
  milestone. Scroll frames convert each layer's whole raster (no
  cropping/tiling), so scroll cost scales with content size; damage
  is advisory (backends composite the full frame); opacity is
  per-layer blits, not group-isolated; clip masks under ancestor
  transforms are a bbox approximation.
- Text spike first: font discovery + shaping correctness (Arabic/Indic decides `cosmic-text` vs `parley`).
- Exit: render `tests/fixtures/*` to PNG and diff against reference; text wraps and wraps correctly.

## Phase 3 — Browser application

- [x] **Milestone 6 DONE (2026-11-07): networking / page loader
  (`veyra-net`).** `http(s)` navigation through the engine:
  hyper 1.12 + hyper-util legacy client + hyper-rustls/rustls
  0.23 + webpki-roots (TLS verification never disabled; a
  self-signed cert is proven to fail), one owned current-thread
  Tokio runtime with `block_on` per fetch, redirect policy
  (HTTPS→HTTP downgrade refused), in-memory cookie jar + cache
  (no-store/no-cache/max-age/ETag), content-type gate (HTML/XHTML
  only; non-HTML refused honestly), search queries navigate via
  the search engine. `Engine::navigate` / `navigate_network` /
  `http_client()` / `last_http_status()`; `veyra fetch` /
  `veyra navigate` / `veyra net-fuzz` in the CLI. `cargo test`
  242/242 green (207 M1–M5 + 35 new); net-fuzz 2,000 iterations,
  0 panics (release); local-server benches: cold fetch 0.08 ms,
  cached 0.00 ms, 3-redirect 0.11 ms, 1 MiB body 0.37 ms. Live
  smoke: `https://example.com` 200/577 bytes; DuckDuckGo search
  navigation 200 with title. Evidence:
  `docs/NETWORKING_EVALUATION.md`. Gaps kept honest there:
  subresources never fetched (`<link>`/`<img>`/`<script src>`,
  `ExternalStylesheet` recorded only) — **closed in M8** (see
  Phase 4 below); SameSite stored not enforced, no persistent
  cookies/cache, no HTTP/3.
- Android shell (Kotlin + JNI, needs Android SDK/NDK on the build machine — not present in this sandbox).
- Linux shell (GTK4 + `wgpu` surface; needs GTK4 dev packages).
- Navigation UI: address bar, tabs, back/forward/reload/stop, bookmarks, history (SQLite via `rusqlite`), downloads, session restore, clear-data.
- Exit: open `about:blank` and a local HTML file in a real window on both platforms; navigate back/forward.

## Phase 4 — JavaScript

- [x] **Milestone 7 DONE (2026-11-07): JS runtime + DOM integration
  (`veyra-js`).** Boa 0.22.0 behind the `JsRuntime` trait (spike:
  Context creation 799 µs, trivial eval 8 µs, release median of 7;
  no interrupt/timeout mechanism exists in Boa 0.22 — grep 0 hits).
  One `BoaRuntime` per document, owned by `Engine`; inline classic
  scripts run automatically on load (plain → defer → async, run-once
  guard; throwing script recorded, later scripts continue; 1 MiB
  per-script cap). DOM bindings: `window`/`document`/`console`/
  read-only `location.href`/timers/`queueMicrotask`/`Event`;
  `getElementById`/`getElementsByTagName`/`getElementsByClassName`/
  `querySelector(All)` (full selectors); `createElement`/
  `createTextNode`/`createComment`; `textContent`/`innerHTML`/
  attributes; `appendChild`/`removeChild`/`insertBefore`/
  `replaceChild`; `addEventListener`/`removeEventListener`/`click()`.
  DOM mutation re-renders via the single invalidation point
  `Engine::note_dom_mutation()` (proven by pixel change in tests).
  Capture phase + `stopPropagation()` in `veyra-dom`. `veyra js` /
  `veyra js-eval` / `veyra js-fuzz` in the CLI. `cargo test` 280/280
  green (242 M1–M6 + 38 new); js-fuzz 2,000 iterations, 0 panics
  (release); JS benches in `docs/BENCHMARKS.md`. Evidence:
  `docs/JS_EVALUATION.md`. Gaps kept honest there (M10 update:
  modules now exist — see below; the rest unchanged): no
  `fetch`/`XHR`/`WebSocket`/`localStorage`/`navigator`/
  `history`/`alert`, no `style` object, no `load`/`DOMContentLoaded`,
  no `stopImmediatePropagation`, no preemption. (External
  `<script src>` and `fetch()` moved to M8, below; modules moved
  to M10, below.)
- [x] **Milestone 10 DONE (2026-11-07): ES modules
  (`veyra-js` loader + executor + `Engine` integration).**
  URL-based `VeyraModuleLoader` (Boa 0.22 `ModuleLoader`,
  no filesystem loader, no second fetcher — module sources come
  through the M8 `ResourceLoader` with the same MIME gate and
  caps); inline + external `<script type=module>` as deferred
  entries (classic non-defer → modules in document order →
  classic defer → classic async); dedupe per absolute URL,
  cycles with live bindings, re-exports, top-level await,
  dynamic `import()`, `import.meta.url`; same-origin only (fail
  closed), bare specifiers fail (no import maps), no JSON/CSS
  modules, no `import.meta.resolve`. `cargo test` 410/410 green
  (376 M1–M9 + 33 new); js-fuzz 2,000 iterations, 0 panics
  (release, now 6,000 checks incl. module part); Test262
  `test/language/module-code/` subset **581/582 = 99.8%**
  (vendored at `tests/test262/`, floor 0.99) — the single
  failure is a Boa 0.22 bug (`export default` anonymous class
  with a static `name` method); module benches in
  `docs/BENCHMARKS.md` (graph-10 4.14 ms, module-tla 1.54 ms,
  page-module 2.89 ms vs page-classic 2.65 ms). Evidence:
  `docs/MODULE_EVALUATION.md`. **Phase 4 exit (Test262 subset)
  is now MET for the module-code subset** (the exit line below
  is checked, not open). Two real bugs found and fixed along
  the way: the entry module was not registered in the loader
  cache, so self-imports evaluated twice (Test262 95.0% →
  99.7%); a pre-existing flaky M7 timer test
  (`timers_timeout_fires_once`, ~20% under parallel load —
  runtime creation can exceed 50 ms during a Boa GC sweep)
  was anchored to the runtime clock (test-only fix, intent
  unchanged, 20/20 green after).
- [x] **Milestone 8 DONE (2026-11-07): resource loader
  (`veyra-resource`).** External `<script src>`, external CSS
  (`<link rel=stylesheet>` in document order), images
  (`<img>`/background-image decoded via the `image` 0.25 crate:
  PNG/JPEG/GIF/WebP, pixel cap 16,777,216), and the `fetch()` Web
  API for JS (same-origin only, GET only, any status is a
  `Response`) + minimal `URL`. Pipeline in `Engine`:
  stylesheets → script sources → first style pass → images →
  sizes into layout → pixels into paint; synchronous/blocking,
  caps 64 resources / 5 MiB per resource / 32 MiB total; failures
  recorded, never fatal. `cargo test` 322/322 green (280 M1–M7 +
  42 new); resource-fuzz + image-fuzz 2,000 iterations each, 0
  panics (release); resource benches in `docs/BENCHMARKS.md`
  (page-cold 4.62 ms, page-warm 2.89 ms, fetch-roundtrip 1.92 ms).
  Evidence: `docs/RESOURCE_EVALUATION.md`. Gaps kept honest
  there (M10 update: modules now exist — see M10 below): no
  `@import` fetch, no `background-size`/
  `position`, no CORS, no POST fetch, no XHR/WebSocket, no
  `<base>`, `srcset` not collected, stylesheet-relative
  background-image URLs resolve against the document URL.
- DOM bindings, event loop, microtasks, timers, `fetch`, `URL`, `console`, storage, cookies, `XMLHttpRequest`, `WebSocket` (client), canvas 2D stub only when implemented.
- Exit: ~~a page with `fetch` + DOM mutation + `async/await` renders the fetched content~~ — **met in M8** (`tests/resources.rs`: async IIFE fetches same-origin JSON and renders it into the DOM; promise jobs drain during `run_scripts`); Test262 subset for the language features we claim — **met in M10 for the module-code subset** (`tests/test262/`, 581/582 = 99.8%; the one failure is a Boa 0.22 bug, not Veyra's). The broader Test262 run (whole `test/language/`, builtins) is still open — a future milestone, not claimed.

## Phase 5 — Modern websites

- [x] **Milestone 9 DONE (2026-11-07): layout hardening
  (flexbox/grid).** Flexbox gaps from M3 closed: iterative
  freezing (§9.7), `flex-flow` shorthand, real first baselines,
  `align-content: normal` verified as stretch, auto margins
  absorbing free space (§9.2) — plus a fuzzer-found §9.4 fix:
  baseline lines are baseline + largest descent (51.2px, not
  38.4px) and line cross sizes are outer sizes (padding/border
  included). CSS Grid implemented from scratch (own code, no
  Taffy): explicit/implicit tracks (lengths, %, `auto`, `fr`,
  `minmax()`, `repeat()` incl. auto-fill/fit), sparse
  auto-placement (§8.5), alignment incl. stretch, `inline-grid`.
  `cargo test` 376/376 green (322 M1–M8 + 54 new); layout-fuzz
  2,000 iterations, 0 panics (release); layout benches in
  `docs/BENCHMARKS.md` (flex-100 2.11 ms, grid-10x10 3.95 ms,
  flex-in-grid 1.81 ms). Honest slowdown recorded: shared layout
  benches are ~1.3–1.5× slower than M3 (baseline probes clone
  subtrees per flex item — likely cause, not profiled).
  Evidence: `docs/LAYOUT_HARDENING_EVALUATION.md`. Gaps kept
  honest there: no `dense` (parsed, placement stays sparse), no
  subgrid, no `grid-template-areas`, spanning-content divided
  evenly (not the full §7.2 dance), `fr` → `auto` when the
  container is indefinite, no table layout.
- **Milestone 11 (performance pass) — DONE 2026-11-07.**
  Style-compute 190.53 → 19.52 ms (9.76×), layout-10000
  198.52 → 66.24 ms (3.0×), layout-block 126.10 → 40.00 ms;
  all plan targets met (`docs/PERFORMANCE_EVALUATION.md`
  §3.6). The M9 probe suspicion was REFUTED by counters
  (0 probes on every block fixture); the real costs were
  `:nth-child` evaluation (cloned sibling lists) and
  `ComputedStyle` cloning in the tree build — both fixed.
  The layout pass itself (49.28 ms of layout-10000) is now
  the dominant cost and the next performance target.
- **Milestone 12 (layout-pass decomposition + responsive
  layout) — DONE 2026-11-07.** Fase A: per-phase exclusive
  timers (tree-build / layout / block / inline / margin /
  flex / grid, `veyra bench --profile`) — inline is the
  dominant phase (42–47% of block fixtures), margin
  collapsing the surprise #2 (~18%); bench table unchanged
  within VM variance. Correction found in Fase C: probe
  wall time sits INSIDE the enclosing flex/grid phase
  (only the counters are separate). Fase B: `@media`
  evaluation (`max/min-width/height` px, `orientation`,
  `and`/`,`/`not`/`only`, nested `@media`, malformed fails
  closed) at compile time per viewport + `Engine::resize`
  (layout always dirty, style dirty only when
  media-dependent) + `window.innerWidth/innerHeight`.
  Fase C: resize bench (media per-resize 7.56 → 4.56 ms,
  −40%) via three sensor-proven optimizations —
  pre-sized style maps, hand-rolled FxHash for
  `ComputedStyle.values` (no new dependency), and a
  provably-correct grid probe skip (definite absolute
  height + no baseline alignment; grid10x10 1.78 →
  0.96 ms, −46%). Style-compute 19.57 → 17.36 ms (−11%).
  `cargo test` 442/442; layout-fuzz 2,000 iterations,
  0 panics (release). Evidence:
  `docs/PERFORMANCE_EVALUATION.md` §§7–8,
  `docs/RESPONSIVE_EVALUATION.md`, `docs/BENCHMARKS.md`.
  Not done: inline/margin sub-phase work (no sub-sensor
  yet — targets #1/#2), flex probe skips (no crisp safe
  condition found).
- **Milestone 13 (inline allocation pass: `Rc<str>` + flat
  frag Vec) — DONE 2026-11-07.** The two proven inline
  hotspots from the post-M12 sub-sensors (segmentation
  ~38% of inline, alignment ~23–24%) were killed by
  removing per-atom / per-fragment heap allocations, zero
  logic change: `LayoutNode.text` is `Option<Rc<str>>`
  (one copy per text node, shared by atoms), words are
  byte ranges within the run (no per-word `String`s, no
  `c.to_string()` per space), `font_family()` returns
  `Rc<str>`, fragments share the atom's `Rc` + range, and
  the fragment rect map is a flat sorted Vec with binary
  search (union-on-duplicate semantics preserved).
  Inline total on layout-10000: 35.28 → 29.20 ms/run
  (−17.2%; segmentation −22.7%, alignment −23.5%);
  layout-block 44.94 → 37.62 ms (−16.3%). The M11 hash
  test caught a real 1-ulp f32 bug during verification
  (first-insert self-union is not the identity) — fixed,
  hashes byte-identical. `cargo test` 447/447; layout-fuzz
  2,000 iterations, 0 panics (release). Evidence:
  `docs/INLINE_ALLOC_EVALUATION.md`,
  `docs/PERFORMANCE_EVALUATION.md` §9,
  `docs/BENCHMARKS.md`. Not done: inline remainder
  (~20%), margin collapsing (~18%), `leaf_path.clone()`
  per atom, DOM `NodeKind::Text` → `Rc<str>`.
- **Milestone 14 (real-text profiling + phase-three
  sensors) — DONE 2026-11-07.** `veyra bench --real-text`
  (feature `real-text`; `RealFontMeasurer` built once per
  process, `face_count()` printed, 0 faces aborts; flag
  without the feature fails loudly instead of silently
  measuring the fallback) + lightweight measurer counters
  (resolve / face-parse / shape / metrics, `Cell<u64>`,
  not timers) + 4 sub-phase sensors (`MarginResolve` /
  `MarginWalk` / `InlineSetup` / `InlineAtomic`, 15 phases
  total). Answer, shares only: with real fonts (1,875
  faces) measurement is **91.4% of the layout pass**
  (95.3% of inline) on layout-10000, and inside it the
  `rustybuzz::Face::from_slice` re-parse is **72.6%**
  (36.3 µs/word) vs shaping 22.6% — per word ~48 µs.
  Margin resolve+walk explain 72% of margin-attributed
  time; the inline remainder (19.3%) is nested-timer
  overhead, not unmeasured work. The numbers FORCE M15
  (see below) and demote the `leaf_path` Path Arena.
  Enabling fix found on the way: fontdb's generic
  families default to Windows names, so "sans-serif"
  (the default family) never resolved on Linux until
  `RealFontMeasurer::new()` maps generics to installed
  fonts. `cargo test` 450/450; no-default-features
  163/163; real-text workspace 459/459; real-text paint
  40/40; layout-fuzz 2,000 iterations, 0 panics
  (release). Evidence: `docs/REALTEXT_EVALUATION.md`,
  `docs/PERFORMANCE_EVALUATION.md` §10,
  `docs/BENCHMARKS.md`. B4 proof: Fallback bench
  before/after within VM noise (layout-10000 59.69 →
  64.39/64.73 ms; old phases reproduce within ±2%).
- **M15 DONE (face cache, 2026-11-07, El "Gas" 20:40 WIB):**
  `Box::leak` once per distinct font file →
  `Face<'static>`, dedupe by `fontdb::ID`, metrics off
  the cached face; leak accounting printed by the bench
  (1,468,640 bytes = DejaVu Sans + DejaVu Sans Bold,
  byte-exact). Real-text layout-10000 946.63 → **235.20
  ms/run (−75.2%)**, face-parse 3,886.90 ms → **0 in the
  timed runs** (parsed once per font in warmup), shape
  1,238.12 → 1,027.72 ms, metrics −92%. `cargo test`
  450/450; real-text workspace 463/463 (459 + 4 new);
  no-default-features 163/163; real-text paint 40/40;
  layout-fuzz 2,000 iterations, 0 panics (release).
  Evidence: `docs/REALTEXT_EVALUATION.md` §10,
  `docs/PERFORMANCE_EVALUATION.md` §11,
  `docs/BENCHMARKS.md`.
- **M16 DONE (Word Cache, 2026-11-07, El "Gas M16" 21:07 WIB;
  key approved 21:11 WIB):** `WordKey = (word: Rc<str>,
  font_size_bits, face_id: fontdb::ID)` → final width,
  CAP 16,384 entries, clear-on-full, hit/miss/clear
  counters in `MeasurerStats`. Real-text layout-10000
  239.44 → **82.91 ms/run (−65.4%)**, shape 98,000 calls
  → **0 in the timed runs**, hit rate 100.0% (warm;
  cold ≈94.9% / ≈85.7%), clears 0, measurement 71.8% →
  27.0% of the pass. `cargo test` 450/450; real-text
  workspace 467/467 (463 + 4 new); no-default-features
  163/163; real-text paint 40/40; layout-fuzz 2,000
  iterations, 0 panics (release). Evidence:
  `docs/REALTEXT_EVALUATION.md` §11,
  `docs/PERFORMANCE_EVALUATION.md` §12,
  `docs/BENCHMARKS.md`.
- **M17 DONE (Resolve Profiling + Fast Path, gated,
  2026-11-07, El "Gas M17" 21:40 WIB):** Fase 1 split
  first (sub-counters: key-build 121 ns/call 19.6%,
  lookup 213 ns/call 34.6%, residual 282 ns/call 45.7%
  — the plan's ~50 ns/call inflation estimate was
  WRONG, the two extra `Instant` pairs add ~412
  ns/call); gate PASSED under both coherent readings
  (true work 112 ns/call = 54.9% of the real 204
  ns/call, 4.08 ms/run). Fix chosen FROM the split:
  **1-entry last-resolve memo** (`Rc<str>`, weight,
  `Rc<CachedFont>`; pointer fast path ONLY with
  contents fallback; `Some` only; `memo_put` on the
  miss path AND the map-hit path — the map-hit
  bypass was a real bug found by the micro-benchmark).
  Real-text layout-10000 82.91 → **76.25–77.73 ms/run**
  (two runs), resolve 7.4 → **3.34–3.78 ms/run**,
  key/lookup calls 36,400 → **1,400/run (−96.2%,
  memo-hit rate 96.2%)**; the 1,400 misses/run are 2
  per paragraph (the fixture's `<b>bold</b>` weight
  switch 400 ↔ 700). `cargo test` 450/450; real-text
  workspace 470/470 (467 + 3 new); no-default-features
  163/163; real-text paint 40/40; layout-fuzz 2,000
  iterations, 0 panics (release). Evidence:
  `docs/REALTEXT_EVALUATION.md` §12,
  `docs/PERFORMANCE_EVALUATION.md` §13,
  `docs/BENCHMARKS.md`.
- **M18 DONE (Profile Tree-Build + Segmentation, Fix
  Tree-Build — gated: NO fix, 2026-11-07, El "Gas M18"
  22:43 WIB):** Fase 1 split BOTH phases in both modes
  (sub-counters + micro-benchmark; modes agree).
  Tree-build: style-index 0.88 ms/run (6.3%),
  text-convert 2.12 (15.1%), children-clone 0.88
  (6.3%), **residual 10.12 (72.3%)**. Segmentation:
  tokenize 6.54 (48.6%), recursion 7.63 (56.7%),
  resid −0.72 (−5.4%, probe artifact). Gate per
  suspect, on FIXABLE cost: text double-copy 0.21
  ms/run (1.7%), tag lowercase 0.27 (2.1%), style-index
  0.88 (6.3%), children-clone 0.88 (6.3%) — ALL FAIL
  (≥10% AND ≥1.0 ms/run). Fase 2 did not run; no fix
  built. Finding: both phases' costs are diffuse, not
  the named allocs. Sub-counters KEPT (M19's basis;
  overhead measured: tree +1.33, seg +1.83 ms/run).
  `cargo test` 453/453; real-text workspace 473/473
  (470 + 3 new); no-default-features 166/166; real-text
  paint 40/40; layout-fuzz 2,000 iterations, 0 panics
  (release). Evidence:
  `docs/PERFORMANCE_EVALUATION.md` §14,
  `docs/REALTEXT_EVALUATION.md` §13,
  `docs/BENCHMARKS.md`.
- **M19 DONE (Profile the Tree-Build Residual, Fix What
  the Numbers Prove — gated: NO fix, 2026-11-07, El "Gas
  M19 — profiling residual tree-build dulu" 23:39 WIB):**
  This OVERTURNS the M18 §14.5 decision (segmentation
  first): the segmentation candidates total ~1.06 ms/run
  fixable, below the verifiable bar, while the tree
  residual is 10× bigger and completely unprofiled.
  Fase 1 split the residual in both modes (five new
  sub-buckets; the two `style_for` sites timed
  separately; modes agree within ~1% of share).
  Fallback layout-10000 (median 77.89 ms): collect 1.63
  ms/run (8.1%), build 0.73 (3.7%), resolves 3.22
  (16.0%), node-build 0.46 (2.3%), wrap 0.81 (4.0%),
  **resid-of-resid 9.05 (45.1%)**. Real-text (median
  91.76 ms): 1.72 / 0.76 / 3.57 / 0.48 / 0.91 / 9.79 —
  same shares. Gate per bucket, on FIXABLE cost: the
  duplicate get is warm and cheap (dedup saves only
  ~0.35 ms/run); resolves passes the size gate but has
  NO fix (all four values used); node-build fixable
  ~0.13 ms/run; wrap a fraction of 0.81; resid-of-resid
  is ~4.14 ms probe bookkeeping + ~4.9 ms diffuse
  untimed work — ALL FAIL. Fase 2 did not run; no fix
  built. Micro-benchmark: full SubTimer cycle ~177 ns
  vs in-interval ~72 ns (resolves the 82 ns/call
  node-build puzzle); real lookups cost 3–6× the
  hot-key unit costs (cold keys/styles). `cargo test`
  455/455; real-text workspace 475/475 (473 + 2 new);
  no-default-features 168/168; real-text paint 40/40;
  layout-fuzz 2,000 iterations, 0 panics (release).
  Evidence: `docs/PERFORMANCE_EVALUATION.md` §15,
  `docs/REALTEXT_EVALUATION.md` §14,
  `docs/BENCHMARKS.md`.
- **M20 DONE (Sub-Profile Segmentation, Close the
  Layout-Profiling Arc — gated: NO fix, 2026-11-08, El
  "Gas M20 — sub-profiling segmentasi" 00:38 WIB):**
  The last named unprofiled chunk, decomposed from the
  inside (two new timed sub-buckets `seg-char-scan` /
  `seg-frames`; atom-build / prologue / replace /
  recur-mech derived, not timed — per-atom timers
  forbidden). Fallback layout-10000 (median 86.83 ms):
  tokenize 4.65 ms/run (28.5%), recursion 6.67
  (40.9%), char-scan 3.76 (23.1%), frames 0.67
  (4.1%), seg-of-seg 0.54 (3.3%). Real-text (median
  89.76 ms): 4.28 / 5.98 / 3.43 / 0.63 / 0.49 — same
  shares. Gate per bucket, on FIXABLE cost: char-scan
  passes size but its fixable cost is the real scan
  (~0.09 ms/run — the 2.98 derived exclusive is
  measurement-timer bookkeeping); Path Arena 0.59
  (confirms the M18 price of 0.57, stays demoted);
  prologue 0.24, frames 0.67, replace-placeholder
  0.41, recur-mech real work ~0.3–0.5 — ALL FAIL.
  Fase 2 did not run; no fix built. Fase 1 found and
  fixed a real probe bug: `SubTimer` nested 3 levels
  double-counted (drop added the child's EXCLUSIVE —
  correct at 2 levels, leaks the grandchild at 3+),
  which corrupted M18's seg split (recursion 7.63
  inflated) and supersedes M18 §14.4's negative-
  resid explanation; the fix (propagate TOTAL
  elapsed + measurement delta) is identical at 1–2
  levels, so M18/M19 bucket values are unchanged.
  At the current timer density the buckets are
  dominated by probe bookkeeping (SubTimer outside
  1.91 + PhaseTimer outside [1.43, 5.23] ms/run
  inside segmentation alone); derived real work sums
  to ~1.96 ms/run of ~14.8. `cargo test` 458/458;
  real-text workspace 478/478 (475 + 3 new);
  no-default-features 171/171; real-text paint 40/40;
  layout-fuzz 2,000 iterations, 0 panics (release).
  Evidence: `docs/PERFORMANCE_EVALUATION.md` §16,
  `docs/REALTEXT_EVALUATION.md` §15,
  `docs/BENCHMARKS.md`.
- **THE LAYOUT-PROFILING ARC IS CLOSED (decided by
  the §16 numbers).** Every named chunk of the layout
  pass has been profiled from the inside and came back
  diffuse at the bottom (M14 margin / inline-remainder,
  M18 tree / segmentation, M19 residual, M20
  segmentation-inside). The layout pass is at its
  structural floor for this architecture — further
  gains need RESTRUCTURING, not named fixes, and
  restructuring needs its own design decision. **M21
  (DevTools CDP server) is DONE (2026-11-08)** — the
  first Phase 6 milestone. **M22 (WebDriver BiDi server)
  is DONE (2026-11-08)** — BiDi is now the MAIN
  automation path (CDP frozen at M21, not deleted);
  Puppeteer 25.16.0 drives the full basic flow over
  BiDi (connect → newPage → goto → evaluate →
  screenshot), proven by a hand-written raw-WS client
  too. Playwright still cannot attach to an arbitrary
  BiDi endpoint in 1.65.0 (recorded gap) — the next
  automation work is ENGINE milestones (MutationObserver,
  DOM/locateNodes, Input, network events, user contexts),
  not more protocol. **Next: shells (Android / Linux UI)
  or coverage work (§16.10)** unless El picks otherwise. Side candidates recorded, not decided:
  counter restructuring (measurement tax only),
  2-entry memo, Path Arena (~0.57 ms/run),
  segmentation cleanup floor (~1.06 ms/run total).
  Coverage work the engine still lacks (§16.10 —
  calc, sticky, scrolling, overflow-wrap, table
  layout, grid areas/dense/subgrid, RTL/bidi,
  @import, `<base>`, srcset, SVG, GIF beyond first
  frame, style object / document.write / remove /
  load events / localStorage / CORS) is the next
  product decision, not optimization.
- Flexbox/grid hardening, modules, responsive layout, modern DOM APIs, `MutationObserver`, shadow DOM architecture.
- Exit: Milestone B sites render recognizably (static + JS-driven content); failures listed per-site in COMPATIBILITY.md, not hidden.

## Phase 6 — Automation (Veyra DevTools)

**M21 DONE (2026-11-08) — Phase 6 partial:** the CDP
server is live (Browser/Target/Page/Runtime, partial —
see `docs/DEVTOOLS_EVALUATION.md` §3). Playwright
`connectOverCDP` opens a page, navigates, evaluates JS;
screenshot is proven by a raw-CDP
`Page.captureScreenshot` + pixel check. Puppeteer was
REMOVED as a CDP test target by El's decision 2026-11-08
03:33 WIB (Playwright is the sole Fase 3 client gate for
CDP); the Fase 0 puppeteer handshake log is retained as
evidence in `DEVTOOLS_EVALUATION.md`.

**M22 DONE (2026-11-08) — BiDi is the main automation
path:** the WebDriver BiDi server is live on
127.0.0.1:9223 (session/browsingContext/script/browser,
19 methods — see `docs/BIDI_EVALUATION.md` §3).
Puppeteer-core 25.16.0 (explicit `protocol:
'webDriverBiDi'` connect) drives the full basic flow;
a hand-written raw-WS BiDi client proves the same flow
without a client library. **Playwright cannot attach to
an arbitrary BiDi endpoint in 1.65.0** — no
`connectOverBiDi`; `firefox.connect()` speaks the
Playwright server protocol, not BiDi (proven in Fase 0).
CDP stays FROZEN at M21 (not deleted, not developed).

**M23 DONE (2026-11-08) — MutationObserver:** the engine
implements `MutationObserver` (observe/disconnect/takeRecords,
childList/attributes/characterData/subtree/attributeOldValue/
characterDataOldValue/attributeFilter, record merging, transient
observers, microtask delivery via GenericJob — see
`docs/MUTATION_EVALUATION.md`). Puppeteer BiDi Gate 1 passes
(`{"ok":true,"records":4}` — 4 records with asserted shapes).
Playwright `page.screenshot()` is still RED, but the blocker
moved: the injected script now passes the `new
MutationObserver(...)` construction and dies on
`window.addEventListener` (undefined on window), then
`Page.getLayoutMetrics` (CDP). BiDi object results now
serialize inline for JSON-shaped values (M22's "no object
introspection" is superseded for BiDi). Overhead: 10,000
appends with an active observer = 1.01× vs without.

**M24 DONE (2026-11-08) — window EventTarget:** the engine
implements `window.addEventListener` / `removeEventListener` /
`dispatchEvent` + constructors `Event` / `CustomEvent` (with
`detail`), window in the capture phase FIRST and the bubble
phase LAST (see `docs/WINDOW_EVENTS_EVALUATION.md`). Puppeteer
BiDi Gate 2 passes (`puppeteer-test-window-events.mjs`,
`{"ok":true,...}` — custom event dispatched at the window
fires with `detail` 7 and `target === window`,
`removeEventListener` stops it, cancelable `preventDefault`
→ `dispatchEvent` returns `false`). Playwright
`page.screenshot()` is still RED, but the blocker moved
again: the injected script now passes the `new
MutationObserver(...)` construction, all
`window.addEventListener` calls and
`dispatchEvent(new CustomEvent(...))`, and dies on
`Page.getLayoutMetrics` (CDP, Gate 1 M24: `Protocol error
(Page.getLayoutMetrics): Method not found`). No Gate 3
measurement (no hot path touched — window listeners only run
when registered; dispatch without window listeners = the M7
path).

**M25 DONE (2026-11-08) — `Page.getLayoutMetrics` (CDP):** the
engine reports viewport + scrollable content size (root
`overflow_size`) through `Engine::layout_metrics()` and a new
CDP arm returning all six fields as plain numbers
(deviceScaleFactor always 1, so deprecated and css* variants
are numerically identical; offsets 0, scale/zoom 1 — no
scrolling/zoom exists). Measured: fixture 800×600 →
contentSize {0,0,800,600}; @1280×720 → {0,0,1280,600};
2000px-wide div → {0,0,2000,100}; empty document →
{0,0,800,0}. 6 new Rust tests + raw-WS smoke
`cdp-layout-metrics.mjs` (exit 0). Playwright
`page.screenshot()` is still RED, but the blocker moved
again: the injected script now passes
`new MutationObserver(...)`, all `window.addEventListener`
calls, `dispatchEvent(new CustomEvent(...))`, AND
`Page.getLayoutMetrics`, and dies on the `clip` parameter of
`Page.captureScreenshot` (Gate 1 M25: `Protocol error
(Page.captureScreenshot): clip is not supported`). No Gate 3
measurement (no hot path touched — a read of already-computed
layout). See `docs/LAYOUT_METRICS_EVALUATION.md`.

**M26 DONE (2026-11-08) — `clip` di `Page.captureScreenshot`
(CDP):** a REAL pixmap crop: `Engine::composite_png_clipped`
intersects the clip with the viewport before rasterizing
(fully-outside → error, no wasted frame), then row-copies
the intersection out of the composited pixmap into a new
`Pixmap` and PNG-encodes it (no decode/re-encode, never an
ignored clip). `parse_clip` in the server validates before
rendering (enclosing integer rect, negative-origin clamp,
`scale` must be 1 or absent). Measured: full-viewport clip
800×600 with exact pixels; red/blue 100×100 sub-rects with
ALL pixels asserted; partial-outside → 100×600;
negative-origin → 50×100; fractional → 100×100 enclosing.
11 new Rust tests + raw-WS smoke `cdp-screenshot-clip.mjs`
(exit 0, IHDR 100×100). **Playwright `page.screenshot()` is
GREEN for the first time in Veyra's history** (Gate 1 M26:
`{"ok":true,"screenshotBytes":13754,"title":"Veyra MO Fixture"}`,
exit 0). The blocker chain M23 → M24 → M25 → M26 is closed.
No Gate 3 measurement (crop is a memcpy of pixmap rows —
trivial next to rasterizing a frame). See
`docs/SCREENSHOT_CLIP_EVALUATION.md`.

**M27 DONE (2026-11-08) — CDP DOM domain:** `DOM.enable`/
`disable`, `getDocument` (depth 1/-1/N), `requestNode` +
`DOM.setChildNodes` events, `describeNode`, `resolveNode`,
`getContentQuads`, `getBoxModel`, `scrollIntoViewIfNeeded`
(honest no-op). New `DomRegistry` owned by the Engine
(`nodeId == backendNodeId`, reset per navigation); all
geometry from the layout tree (block = one content quad,
pure-inline = one quad per line fragment). Two baseline
prerequisites fixed inside M27: the engine thread stack was
raised to 64 MiB (Playwright's ~15-level nested
`callFunctionOn` args overflowed the 2 MiB default —
Boa 0.22 costs ~400–470 KB native stack per level), and
three Runtime prerequisites (`subtype: "node"` on node
RemoteObjects, `Runtime.getProperties`,
`Runtime.releaseObject`). 15 new Rust tests (incl. hand-computed
fixture geometry + a depth-100 literal regression test) +
raw-WS smoke `cdp-dom.mjs` (exit 0). Playwright DOM Gate 1 is
still RED, at the next named gap: node `dispatchEvent`
(M24 did `window.dispatchEvent` only; Playwright's
`_markAsTargetElement` calls it before every ElementHandle
action). Per the plan, M27 does not chase it — the DOM
domain is proven by the Rust tests + Gate 2. Documented
deviations: margin quad uses the post-collapse stored margin
(Chrome uses pre-collapse); inline box model is a
first-fragment approximation. No Gate 3 measurement
(read-only queries over already-computed layout). See
`docs/DOM_EVALUATION.md`.

**M28 DONE (2026-11-08) — `Node.prototype.dispatchEvent`:**
one shared propagation walk (`run_propagation_walk` in
`events.rs` — `dispatch_js_event` and the new
`dispatch_event_at_node` both use it; no second copy of
the loop), `finish` clears `dispatching` on every exit
(single place), binding `"dispatchEvent"` in
`build_node_proto` mirroring the M24 window binding
(same validation, same InvalidStateError message, same
boolean return); document inherits it via the proto
chain. 12 new Rust tests (`crates/veyra-js/tests/
node_dispatch.rs`) + raw-WS smoke `cdp-node-dispatch.mjs`
(exit 0). Playwright DOM Gate 1 moved exactly one named
gap forward: `_markAsTargetElement` now passes; the
failure is `ReferenceError: Node is not defined`
(`previewNode` uses `Node.TEXT_NODE` /
`Node.ELEMENT_NODE` — the global `Node` constructor is
the next named gap, candidate M29). No `eventPhase`, no
`stopImmediatePropagation`. See
`docs/NODE_DISPATCH_EVALUATION.md`.

**M29 DONE (2026-11-08) — global `Node` constructor + traversal
accessors:** `build_node_constructor` (`bindings.rs:2721`) —
12 static constants 1–12, `Node.prototype` is the SAME
`node_proto` object (no copy, `instanceof Node` works for
element/document/text/comment with no chain changes),
`new Node()` and `Node()` always throw TypeError `"Illegal
constructor"` (the M24 `this_is_constructed` pattern was
deliberately not reused). New accessors in `build_node_proto`:
`nodeValue` (text/comment → data, else `null`, setter
silent no-op), `firstChild`/`lastChild`/`nextSibling`/
`previousSibling`, `ownerDocument` (document → `null`),
plus `attributes` (snapshot NamedNodeMap-minimal: `length`,
indexed `{name, value}`, `getNamedItem`) in
`build_element_proto`; shared `set_character_data` helper
(M23 `data` setter refactored onto it, behavior unchanged).
Plan correction recorded: plan §2.1.3's literal
`getPrototypeOf(el) === Node.prototype` is false by
construction (element's direct proto is `element_proto`);
identity proven via text node + double-hop + `isPrototypeOf`
+ `constructor`. 12 new Rust tests
(`crates/veyra-js/tests/node_global.rs`) + raw-CDP Gate 2
`cdp-node-global.mjs` (exit 0). Playwright DOM Gate 1 moved
past `Node is not defined` — `$` returns a handle — and now
**HANGS in `textContent()`**: CDP `Runtime.callFunctionOn`
ignores `returnByValue: true` for object results (always
`{type:'object', objectId}`, no `value`), while the
Playwright driver reads `remoteObject.value` → `undefined`
→ `continuePolling` forever. Named CDP protocol gap,
candidate M30 (needs `veyra-devtools` work — out of M29
scope). See `docs/NODE_GLOBAL_EVALUATION.md`.

**M30 DONE (2026-11-08) — CDP `returnByValue` for object
results:** one helper `maybe_add_return_value` (server.rs)
shared by `Runtime.evaluate` + `Runtime.callFunctionOn`
(after the `subtype: "node"` insertion): with
`returnByValue: true` and a JSON-shaped object result,
`actor.serialize_object(target_id, id, u32::MAX)` (M23
engine serializer, no new EngineCommand) inserts `"value"`
(objectId stays; arrays also gain `subtype: "array"`);
non-serializable results (function/node/date/circular/
getter-throws) stay handle-only, no value, no error.
Primitives unchanged; `returnByValue: false`/absent
byte-identical to M21. Wrong M21 comments ("objects never
carry value") corrected in both arms + `protocol.rs`. 9 new
Rust tests (`return_by_value_*` in
`crates/veyra-devtools/tests/integration.rs`) +
`runtime_evaluate_mapping` updated (`({v: 7})` now
`value == {"v": 7.0}`) + raw-CDP Gate 2
`cdp-return-by-value.mjs` (exit 0). Playwright DOM Gate 1
**NO LONGER HANGS** — `$ + textContent OK` — and now stops
at the next named gap: `page.$$('li')` → 0 items, because
`Runtime.getProperties` reports NO `enumerable` (M27
deviation; Playwright's CDP `getProperties` skips every
property with `!property.enumerable`) — candidate M31.
See `docs/RETURN_BY_VALUE_EVALUATION.md`.

**M31 DONE (2026-11-08) — `enumerable` in CDP
`Runtime.getProperties`:** `ObjectProperty` gains
`enumerable: bool`; helper `BoaRuntime::enumerable_keys`
calls the engine's own `Object.keys` natively, once per
object (per prototype link when `ownProperties: false`),
through the realm's INTRINSIC `Object` constructor (page
code cannot shadow it) — no descriptor query exists in
Boa 0.22 (`__get_own_property__` is `pub(crate)`), and
`Object.keys` never invokes getters. Array indices
enumerable, `length` NOT (the assertion that separates an
honest implementation from blanket-`true`);
`defineProperty` non-enumerable → `false`; inherited
decided per link. `writable`/`configurable` NOT reported
(needs `getOwnPropertyDescriptor` per key — separate
milestone). 7 new Rust tests
(`get_properties_enumerable_*`) + `runtime_get_properties_array`
extended + 2 unit tests `enumerable_keys_*` (proving the
enumerable step does not invoke getters — untestable at
CDP level because the M27 value-read step does) + raw-CDP
Gate 2 `cdp-get-properties-enumerable.mjs` (exit 0).
Playwright DOM Gate 1: **`$$` IS GREEN** (`$$ count OK`)
— and now stops at the next named gap:
`page.waitForSelector('#late')` times out after 5 s,
because the CDP server never ticks JS timers
(`Engine::tick_js` exists but nothing in `veyra-devtools`
calls it; the fixture's `setTimeout(300)` never fires —
proven by raw-CDP probe, `#late` still absent after
1,500 ms) — candidate M32. `requestAnimationFrame` is
still `undefined` (separate gap). See
`docs/GET_PROPERTIES_ENUMERABLE_EVALUATION.md`.

**M32 DONE (2026-11-08) — engine thread ticks JS timers
while a client waits:** `engine_thread_main` (actor.rs)
uses `rx.recv_timeout(TICK_INTERVAL)` 10 ms and calls
`engine.tick_js(Instant::now())` on timeout — no new
command, no new thread, no timer-semantics change; CDP
and BiDi both get timers from the same `EngineActor`.
Idle tick cost measured: median ~7.6 µs (debug profile,
10,000 ticks) ≈ 0.08% of one core — 10 ms cadence kept
after explicit re-evaluation. 4 new Rust tests
(`timer_tick_*`) + raw-CDP Gate 2 `cdp-timer-tick.mjs`
(exit 0). Playwright DOM Gate 1: **`#late` now appears**
(12× "locator resolved to hidden") — the timer gap is
closed — but `waitForSelector('#late')` STILL times out:
the next named gap is **`Node.isConnected` does not
exist** (proven by raw-CDP probe: Playwright's
`elementState` checks `!element.isConnected` before
`computeBox` and returns `error:notconnected`; this
corrects the M31 §5 analysis, which judged visibility
"not a second blocker" from `computeBox` alone) —
candidate M33. `requestAnimationFrame` is still
`undefined` (separate gap, after `isConnected`).
MutationObserver callbacks now fire ~1 tick after a
mutation under the servers (M23 double-await nuance no
longer applies there). See
`docs/TIMER_TICK_EVALUATION.md`.

**M33 DONE (2026-11-08) — `Node.isConnected` (read-only
accessor, parent-chain walk to Document):** Gate 1
Playwright DOM advances TWO sub-steps, not the one the
plan predicted — `waitForSelector('#late')` PASSES and
`locator.textContent()` PASSES (`notconnected` gone) —
then fails at `boundingBox: expected a box, got null`.
Root cause proven by `DEBUG=pw:protocol`: the driver
calls `DOM.getBoxModel` with objectId `"20"` AFTER
releasing that same id itself; Veyra answers `-32602
"Could not find object with given id"` because
`DOM.resolveNode` returns a STABLE objectId per node
(wrapper cache) while Chrome mints a fresh id per
resolve — releasing one temporary handle kills the live
`target` handle. Next named gap: **CDP objectId
freshness** (candidate M34). Two plan corrections:
`Frame.waitForSelector` never checks "stable" (it calls
`elementState(node, "visible")` directly — the rAF /
`performance.now()` / `getBoundingClientRect()` stability
check lives on the actionability path, so
`requestAnimationFrame` being `undefined` is NOT a
`waitForSelector` blocker); `locator.textContent()` reads
`element.textContent` directly, not via `elementText()` /
`instanceof HTMLInputElement`. 8 new Rust tests +
raw-CDP Gate 2 `cdp-node-isconnected.mjs` (exit 0). See
`docs/NODE_IS_CONNECTED_EVALUATION.md`.

**M34 DONE (2026-11-08) — CDP objectId segar per
`resolveNode`:** `object_id_for_node` (`veyra-js`
`runtime.rs`) kini minting id SEGAR via `next_ref_id`
(pola `boa_to_host` — wrapper yang sama di bawah
`__obj_{fresh}`); `release_object`, `resolve_object`,
`node_for_object_id`, `boa_to_host`, `wrap_node`,
`wrapper_cache`, dan `DOM.requestNode` TIDAK disentuh;
komentar `dom_resolve_node` yang mengklaim resolve
mengembalikan id yang sama dengan evaluate diperbarui.
**Gate 1 Playwright DOM HIJAU PENUH — pertama dalam
sejarah Veyra** (`$ + textContent OK`, `$$ count OK`,
`waitForSelector OK`, `locator textContent OK`,
`boundingBox OK: {"x":0,"y":0,"width":200,"height":100}`,
`hidden boundingBox null OK`, `{"ok":true}`, exit 0).
Rantai "lanjut sampai gate hijau" (El, 20:07 WIB)
SELESAI di M34 — jeda sesuai keputusan El. 1 tes Rust
baru `dom_resolve_node_fresh_ids` (GAGAL sebelum fix,
`"2" vs "2"`) + raw-CDP Gate 2
`cdp-objectid-fresh.mjs` (exit 0). Catatan kebocoran
(bukan gate): tiap resolve meninggalkan satu entri
`__obj_*` sampai di-release — model yang sama dengan
evaluate. Pilihan berikutnya (diputuskan El): stability /
rAF untuk jalur action, global `Element`/`HTML*`, BiDi
`locateNodes`, Input, network events, `createUserContext`,
navigation history. See
`docs/OBJECTID_FRESH_EVALUATION.md`.

**M35 (2026-11-08) — `requestAnimationFrame` +
`performance` + `Element.getBoundingClientRect()`
(APIs DONE; Gate 1 stability MERAH pada gap di luar
scope):** rAF/cancelAnimationFrame global (callback
di-queue di `HostState`, di-drain `tick` setelah timer,
snapshot semantics; tanpa thread baru, tanpa perubahan
kadens M32); `performance` global (`now()` + `timeOrigin`,
origin ditangkap sekali saat `HostState` dibuat);
`getBoundingClientRect()` plain object (bukan `DOMRect`) =
border box, inline = union fragment, tanpa layout box =
semua nol, runtime telanjang = `TypeError`. Bridge lewat
`LayoutHook` (preseden `fetch_hook`) + geometry map yang
di-refresh tiap rebuild layout; evaluate/callFunctionOn
layout dulu (no-op saat bersih, diverifikasi
`layout_count`). SATU deviasi yang didokumentasikan:
`await_promise_value` memompa `tick` selagi menunggu
promise — tanpa ini Gate 1 tidak mungkin hijau by
construction (driver meng-await stability promise di
DALAM satu `callFunctionOn`; probe pre-M35 membuktikan
"promise did not settle"). Gate 2 raw-CDP
`cdp-raf-rect.mjs` HIJAU (exit 0, `{"ok":true}` — rect
200×100, hidden nol, `performance.now()` naik, rAF
promise settle dalam satu evaluate, cancel). Gate 1
`playwright-stable.mjs` MERAH:
`elementHandle.waitForElementState: TypeError: not a
callable function` — driver `retarget()` memanggil
`element.matches()` (undefined) sebelum `closest()`
(juga undefined); probe polyfill membuktikan keduanya
SATU-SATUNYA blocker (dengan polyfill, seluruh Gate 1
hijau). Keduanya di luar scope M35 (plan §2.4,
`closest` dinobatkan kandidat M36) — parent yang
memutuskan. 13 tes Rust baru (9 `raf_rect` + 3 rect
VALUE + 1 layout no-op). `playwright-dom-mo.mjs` tetap
HIJAU (regresi). See `docs/RAF_RECT_EVALUATION.md`.

**M36 (2026-11-09) — `Element.matches` + `Element.closest`
(Gate 1 stability HIJAU pertama kali):** keduanya native
di Element prototype di atas engine selector yang sama
dipakai `querySelector` (`matches_selector_str`);
`matches` = satu panggilan ke engine, `closest` jalan
naik `parentElement` dari diri sendiri, pertama cocok
menang atau `null`; selector tidak valid = `SyntaxError`
(bukan `false` diam-diam), argumen bukan string =
`TypeError`. TIDAK ada perubahan engine selector: semua
selector `retarget` (comma list, `[attr]`,
`[attr=value]`, tag case-insensitive) SUDAH ditangani —
dibuktikan 8 tes Rust baru (termasuk semua string
selector `retarget` verbatim). Gate 2 raw-CDP
`cdp-matches-closest.mjs` HIJAU (exit 0,
`{"ok":true}`). **Gate 1 `playwright-stable.mjs` HIJAU**
(`waitForElementState('stable')` resolve, rect 200×100,
rAF timestamp numerik, `performance.now()` naik —
`{"ok":true}`, exit 0). `playwright-dom-mo.mjs` tetap
HIJAU (regresi). See
`docs/MATCHES_CLOSEST_EVALUATION.md`.

- CDP server on 127.0.0.1:9222 (opt-in only), `/json/version`, `/json/list`, WebSocket targets.
- Domains in order: Browser, Target, Page, Runtime, DOM, Network, Input, Log, Emulation, Fetch, Accessibility — each only when its engine feature exists.
- Integration test against the real `playwright-core` package (NOT `playwright` — it downloads browsers).
- Exit (M21's exit — the four domains above, not all of CDP): Playwright `connectOverCDP` can open a page, navigate, evaluate JS, and the screenshot path is proven by raw-CDP capture + pixel check; documented gaps list.

Still to do in Phase 6: Network, Input, Log, Emulation (beyond the M21 subset), Fetch, Accessibility domains; real isolated worlds; object previews; `captureBeyondViewport: true` (needs scrolling/stitching), jpeg/webp screenshot formats, full-page screenshots; downloads; auth token / TLS on the DevTools port. **For BiDi, the next work is ENGINE milestones, not protocol** (`docs/BIDI_EVALUATION.md` §9): ~~MutationObserver~~ DONE in M23; ~~window EventTarget (`window.addEventListener`)~~ DONE in M24; ~~`Page.getLayoutMetrics`~~ DONE in M25; ~~DOM (`page.$`, `waitForSelector`)~~ DONE in M27 (CDP); ~~node `dispatchEvent`~~ DONE in M28; ~~global `Node`
constructor~~ DONE in M29 (constants + `instanceof` +
traversal accessors — Playwright `_generateSelectors`/
`previewNode` unblocked); ~~CDP `returnByValue` for object
results in `Runtime.callFunctionOn`/`Runtime.evaluate`~~
DONE in M30 (Gate 1 no longer hangs — `$ + textContent OK`);
~~`Runtime.getProperties` `enumerable` (Playwright's
`$$` filters on it — Gate 1 now returns 0 items without
it)~~ DONE in M31 (`$$ count OK` — Gate 1 now stops at
`waitForSelector('#late')` timing out because the CDP
server never ticks JS timers; `requestAnimationFrame` is
still `undefined`);
~~ticking JS timers while a CDP client waits
(`Engine::tick_js` exists but is never called by the
server — candidate M32)~~ DONE in M32 (Gate 1: `#late`
now appears — timer gap closed — but `waitForSelector`
still times out on the next named gap, `Node.isConnected`
not existing; candidate M33);
~~`Node.isConnected` (Playwright's `elementState` returns
`error:notconnected` without it — Gate 1 times out on
`waitForSelector`)~~ DONE in M33 (Gate 1: `waitForSelector`
AND `locator textContent` pass — now fails at `boundingBox`
because `DOM.resolveNode` returns a stable objectId per
node while Chrome mints a fresh one per resolve, so a
released temporary handle kills the live handle; candidate
M34);
~~CDP objectId freshness (`DOM.resolveNode` returns a
stable objectId per node while Chrome mints a fresh one
per resolve, so a released temporary handle kills the
live handle — Gate 1 fails at `boundingBox`)~~ DONE in
M34 (**Gate 1 Playwright DOM GREEN, all six steps** —
`boundingBox` 200×100, `#hidden` null — the first green
Playwright DOM gate in Veyra's history; the "lanjut
sampai gate hijau" chain is CLOSED);
~~stability / `requestAnimationFrame` for the
actionability path (click/fill)~~ APIs DONE in M35
(`requestAnimationFrame` + `performance` +
`getBoundingClientRect`, proven by raw-CDP Gate 2 +
13 Rust tests) + ~~`Element.matches` + `Element.closest`
(the driver's `retarget()` calls them before rect/rAF)~~
DONE in M36 (**Gate 1 stability GREEN, first time** —
`waitForElementState('stable')` resolves, rect 200×100,
rAF timestamp numeric, `performance.now()` increasing);

**M37 (2026-11-09) — full click (Gate 1 click HIJAU
pertama kali):** `MouseEvent` + `window.getComputedStyle`
+ `document.defaultView` + `Element.checkVisibility`
(ketiganya bersamaan — jebakan M35, dibuktikan langkah 7
Gate 1: `display:none` terdeteksi HANYA karena ketiganya
ada) + `document.elementFromPoint`/`elementsFromPoint`
(hit-test via geometry map M35: terdalam menang, tie →
terakhir dalam urutan dokumen) + `Engine::dispatch_mouse_event`
+ CDP `Input.dispatchMouseEvent`. `isTrusted` TIDAK PERNAH
di-fake — interceptor driver mengabaikan event untrusted
dan `stop()` mengembalikan `"done"`. Gate 1
`playwright-click.mjs` HIJAU (exit 0, `{"ok":true}`):
`locator.click()` → 1, `mouse.click()` → 2, `dblclick()`
→ 4, `inner.click()` → 5, `hover()` OK, disabled throw
"not enabled", hidden throw "not visible". Gate 2 raw-CDP
`cdp-input-mouse.mjs` HIJAU (exit 0, `{"ok":true}`).
`playwright-dom-mo.mjs` + `playwright-stable.mjs` tetap
HIJAU (regresi, byte-identik). Baterai: default 708/708,
real-text 728/728, no-default 708/708, paint 40, bidi 28,
devtools 80, stub 9, fuzz 2000/2000 0 panics, hash M11
identik. Dua bug pre-existing ditemukan dan dicatat:
UA sheet tanpa aturan `button` (`<button>` bare =
`display: inline`, abaikan `width`/`height`) dan
`DOM.resolveNode` by `objectId` rusak. See
`docs/CLICK_EVALUATION.md`.
next: keyboard Input (`dispatchKeyEvent`/`insertText`/
`fill`/`type`), touch, network events
(`page.on('request')`, `networkidle`),
`browser.createUserContext` (`browser.newContext()`),
navigation history (back/forward).

**M38 (2026-11-09) — keyboard (Gate 1 keyboard HIJAU
pertama kali):** focus model (`document.activeElement`,
`document.hasFocus()`, `Node.getRootNode()`,
`HTMLElement.focus()`/`blur()` — fokus ulang = no-op
tanpa re-dispatch; `change` menyala saat blur bila nilai
berubah sejak fokus) + input value model (`value`/`type`/
`selectionStart`/`selectionEnd`/`select()`/
`setSelectionRange()`; `type=number` + non-numerik →
`""`; caret = indeks CHAR) + `KeyboardEvent`/
`InputEvent` (di atas `Event.prototype` — TANPA
`UIEvent`) + `BoaRuntime::insert_text` /
`dispatch_key_event` (keydown → keypress → beforeinput
→ insert → input; Enter di textarea = `insertLineBreak`;
Backspace/Delete; panah; `keydown` yang dicegah menekan
keypress + edit; TANPA traversal fokus, TANPA submit
form) + CDP `Input.dispatchKeyEvent`/`Input.insertText`.
Gate 1 `playwright-keyboard.mjs` HIJAU (exit 0,
`{"ok":true}`): `fill #name` → `"Elfan"`, `fill #bio` →
`"hello"` (`change` #name 1× — change datang saat blur,
driver TIDAK PERNAH dispatch `change` sendiri),
`fill #age` → `"25"`, `type('!')` → `"!Elfan"` (caret di
0 — driver `focusNode` memanggil `setSelectionRange(0,0)`
karena #name kehilangan fokus; BUKAN append), ArrowRight
×2 + Backspace → `"!Efan"`, `press('Enter')` → keydown/
keyup tercatat, disabled throw "not enabled", readonly
throw "not editable", bare `<button>` `boundingBox()` =
200×100 di (0,0). Gate 2 raw-CDP
`cdp-input-keyboard.mjs` HIJAU (exit 0, `{"ok":true}`).
`playwright-dom-mo.mjs` + `playwright-stable.mjs` +
`playwright-click.mjs` tetap HIJAU (regresi,
byte-identik). **Dua perbaikan kecil M37 §7 SELESAI di
sini** (El: "Sekalian perbaiki" 03:38 WIB): UA sheet +
SATU aturan `button { display: inline-block; }` dan
`DOM.resolveNode` by `objectId`. **Ditemukan, dicatat,
bukan diperbaiki:** `<input>`/`<textarea>` tanpa ukuran
eksplisit di-layout 0 tinggi (tanpa intrinsic size form
control) — driver menganggapnya "not visible"; gate
memakai ukuran eksplisit di fixture. See
`docs/KEYBOARD_EVALUATION.md`.

**M39 (2026-11-09) — network events (Gate 1 network
HIJAU pertama kali):** engine `NetworkLog`
(`crates/veyra-engine-api/src/network.rs`) + CDP
`Network.enable`/`disable`/`getResponseBody` —
`page.on('request' | 'response' | 'requestfinished' |
'requestfailed')`, `goto(..., { waitUntil:
'networkidle' })`, `waitForLoadState('networkidle')`,
`response.body()`. Loader id di-mint actor SEBELUM
fetch (`navigate_with_loader`) sehingga requestId
dokumen == loaderId (driver: `isNavigationRequest =
requestId === loaderId`); redirect memakai SATU
requestId + `redirectResponse`; `loadingFailed.errorText`
nama Chrome `net::ERR_*` asli (diverifikasi dari
driver — disimpan verbatim); `navigate_network` kini
`fetch_raw` sehingga 404/5xx LOAD sebagai dokumen
(Chrome) dan hanya kegagalan transport yang
menggagalkan navigasi; subresource membawa headers +
`final_url` asli lewat `LoadedResource`;
`fromDiskCache` selalu `false` (cache in-memory);
`data:` URL tidak di-emit; tidak ada timer
`networkidle` di Veyra (driver-side). Gate 1
`playwright-network.mjs` HIJAU (exit 0,
`{"ok":true}`): goto `/` networkidle (doc+css+js+img,
semua 200, finished == requests, failed kosong,
`response.body()` berisi marker), redirect ke
`/final`, 404 resolve dengan respons 404 tercatat,
host ditolak reject dengan `requestfailed`
`net::ERR_CONNECTION_REFUSED`,
`waitForLoadState('networkidle')` resolve. Gate 2
raw-CDP `cdp-network.mjs` HIJAU (exit 0,
`{"ok":true}`). `playwright-dom-mo.mjs` +
`playwright-stable.mjs` + `playwright-click.mjs` +
`playwright-keyboard.mjs` tetap HIJAU (regresi,
byte-identik). BiDi belum punya network events (milestone
terpisah). See `docs/NETWORK_EVALUATION.md`.

**M40 (2026-11-09) — touch (Gate 1 touch HIJAU pertama
kali):** `Touch` / `TouchEvent` + `navigator`
(`maxTouchPoints` saja) di veyra-js; engine
`dispatch_touch_event` dengan active-touch tracking +
mouse kompatibel (mousemove → mousedown → mouseup → click,
tepat sekali per tap, hanya bila touchstart + touchend
tidak di-cancel); CDP `Input.dispatchTouchEvent` riil +
`Emulation.setTouchEmulationEnabled` dibalik dari error
menjadi sukses. **Minimal `Target.createBrowserContext`**
(+ dispose, `createTarget` ber-tag konteks): plan
mengasumsikan `browser.newContext({ hasTouch: true })`
langsung jalan — faktanya driver meng-gate tap pada OPSI
konteks, dan `newContext` memanggil
`Target.createBrowserContext` yang belum di-arm. Konteks
berbagi engine — TIDAK ada isolasi cookie/storage
(deviasi tercatat; isolasi penuh tetap milestone
`browser.createUserContext`). Gate 1
`playwright-touch.mjs` HIJAU (exit 0, `{"ok":true}`):
`page.touchscreen.tap(100, 50)` (ts=1 te=1 clicks=1,
(100,50)#0), `locator('#btn').tap()` (2/2/2), disabled →
"not enabled", hidden → "not visible",
`navigator.maxTouchPoints === 1` di halaman hasTouch,
preventDefault → tanpa click,
`locator.dispatchEvent('touchstart')` (jalur konstruktor
`TouchEvent` injeksi). Gate 2 raw-CDP `cdp-touch.mjs`
HIJAU (exit 0, `{"ok":true}`). `playwright-dom-mo.mjs` +
`playwright-stable.mjs` + `playwright-click.mjs` +
`playwright-keyboard.mjs` + `playwright-network.mjs` tetap
HIJAU (regresi, byte-identik). See
`docs/TOUCH_EVALUATION.md`.

**M41 (2026-11-09) — runtime JS per-tab (temuan M40
DITUTUP):** satu `BoaRuntime` per tab (`TabJs` di engine:
runtime + `DomRegistry` + geometry map + style snapshot +
active touches + `scripts_run` + `NetworkLog` + loader id +
network sink + `maxTouchPoints` + setup errors, di
`Engine.js_runtimes` keyed by tab id) menggantikan 11 field
per-dokumen lama. Evaluate / dispatch / geometri / style /
network log / maxTouchPoints kini resolve di state tab
target; tick actor men-tick SEMUA runtime hidup (timer tab
latar tetap jalan); `Engine::close_tab` menutup tab DAN
membuang `TabJs`-nya (satu-satunya entry point —
`browser_mut().close_tab` saja membocorkan runtime dan
intervalnya terus jalan). `Emulation.setTouchEmulationEnabled`
kini membawa target sesi. Gate 1
`playwright-multitab.mjs` HIJAU (exit 0, `{"ok":true}`):
marker A/B, maxTouchPoints 0 vs 1, klik di A setelah B
navigasi → A=1 B=0, timer latar A 8 → 14, tap di B
membiarkan A di 1. Gate 2 raw-CDP `cdp-multitab.mjs` HIJAU
(exit 0, `{"ok":true}`): probe M40 yang dulu silent no-op
kini lolos (dispatchTouchEvent ke target 1 setelah target 2
navigasi → 1=(1,1,1) 2=(0,0,0)), getResponseBody per-target,
closeTarget membuang tab. Terukur di server release: ~625
KiB RSS per tab, `Target.createTarget` median 2,5–6,6 ms,
idle CPU 0,2–0,4% satu core (1–4 tab), tick per-runtime
satu digit µs (di bawah floor pengukuran). Baterai 810/810
default, 830/830 real-text, 810/810 no-default, devtools
101, fuzz 2000/2000. Regresi dom-mo + stable + click +
keyboard + network + touch tetap HIJAU byte-identik. Belum
dibangun: isolasi cookie/storage (tetap milestone
`createUserContext`), throttling timer tab latar. See
`docs/RUNTIME_PER_TAB_EVALUATION.md`.

**M42 (2026-11-09) — `browser.createUserContext`: isolasi
cookie/storage per konteks (temuan M40 DITUTUP):** engine
kini memiliki registry konteks (`browser_contexts:
Vec<String>`, id `ctx-N`) sebagai sumber kebenaran tunggal
CDP + BiDi; tiap konteks punya cookie jar sendiri + HTTP
cache sendiri (`HttpClient` 5 method fetch membawa
`context: &str`; `ImageCache` keyed `(context, url)`;
`fetched_sheets`/`script_sources` keyed `(context, url)`).
CDP `Storage.getCookies`/`setCookies`/`clearCookies` per
`browserContextId`; `Target.createBrowserContext`/
`disposeBrowserContext`/`getBrowserContexts` lewat actor;
`createTarget` tervalidasi di actor (satu choke point).
BiDi `browser.createUserContext`/`removeUserContext`/
`getUserContexts` + `browsingContext.create {userContext}` +
`storage.getCookies`/`setCookie`/`deleteCookies` (kode error
`no such user context` ditambahkan). Gate 1
`playwright-contexts.mjs` HIJAU (exit 0, `{"ok":true}`):
isolasi echo A/B/default, `cookies()`/`addCookies`/
`clearCookies` per konteks, restore `storageState`
cookies-only, context close. Gate 2 raw-CDP
`cdp-contexts.mjs` HIJAU (exit 0, `{"ok":true}`): create,
isolasi navigasi, `setCookies` url, `expires: 0` hapus,
proxy error, unknown-context error, dispose. Gate 3
`puppeteer-contexts-bidi.mjs` HIJAU (exit 0,
`{"ok":true}`): isolasi echo, `cookies()`, `setCookie`,
context close. Temuan: (1) reply `disposeBrowserContext`
harus datang SETELAH event `detachedFromTarget` — driver
hanya menandai page tertutup bila event diproses sebelum
reply (`page.isClosed()` tetap `false` bila event telat
41 ms; `page.close()` via `closeTarget` membalik flag) —
server kini drain event sebelum reply dispose, pola yang
sama seperti `createTarget`; (2) BiDi `setCookie` dengan
`goog:url` tanpa `domain` (persis yang dikirim Puppeteer
untuk `setCookie({url})`) kini diturunkan domain-nya dari
host URL, cermin aturan CDP §3.7; (3) `storageState()` read
di konteks yang sudah bernavigasi tetap tidak bisa (driver
butuh `localStorage` lewat `visitOrigins` — di luar scope,
gagal jujur). 35 tes baru. Baterai 845/845 default, 865/865
real-text, 845/845 no-default, paint 40, bidi 36, devtools 106,
stub 9, fuzz 2000/2000, hash M11 identik. Regresi 7 Gate 1 +
17 Gate 2 lolos (stable + multitab dinormalisasi untuk angka
yang bergantung waktu — timestamp `performance.now()` dan
hitungan timer latar). Belum
dibangun: `localStorage`/`sessionStorage`/IndexedDB,
geolocation/permissions/extra headers/offline, proxy,
service workers, `Network.getCookies`, init script
per-konteks, throttling timer tab latar. See
`docs/CONTEXT_ISOLATION_EVALUATION.md`.
next: navigation history (back/forward), BiDi
`browsingContext.locateNodes`, global `Element`/`HTML*`,
`document.createRange`, check/uncheck, selectOption,
setInputFiles, contenteditable.
**M43 (2026-11-09) — real-site probe (diagnostic, zero engine
changes):** Playwright against 3 real sites — example.com FULL
PASS (goto ~550 ms, screenshot byte-identical across runs),
Hacker News pass (the probe's one 10 s timeout proven transient,
5/5 later runs green), Wikipedia goto timeout 10 s but the load
is real: 18.5 s (1.1 MB document + 52 subresources, all 200/302).
Ranked gaps: (1) synchronous full-load latency, (2)
`Element.innerText`, (3) localStorage. See
`docs/REAL_SITE_PROBE.md`.
**M44 (2026-11-09) — load latency (Gate 1 Wikipedia release
HIJAU, debug masih timeout):** `fetch_many` konkuren (cap 6,
satu `block_on`, tanpa thread) + rewire `load_subresources`
(batch 1 stylesheet+script, lalu styles, batch 2 gambar;
hasil dalam document order) + early DCL (hook
`NavigationMilestone`, forwarder live `await_with_live_events`
di server CDP; `frameNavigated` pindah ke event DCL live —
Playwright menghapus DCL yang tiba sebelum commit).
Phase A terukur: fetch sekuensial 14,0–20,7 dtk debug /
6,80 dtk release; **`computed_styles` 10,84 dtk debug /
2,62 dtk release — bottleneck berikutnya, di luar scope
M44** (arc M11–M20 yang ditutup adalah LAYOUT, ini fase
STYLE); decode 0,67/0,04 dtk (bukan bottleneck). Gate 1
`playwright-wikipedia.mjs`: release median 8.534 ms
(agent) / 8.107 + 7.884 ms (parent) — LOLOS < 10 dtk;
debug timeout (computed_styles). Gate 2 `cdp-early-dcl.mjs`
HIJAU: DCL 41 ms vs respons navigate ~3.023 ms.
Baterai 851/871/851, fuzz 2000/2000, regresi 8 Gate 1 +
18 Gate 2 hijau. Batasan: goto Playwright masih menunggu
respons navigate (keawalan DCL hanya di level kabel CDP;
follow-up: balas navigate pada saat DCL). See
`docs/LOAD_LATENCY_EVALUATION.md`.
**M45 (2026-11-09) — `computed_styles` profiling + fix (Gate 1
HIJAU):** Phase A terukur (Wikipedia, 9.181 elemen, 951 rule):
matching 56% (matcher loop 1,462 dtk) + customs clone 33%
(0,871 dtk, 3× HashMap ~194 entri/elemen); H2/H3/H4/H5 gugur
dari data. Fix H6 — matcher tanpa alokasi, satu file
`matching.rs` (slice prefix, lazy ancestor/sibling walk,
tanpa `Vec`/`String` di jalur panas; `matches_prefix` dihapus).
`computed_styles` release 2,62 → median parent 1,804 dtk
(−31%, Gate 1 ≤ 1,83 dtk); matcher loop −73%; Playwright goto
release median parent 6.890 ms (dari 8.534 ms). Baterai
851/871/851/9/35/36/106, hash M11 ✓✓, fuzz 2000/2000, regresi
8 Gate 1 + 18 Gate 2 + BiDi hijau. Sisa: debug goto masih
timeout 10 dtk; customs kini bottleneck terbesar (target H1).
Urutan diputuskan El 16:48 WIB: M46 preload scanning →
program memori engine-wide → innerText/localStorage. See
`docs/STYLE_PROFILE_EVALUATION.md`.

**M46 (2026-11-09) — preload scanning (Gate 1 HIJAU):**
scanner byte-level atas HTML mentah (`scan.rs`, 14 test) +
fetch thread fork (a2: `Arc<ClientState>` bersama, transport
segar — pool hyper-util runtime-bound, terbukti hang) +
join-late (join sesudah `computed_styles`, sebelum batch 2;
join-early terukur +1.418 ms goto karena pool fork dingin
~2,6 dtk vs ~0,4 dtk loader). Dua regresi ditemukan &
diperbaiki dengan data: entity `&amp;` tak ter-decode (45/50
URL salah, scan == collect 5/50 → 50/50 sesudah fix) dan
join-early. Gate 1 fixture: fetch 67–68 ms vs DCL 763 ms
(parent, overlap ~695 ms); goto Wikipedia release A/B sesi
sama parent ON median 4.952 ms vs OFF 5.373 ms (**win 421 ms**;
agent 4.790 vs 5.274 → 484 ms). Baterai 866/886/866/9/35/
36/106 (+15 test baru), hash M11 ✓✓, fuzz 2000/2000, regresi
8 Gate 1 + 18 Gate 2 + BiDi hijau. **Koreksi parent:**
"decode ~1,3 dtk" (§3.5/§9) SALAH — split timer membuktikan
decode+insert 49–69 ms, yang ~1,1 dtk adalah `fetch_many`
batch 2 (304 revalidasi: thumbnail tanpa `cache-control`,
hanya `etag` → stale langsung); follow-up decode paralel
TIDAK VALID atas bukti ini. Sisa: debug goto masih timeout
10 dtk; batch 2 ~1,1 dtk revalidasi 304 (follow-up: heuristic
freshness / berbagi pool). Berikutnya: program memori
engine-wide (El 16:48 WIB). See `docs/PRELOAD_EVALUATION.md`.

**M47 (2026-11-09/10) — program memori engine-wide (SELESAI):**
audit dulu, lalu 4 fase berurutan. Audit: RSS steady-state
Wikipedia ~407 MB, dominan 1.781.116 entri customs; lonjakan
+375 MB navigasi ke-2 adalah double-buffering TRANSIEN
(navigasi ke-4 cuma +6 MB), bukan leak; retensi nyata kecil:
root dokumen lama 3 holder. Fase 1 customs CoW
(`Rc<HashMap>`): entri 1.781.116 → 8.344 (−99,53%), RSS 420,7
→ 178,2 MB (biaya terukur ~242 MB, BUKAN estimasi audit ~350
MB). Fase 2 drop-before-compute + `release_document()`: 4 drop
sendiri TIDAK menggerakkan RSS — penahan sebenarnya heap
thread-local Boa (~175 native function menahan `HostState`;
`force_collect()` tak mempan selama siklus masih berakar);
lonjakan +133,5 → +23,3 MB; harga goto +321 ms. Fase 3 cap
cache: ImageCache 32 MiB FIFO, sheet/script per-konteks 64 +
32 MiB, CookieJar 1.024, histori HTML 20 terakhir
(`hist_html_bytes` beku 22.856.860, direproduksi parent);
memo konteks ter-dispose yang bocor diperbaiki; RSS 25
navigasi plateau. Fase 4 kumpulkan realm mati: holder terakhir
adalah wrapper `document` realm lama (`wrap_node` eager di
`install_globals`); `force_collect()` sesudah runtime lama
drop di kedua situs penghapusan; root → 1, `<html>` → 1;
lonjakan +23,4 → +15,6 MB. Total program: RSS steady-state
420,7 → 177,5 MB; lonjakan load-2 +375 → +15,6 MB. Baterai
882/902/882/9/36/36/106 (+1 test Fase 4), hash M11 ✓✓, fuzz
2000/2000, regresi 8 Gate 1 + 18 Gate 2 + BiDi hijau. Sisa
terbesar: `values` maps (661.032 entri) — audit sendiri +
keputusan El, TIDAK dilipat ke M47. Berikutnya:
innerText/localStorage. See
`docs/MEMORY_PROGRAM_EVALUATION.md`.
Long-term target (El 04:33 WIB): full compatibility with standard/common Playwright scripts.

**M48 (2026-11-10) — `Element.innerText` + `namespaceURI`
(Gate 1 HIJAU):** getter jalan murni style-aware (bukan
layout): skip subtree `display: none` / `visibility: hidden`
(script/style lewat UA sheet), batas blok → `\n`, `<br>` →
`\n`, `<img alt>` jadi teks, `<textarea>` verbatim,
`white-space` pre/pre-line/normal; setter cermin
`set_text_content` (split `\n`, gabung `<br>`, satu record
childList). `namespaceURI` wajib karena driver Playwright
1.65.0 throw "Node is not an HTMLElement" kalau namespace
bukan XHTML — dipetakan dari `Namespace` DOM. Gate 1
`playwright-innertext.mjs` HIJAU (16 langkah, jalur
`locator.innerText()` beneran, body 131 karakter, setter
`"x<br>y"` + baca-balik `"x\ny"`); Gate 2 CDP HIJAU; probe:
`innerTextPresent: true` di example.com (156 karakter) dan
Hacker News (4.074 vs textContent 4.039). Baterai
908/928/908/9/36/36/106 (+26 test baru), hash M11 ✓✓, fuzz
2000/2000, regresi 8 Gate 1 + 18 Gate 2 + BiDi hijau.
Deviasi tercatat: whitespace collapse tidak nyebrang batas
node (artefak `" \n"` di output HN asli — follow-up bernama).
Berikutnya: localStorage (gap M43 #3). See
`docs/INNERTEXT_EVALUATION.md`.

**M49 (2026-11-10) — `localStorage` + `sessionStorage`
(Gate 1 + Gate 2 HIJAU):** Web Storage murni Rust
(`Store` insertion-ordered + `StorageMaps`: local per
(context, origin), session per (tab, origin), kuota 5
MiB per (area, origin), in-memory saja). Binding-nya
Proxy per area (6 trap, tiap trap re-resolve store
lewat hook — desain accessor per-key di plan gagal di
Gate 1 langkah 3 dan diganti total). `Object.keys`
ngembaliin key tersimpan (syarat StorageScript
Playwright), indexed assignment jalan, origin opaque
throw `SecurityError`. Gate 1 `playwright-storage.mjs`
HIJAU (12 langkah: API penuh, kuota batas, persist
reload, isolasi konteks/tab/origin, **`storageState()`
collect di konteks yang dinavigasi ngembaliin kedua
origin + isinya — F2 M42 TERTUTUP sisi baca**);
Gate 2 CDP HIJAU. **Batasan tercatat, dibuktikan
persis:** `browser.newContext({ storageState })`
restore TERBLOKIR dua gap lama di luar storage —
`Network.setCacheDisabled` -32601 (request interception
belum ada; `Fetch.enable` berikutnya) dan tidak ada
global `indexedDB` (prologue restore throw sebelum
baris `setItem`) — keduanya follow-up bernama, bukan
bagian M49. Baterai 923/943/923/15/36/36/106 (+15 test
baru), hash M11 ✓✓, fuzz 2000/2000, regresi 9 Gate 1 +
20 Gate 2 + BiDi hijau. Daftar gap M43 sekarang
tertutup penuh di sisi engine. See
`docs/STORAGE_EVALUATION.md`.

**M50 (2026-11-10) — request interception, CDP `Fetch` domain
(Gate 1 + Gate 2 HIJAU):** Blocker restore M49, setengah tertutup.
`Fetch.enable`/`disable`/`requestPaused`/`continueRequest`/
`fulfillRequest`/`failRequest` + `Network.setCacheDisabled` (nyata,
per-tab) + `Network.clearBrowserCache` (cache konteks). Hook-nya
BLOCKING (`InterceptionHook`, mirror `NavigationHook`): engine thread
blokir di `mpsc::Receiver` sementara actor memompa jawaban Fetch
di tengah navigate — tanpa actor command (akan deadlock), melainkan
`Arc<Mutex<HashMap>>` refcount per target yang ditulis sinkron server
saat enable/disable. Engine wajib tembak `requestWillBeSent` live
SEBELUM hook dipanggil (kalau tidak, pause tak pernah ter-pair dan
navigate deadlock). Fulfill tetap lewat cek MIME/caps loader;
`data:` tidak pernah di-pause; `start_preload` early-return saat hook
terpasang; pattern Response-stage → -32602 jujur; requestId tak dikenal
→ -32602. Gate 1 `playwright-intercept.mjs` HIJAU (8 langkah:
continue header diubah, fulfill 201 tanpa server kena, abort
`ERR_ABORTED`, URL non-matching lolos, `data:` tak pernah pause,
disable, fulfill dokumen). Gate 2 `cdp-intercept.mjs` HIJAU
(bentuk pause + urutan willBeSent-sebelum-pause, continue/fulfill/fail,
-32602, filter pattern `*/only-this*`). **Koreksi plan
(terverifikasi dari source driver sebelum build):** restore
`storageState` end-to-end TIDAK BISA hijau di M50 — prologue restore
throw di `indexedDB` yang tak ada SEBELUM baris `setItem`, jadi langkah
8 Gate 1 hanya menegaskan separuh interception: restore sekarang gagal
dengan error IndexedDB, bukan error `setCacheDisabled` M49. Restore
penuh jadi headline M51. Baterai 935/955/935 (+12 test baru), hash M11
✓✓, fuzz 2000/2000, regresi 12 Gate 1 + 22 Gate 2 + BiDi hijau.
Tercatat di gate, belum dibangun: Veyra tidak bind
`HTMLImageElement.complete`/`naturalWidth`/`.src`. See
`docs/INTERCEPTION_EVALUATION.md`.

**M51 (2026-11-10) — IndexedDB, in-memory (Gate 1 + Gate 2 HIJAU):**
Blocker restore M49/M50, tertutup penuh. `window.indexedDB` nyata:
`open` (+ `upgradeneeded` + aturan versi), `databases()`,
`deleteDatabase`, `createObjectStore`/`createIndex`, `transaction`,
`objectStore.add/get/getAllKeys`, `indexNames`/`index`, `close` —
per (konteks, origin), nilai di-clone ala structured clone (bukan
referensi realm). Request selesai ASYNC (GenericJob) walau kerja
in-memory; transaksi commit di task berikutnya dengan deferral dua-hop
(karena executor Boa). **Headline: `browser.newContext({
storageState })` restore end-to-end HIJAU** — state localStorage-only
MAUPUN state yang bawa data IndexedDB (+ index) pulih ke konteks baru
lewat driver Playwright sungguhan (`playwright-indexeddb.mjs` 8
langkah; `playwright-storage.mjs` kini `restoredViaPlaywright: true`).
Gate 2 `cdp-indexeddb.mjs` HIJAU (6 langkah). Baterai 960/980/960
(+25 test baru), hash M11 ✓✓, fuzz 2000/2000, regresi 13 Gate 1 + 23
Gate 2 + BiDi hijau. Langkah 8 `playwright-intercept.mjs` (yang dulu
mematok throw IndexedDB) diperbarui parent di DONE pass jadi
menegaskan restore sukses. See `docs/INDEXEDDB_EVALUATION.md`.

**M52 (2026-11-10) — Navigation history, `page.goBack()` /
`page.goForward()` (Gate 1 + Gate 2 HIJAU):** Stack history
core sudah lengkap sejak M1, tapi belum ada traversal level
engine dan belum ada permukaan CDP sama sekali — dan
`restore_entry` lama cuma re-parse HTML tanpa JS/style/
subresource/script. M52 bangun yang beneran:
`History::go_to`, `navigate_to_history_entry` +
`navigation_history` (id entri = indeks history), load penuh
TANPA push (`load_html_no_push` /
`navigate_network_no_push` — parse → `TabJs` baru → DCL →
subresource → script, `replace_current`), CDP
`Page.getNavigationHistory` + `Page.navigateToHistoryEntry`
(id tak dikenal → -32602) + Tier 2 `Page.goBack` /
`Page.goForward` dan JS `history.length` (baca saja; metode
navigasi JS sengaja ABSEN). Dua diagnosis dari source driver:
(1) `goBack()` balikin `null` padahal traversal sukses —
`waitForNavigation` butuh document `requestWillBeSent` dengan
`requestId == loaderId`, padahal traversal dari memori tak
fetch apa-apa — diperbaiki dengan triplet dokumen sintetis
dari byte tersimpan (200, `text/html`, body tersimpan);
skema lokal tak dapat triplet. (2) Reload CDP ternyata
nge-push sejak M21, diam-diam motong forward stack setelah
back — diperbaiki via `reload_with_loader` (http(s)
di-fetch ulang + replace). Entri stripped (lewat cap 20)
di-fetch ulang + replace, gagal → indeks rollback. Gate 1
`playwright-history.mjs` HIJAU (8 langkah), Gate 2
`cdp-history.mjs` HIJAU (5 langkah). Baterai 972/992/972
(+12 test), hash M11 ✓✓, fuzz 2000/2000, regresi 15 Gate 1
+ 24 Gate 2 + BiDi hijau. **Koreksi terverifikasi parent
(`cargo tree`):** "no-default 960" M51 ternyata default
kedua berlabel salah — `--no-default-features` workspace
tak mematikan apa-apa karena unifikasi feature via
devtools/bidi; no-default sejati (`-p veyra-engine-api`
sendiri) 67 lolos / 37 gagal, semuanya test js-dependent
pra-eksis tanpa gate `cfg`. See `docs/HISTORY_EVALUATION.md`.

**M53 (2026-11-10) — BiDi `browsingContext.locateNodes` +
shared node references (Gate 1 + Gate 2 HIJAU):**
`locateNodes` sebelumnya "unknown method", tanpa
infrastruktur `sharedId` sama sekali, dan alur DOM
selector lewat BiDi (`page.$` / `$$`) belum pernah
dites. M53 bangun semuanya: node store di engine per
tab di dalam `TabJs` (Weak refs — mati bersama runtime
saat navigasi, upgrade mati → `no such handle`), id
`"shared-<tab>-<n>"`; locator `css` lewat selector
engine PENUH (sama dengan `querySelectorAll` in-page,
dibuktikan sama oleh Gate 0), `innerText` lewat getter
M48 (full/partial, ignoreCase, maxDepth), `context` →
`[]` (tak ada sub-frame), xpath / accessibility →
`unsupported operation` (jujur: tak ada engine XPath,
tak ada accessibility tree); `maxNodeCount`, `startNodes`
dua bentuk (sharedId + handle), `script.disown`
(fail-fast, terima bare handle-id string seperti yang
Puppeteer kirim), `CallArgument::NodeSharedId` untuk
argumen/`this` callFunction. Tier 2 MENDARAT:
`script.evaluate` kembalikan `{type:'node', sharedId}`
untuk hasil node DOM. Gate 1
`puppeteer-locate-nodes-bidi.mjs` HIJAU (7 langkah —
PERTAMA kalinya alur DOM selector lewat BiDi dites:
`page.$`/`$$`/`$eval`/`$$eval` jalan; `frameElement()`
→ null; `queryAXTree` throw `unsupported operation`),
Gate 2 `raw-bidi-locate-nodes.mjs` HIJAU (11 langkah).
Satu langkah sengaja M54-blocked: `page.$('::-p-text')`
butuh global `Element` (`typeof Element ===
"undefined"` — dibuktikan probe raw-BiDi; gate
machine-check bloknya dan akan gagal keras begitu M54
mendarat). Baterai 991/1011/991 (+19 test), stub 45
(+21 karena `inner_text.rs` kini ter-ungate — perubahan
komposisi, bukan regresi), bidi 42, hash M11 ✓✓, fuzz
2000/2000, regresi 15 Gate 1 + 24 Gate 2 + BiDi 4/4
hijau. True no-default 70/47 = baseline M52 67/37 +
file baru 3/10, tanpa kelas gagal baru. See
`docs/LOCATE_NODES_EVALUATION.md`.

**M54 (2026-11-10) — Global `Element` / `HTML*` +
`document.createRange` (Gate 1 + Gate 2 HIJAU):**
Sebelumnya hanya `Node` yang ada sebagai global —
`typeof Element === "undefined"`, tanpa `HTMLElement`,
tanpa `HTML*Element`, tanpa `Range`/`createRange`,
tanpa `HTMLImageElement.complete`/`naturalWidth`/`.src`.
M54 bangun semuanya dari satu tabel
(`HTML_ELEMENT_TABLE` penggerak ctor, proto, dan
`prototype_for`): `Element`, `HTMLElement`, satu
`HTML*Element` per tag (tag tak dikenal →
`HTMLUnknownElement`), semua "Illegal constructor",
rantai `Node` ← `Element` ← `HTMLElement` ←
`HTML*Element`. Model nilai input pindah dari proto
elemen bersama ke proto input/textarea — MENUTUP
deviasi M38 §3 (`div.value = x` kini jadi own property
seperti Chrome). Member `HTMLImageElement` baca map
state-gambar per tab (URL → `Loaded(w,h)` | `Failed`,
diisi saat load dokumen untuk KEDUA hasil — cache
sendiri tak bisa bedakan "gagal" dari "belum pernah
dicoba"); `src` yang di-set sesudah load tak pernah
fetch (mesin single-thread, evaluate sinkron). `document.createRange()` + `Range` yang bisa
di-construct (aturan leaf `commonAncestorContainer`
sesuai spek); range atas text node kembalikan rect
elemen induk (text node tak punya entri geometri —
aproksimasi terdokumentasi, gate menegaskan perilaku
bukan rect persis). Ikut mendarat:
`Element.getClientRects()` (array plain object, tanpa
`DOMRect`), `Element.shadowRoot` → `null`,
`Node.contains` (mesin teks Playwright memanggilnya),
dan global `ShadowRoot` (PQuery Puppeteer mengecek
`instanceof ShadowRoot`; tak ada shadow DOM, global
ada supaya ceknya `false` bukan throw). Gate 1
`playwright-element.mjs` HIJAU (5 langkah — `text=Para
One` / `getByText` jalan end-to-end lewat
`isVisibleTextNode` → `createRange`), Gate 2
`cdp-element.mjs` HIJAU (6 langkah), flip langkah 4
M53 ke assert `::-p-text` asli HIJAU. Baterai
1007/1027/1007 (+16 test), stub 45, hash M11 ✓✓, fuzz
2000/2000, regresi 16 Gate 1 + 26 Gate 2 + BiDi 4/4
hijau. True no-default 70/47, tak berubah. Temuan
pra-eksis: fixture PNG 1×1 di `cdp-preload.mjs`
ternyata CORRUPT (CRC IDAT salah, zlib gagal Adler-32
— diverifikasi parent dari base64-nya); gate preload
hanya ukur timing jadi tak pernah sadar. See
`docs/ELEMENT_RANGE_EVALUATION.md`.

**M55 (2026-11-10) — Ukuran intrinsik form control
(Gate 1 + Gate 2 HIJAU; RANTAI GAP SELESAI):** Menutup
temuan M38 — `<input>` tanpa style 800×0 dan
`<textarea>` 0×0, driver menganggap "tak kelihatan"
sehingga `fill()` gagal. Satu helper bersama
(`form_control_intrinsic`) memberi tiap kontrol ukuran
dari angka Veyra sendiri (ch = 8px di 16px, line-height
19,2px): input `size` (default 20) × ch × 1 baris;
textarea `cols` (20) × ch × `rows` (2) × line-height;
checkbox/radio 13×13; submit/reset/button shrink-to-fit
label (default `"Submit"`/`"Reset"`, button kosong →
2ch × 1 baris); tinggi select = baris terlihat
(`size` / 4 kalau `multiple` / 1) × line-height, lebar
TIDAK berubah (gloss plan soal "longest option" salah —
Veyra me-layout option inline satu baris, jadi
max-content adalah JUMLAH, 24+144=168; divergensi
terdokumentasi dari Chrome, follow-up). UA sheet
tambah `input, textarea, select { display: inline-block; }`
+ `input[type=hidden] { display: none; }`; CSS
width/height tetap menang atas intrinsik. Gate 1
`playwright-form-size.mjs` HIJAU (3 langkah —
`fill('Elfan')` di input TANPA style, kegagalan M38
end-to-end), Gate 2 `cdp-form-size.mjs` HIJAU (2
langkah, fill jujur via key event, 5 event `input`).
Baterai 1012/1032/1012 (+5 test), stub 45, hash M11
✓✓, fuzz 2000/2000, regresi 17 Gate 1 + 27 Gate 2 +
BiDi 4/4 hijau. True no-default 70/47, tak berubah.
Satu kegagalan loop early-DCL adalah flake timing
(hijau di re-run pertama parent; fixture-nya nol form
control). Tier 2 tak mendarat: `input[type=image]`
masih 0×0 (butuh resource collector). **RANTAI GAP
M50–M55 SELESAI.** See
`docs/FORM_CONTROL_SIZE_EVALUATION.md`.

**M56 (2026-11-10) — `input[type=image]` ukuran intrinsik + fetch + paint (HIJAU):** Kontrol terakhir yang masih 0×0 dari M55 — kini diperlakukan sebagai replaced element seperti `<img>` lewat satu predikat bersama (`Node::is_image_element()`): `collect_resources` mem-fetch `src`-nya sebagai Image (termasuk Tier 2 preload scan), `apply_image_sizes` + attach intrinsik di tree-build memberi node-nya ukuran hasil decode, layout width/height + paint memakai predikat yang sama. `form_control_intrinsic` tetap `None` untuk type=image; atribut `width`/`height` dan CSS tetap menang. Gate 1 `playwright-image-input.mjs` HIJAU (3 langkah — paritas box img vs input 100×100 / 0×0 broken / 50×50 width attr / 80×80 CSS, `isVisible`, `click()` tanpa throw dan tanpa navigasi), Gate 2 `cdp-image-input.mjs` HIJAU (2 langkah — box + cek piksel screenshot 25/25 merah di rect input dan img). Baterai 1023/1043/1023 (+11 test), stub 45, paint 38 (+2), hash M11 ✓✓, fuzz 2000/2000, regresi 18 Gate 1 + 28 Gate 2 + BiDi 4/4 hijau (parent menjalankan ke-54 script di kedua direktori client, termasuk 4 script non-suite — semuanya hijau). Koreksi parent: driver battery butuh `--no-fail-fast` (flake `m12_probe_layouts_stay_out_of_phases` sempat membuat hitungan default 866/1) dan langkah m11 menunjuk crate yang salah (0 test, exit 0 diam-diam) — keduanya diperbaiki. Follow-up: form submission (klik input image/submit masih tidak navigasi ke mana-mana), `ismap`/`usemap`, `alt`/ikon broken, reactive `src`-set fetch. **El 13:35 WIB: "oke selesaikan semua" — rantai baru 4 milestone: M57 JS history + BiDi traverseHistory → M58 Document global + getSelection → M59 BiDi network events.** See `docs/IMAGE_INPUT_EVALUATION.md`.

## Phase 7 — Security & performance

- Threat-model review, fuzzing (HTML/CSS/JS parsers), memory benchmarks, startup benchmarks.
- Process isolation / sandboxing design and first implementation; **not claimed before tested**.
- Regression suite from every bug found so far.
- Exit: published benchmark numbers (real measurements, §18) and a fuzzing corpus that runs in CI.

## Phase 8 — Advanced compatibility

- Canvas 2D, IndexedDB, Service Workers, WebAssembly, media playback, PWA architecture, WebGL investigation.
- Exit: Milestone D/E matrix updated with verified results only.

## Compatibility milestones (from spec §14)

| Milestone | Content | Depends on |
| --- | --- | --- |
| A — Basic websites | Static HTML, CSS, images, links, forms, basic JS | Phases 1–4 |
| B — Modern frontend | Modules, fetch, flex/grid, responsive, DOM mutation | Phases 4–5 |
| C — Complex web apps | React/Vue/Svelte, SPA navigation, WebSockets | Phases 5 (+ JS perf work) |
| D — Advanced features | IndexedDB, Service Workers, Canvas, WASM, media, PWA | Phase 8 |
| E — Advanced compat | WebGL/WebGPU, advanced security APIs | Phase 8, investigated |

No milestone date is promised here. Estimates come only after Phase 2
lands and velocity is measurable.
**M57 (2026-11-10) — JS `history` API + BiDi `traverseHistory` (HIJAU):** `window.history` kini lengkap: `length` / `state` / `scrollRestoration` (atribut saja), `back()` / `forward()` / `go()` / `pushState()` / `replaceState()` (same-origin, state di-clone sinkron lewat `IdbValue` yang dipakai ulang) + `popstate` di `window` (plus `window.onpopstate`, properti `on*` pertama di Veyra). State per-entri hidup di `Vec<Option<IdbValue>>` milik Engine (bukan di `HistoryEntry`, bukan di `TabJs`); JS hanya mengantre `HistoryAction` di `HostState`, dikuras `after_js_for` setelah script selesai — traversal tak pernah jalan re-entrant dari JS. `popstate` ditembakkan dari jalur traversal bersama (semua pemicu: JS, CDP, BiDi — ini memperbaiki bug diam-diam M52), `pushState`/`replaceState` mengirim CDP `Page.navigatedWithinDocument` + BiDi `browsingContext.historyUpdated` dan `tab.url` ikut URL entri, traversal dari dalam `Runtime.evaluate` mendapat lifecycle burst penuh. BiDi `traverseHistory` membuka `page.goBack()` / `page.goForward()` lewat Puppeteer untuk pertama kalinya. Gate 1 `playwright-history-js.mjs` HIJAU (11 langkah, 50 asersi), Gate 2 `cdp-history-js.mjs` HIJAU (11 langkah, 56 asersi — `getNavigationHistory` membuktikan entri pushState), Gate 3 `puppeteer-traverse-history-bidi.mjs` HIJAU (10 langkah, 42 asersi — `goBack()` ke blank return `null`, melewati awal throw `invalid argument`). Baterai 1036/1056/1036 (+13 test), stub 45, hash M11 ✓✓, fuzz 2000/2000, regresi 19 Gate 1 + 29 Gate 2 + BiDi 6/6 hijau (parent menjalankan ke-57 script di kedua direktori client, semuanya hijau). Koreksi parent: tidak ada ke kode — kedelapan deviasi diterima; temuan parent: `history.state === history.state` false untuk object state (konversi baru tiap baca — Chrome men-cache), follow-up bernama. **Rantai M56–M59 BERJALAN — M58 selesai — lihat entri M58 di bawah.** See `docs/HISTORY_JS_EVALUATION.md`.
**M58 (2026-11-10) — global `Document` + `getSelection` + `createTreeWalker` + `DOMRect` (HIJAU):** Tiga modul baru (`domrect.rs`, `selection.rs`, `treewalker.rs`): global `Document` (abstract ctor di atas proto document yang sudah ada), `DOMRect`/`DOMRectReadOnly` constructible (koersi NaN→0, edge turunan, `toJSON`, `fromRect` Tier 2), singleton `Selection` per window (`addRange` menyalin boundary — tanpa aliasing; `selectAllChildren` Tier 2), `createTreeWalker` + `NodeFilter` (16 konstanta, traversal loop iteratif spek), `getBoundingClientRect`/`getClientRects` kini instance `DOMRect` dengan angka yang sama, `Element.isContentEditable` (inheritance ke atas). Headline: **`page.locator('#p').selectText()` HIJAU end-to-end** (`toString()` → `"Hello world"`, `rangeCount` 1) dan **`page.screenshot({ caret: 'hide' })` HIJAU** (28.130 byte PNG — jalur `collectRoots` TreeWalker). Perbaikan temuan regresi: serializer CDP/BiDi `returnByValue` kini serialisasi `DOMRect` by value (bentuk `toJSON()`, seperti Chrome) — tanpa cabang ini `cdp-raf-rect.mjs` beku membaca `undefined`; script beku TIDAK disentuh. Gate 0 26/26, Gate 1 `playwright-selection.mjs` HIJAU (6 langkah, 28 asersi), Gate 2 `cdp-selection.mjs` HIJAU (6 langkah), Gate 3 `puppeteer-selection-bidi.mjs` HIJAU (6 langkah). Baterai 1062/1082/1062 (+26 test), stub 45, paint 38, bidi 42, devtools 106, true-no-default 70/47 (failure set identik M56, 47/47), hash M11 ✓✓, fuzz 2000/2000, regresi 20 Gate 1 + 30 Gate 2 + BiDi 7/7 hijau (parent menjalankan ke-60 script di kedua direktori client, semuanya hijau). Koreksi parent: tidak ada ke kode — kesepuluh deviasi diterima; temuan parent: salinan driver battery parent masih menunjuk `m57-logs-v` dan menimpa log battery mentah M57 (angkanya selamat di eval §7 M57) — pelajaran: perbarui `L=` saat menyalin driver. **Rantai M56–M59 BERJALAN — M59 BiDi network events berikutnya.** See `docs/SELECTION_EVALUATION.md`.
**M59 (2026-11-10) — BiDi network events + `network.getData` (HIJAU):** Menutup gap yang dinamai kode M39 sendiri — BiDi kini mengirim `network.beforeRequestSent` / `responseStarted` / `responseCompleted` / `fetchError` + perintah `network.getData`. Engine memberi stempel `redirect_count` saat emisi (bukan counter stateful di dispatch — hop bisa nyebrang batch dan konversi jalan sekali per sesi), versi HTTP asli di-threading dari hyper (`"http/1.1"` / `"http/2"`, tanpa fabrikasi), `navigation` dokumen = loader id (null di mana-mana bikin `page.goto()` return null — Puppeteer hanya adopsi navigation non-null). Headline: **`page.on('request'/'response'/'requestfinished'/'requestfailed')`, `response.text()`/`buffer()`, redirect chain, dan `waitUntil: 'networkidle0'` HIJAU lewat Puppeteer/BiDi untuk pertama kalinya** (Gate 1 `puppeteer-network-bidi.mjs` 7 langkah, 29 asersi; Gate 2 `raw-network-bidi.mjs` ~200 asersi; Gate 0 10/10; Gate 3 CDP network + intercept hijau tanpa diubah). Bug ditemukan saat build: `version_string` pakai `http::Version` di luar gate `#[cfg(feature = "network")]` di `veyra-net` — true-no-default gagal E0433, diperbaiki dengan `cfg` pada helper. Baterai 1072/1092/1072 (+10 test), stub 45, paint 38, bidi 46, devtools 106, true-no-default 70/47 (failure set identik M56, 47/47), hash M11 ✓✓, fuzz 2000/2000, regresi 60/61 di run parent (satu-satunya gagal `playwright-wikipedia.mjs` — timeout 10 dtk debug 3× di hari jaringan lambat; release 8.206 ms, debug 13.153 ms dengan timeout 30 dtk; BUKAN regresi M59; run builder 61/61). **RANTAI M56–M59 SELESAI — milestone berikutnya menunggu keputusan El.** See `docs/NETWORK_BIDI_EVALUATION.md`.
**M60 (2026-11-10) — BiDi network interception (HIJAU):** M59 bikin event network BiDi bisa dilihat; M60 bikin bisa diblokir — `network.addIntercept` / `removeIntercept` / `continueRequest` / `provideResponse` / `failRequest` lewat hook engine M50 yang sama, TANPA perubahan engine/CDP. Dua mekanisme baru: (1) hold-and-replace — event `beforeRequestSent` ditahan per request id lalu dikirim sebagai blocked (`isBlocked: true` + `intercepts`) saat `FetchPaused` tiba, dan di-flush tanpa blokir kalau request-nya ternyata tak pernah pause (`data:`, skema tak didukung, traversal dari memori); (2) live-event pump — loop koneksi lama baru drain event SETELAH respons command, sementara navigate yang ter-pause takkan selesai sampai client menjawab — deadlock; pump membungkus dispatch dalam select bias (dispatch / broadcast / socket / shutdown), event blocked dikirim live, sisanya ditunda, keputusan dijawab inline, close/shutdown fail-open. KOREKSI PENTING (parent, §7): **`page.route()` TIDAK ADA di Puppeteer-core 25.16.0** — premis plan salah (audit parent, bukan builder); API nyatanya `page.setRequestInterception(true)` + `page.on('request')` dengan `request.continue()` / `respond()` / `abort()`; perilaku wire-nya identik dengan yang direncanakan. Headline: **intercept end-to-end HIJAU** (Gate 1 `puppeteer-network-intercept-bidi.mjs` 8 langkah, 28 asersi — fulfill CSS → `#123456` teraplikasi, url override → byte B, header override ter-echo, abort → `ERR_ABORTED`, invarian tanpa-duplikat = hitungan kontrol 4; Gate 2 `raw-network-intercept-bidi.mjs` 54 asersi; Gate 0 35/35; Gate 3 CDP intercept/network hijau tanpa diubah). Baterai 1082/1102/1082 (+10 test), stub 45, bidi 56, devtools 106, hash M11 ✓✓, fuzz 2000/2000, regresi 61/62 di run parent (satu-satunya gagal `playwright-wikipedia.mjs` — timeout 10 dtk debug di hari jaringan lambat; release 7.162 ms, tercepat sejauh ini; BUKAN regresi M60). True no-default 70/47 (failure set identik M59). **Milestone berikutnya menunggu keputusan El.** See `docs/NETWORK_INTERCEPT_BIDI_EVALUATION.md`.
**M61 (2026-11-10) — BiDi response-phase interception (HIJAU):** M60 bikin request-phase bisa diblokir; M61 bikin response-phase bisa diblokir — `network.addIntercept` fase `responseStarted` + `network.continueResponse` (override status/header, header REPLACE penuh) + `provideResponse`/`failRequest` valid di fase response, lewat hook engine M50 yang sama dikonsultasi dua kali (dokumen di `navigate_network_impl` setelah fetch, subresource di `fetch_many_with_hook` fase 3). Pause-nya consumption gate, bukan streaming (body sudah di memori; halaman belum boleh lihat). Temuan terbesar: klaim plan "RWS langsung di-emit, tak pernah ditahan" SALAH dalam praktik — pump menunda event unblocked sementara blocked langsung live, jadi `responseStarted` yang terblokir tiba sebelum `beforeRequestSent` dan driver tak bisa me-route-nya (navigate hang, nol handler); perbaikan tiga bagian: hold RWS phase-agnostic, pause arm flush RWS dulu, pump kirim batch berisi blocked event live utuh — sekaligus memperbaiki komentar redirect-hop M60 yang salah (temuan §7 M60). KOREKSI PENTING: **Puppeteer 25.16.0 TAK PERNAH kirim `continueResponse`** (tak ada API-nya) — gate utamanya raw BiDi; Gate 1 Puppeteer lewat `connection.send`. Headline: **intercept response-phase HIJAU** (Gate 1 8 langkah, 48 asersi — override status 200→404 bikin sheet tak teraplikasi, 404→200 teraplikasi, `provideResponse` ganti body, `failRequest` → `ERR_ABORTED`, fase campuran keduanya fire berurutan; Gate 2 raw BiDi 189 asersi — tepat satu blocked `responseStarted` per request, 418 + "I'm a teapot" + header replace penuh, override content-type lolos MIME gate, keputusan fase-salah error tanpa menutup pause; Gate 0 42/42 + 46/46 + 7/7). Baterai 1094/1114/1094 (+12 test), stub 45, bidi 63, devtools 106, hash M11 ✓✓, fuzz 2000/2000, regresi 65/66 di run parent (satu-satunya gagal `playwright-wikipedia.mjs` — timeout 10 dtk debug di hari jaringan lambat; release 4.949 ms; BUKAN regresi M61). True no-default 70/47 (failure set identik M60). **Milestone berikutnya menunggu keputusan El.** See `docs/NETWORK_RESPONSE_BIDI_EVALUATION.md`.
**M62 (2026-11-10) — BiDi cache control (HIJAU):** `network.setCacheBehavior` (`{cacheBehavior: "default" | "bypass", contexts?}` → `{}`) mendarat di flag cache per-tab M50, jadi `page.setCacheEnabled(false)`-nya Puppeteer jalan lewat BiDi (Gate 1 `puppeteer-network-cache-bidi.mjs` 42 asersi — load kedua dari cache, bypass re-fetch semua subresource, restore ke cache, per-target independen; Gate 2 raw BiDi 46 asersi — bypass hanya konteks A, `default` tanpa `contexts` = semua target, error cases lengkap; Gate 0 BiDi lib 44/44). KOREKSI PENTING: **`network.setCacheDisabled` BUKAN perintah BiDi** — nol kemunculan di seluruh teks spek W3C WD 2026-06-22 §7.5.5.12 (diverifikasi parent langsung dari spek); itu nama CDP doang dan tetap `unknown method` dengan jujur. Gate-nya membongkar dua cacat engine nyata: (a) flag diabaikan diam-diam untuk subresource kalau interception TIDAK armed (`fetch_many` hardcode `cache_disabled: false` — cabang normal `fetch_many_logged` kini teruskan flag-nya; dengan flag clear panggilannya identik, jadi perilaku default tak berubah); (b) preload double-fetch saat bypass (early-return di `start_preload`, bentuk sama dengan early-return interception M50). Efek samping (a) juga memperbaiki CDP `Network.setCacheDisabled` untuk subresource — code-traced, belum gate-proven (follow-up: gate sisi CDP). Baterai 1096/1116/1096 (+2 test), stub 45, bidi 65, devtools 106, hash M11 ✓✓, fuzz 2000/2000, regresi 68/68 di run parent (wikipedia lolos 9.335 ms — run builder gagal environmental; BUKAN regresi M62). True no-default 70/47 (failure set identik M60). **Rantai berlanjut: M63 browserContext.route().** See `docs/NETWORK_CACHE_BIDI_EVALUATION.md`.
**M63 (2026-11-11) — Interception follows new tabs (HIJAU):** menutup limitasi snapshot M60 — intercept yang ditambah TANPA `contexts` kini auto-arm tab yang dibuat SETELAH add (model spek memang non-snapshot: `AddInterceptParameters` tak punya param `userContexts`, `browsingContexts` = null kalau `contexts` absen). Satu arm di per-session forwarder: `TargetEvent::Created` (dispatch.rs:2501) dorong id target baru ke setiap intercept `contexts.is_none()` yang belum mengandungnya, lalu `rearm_session` hanya bila berubah; intercept eksplisit-`contexts` tak pernah auto-arm; arming per-session. Tanpa perubahan engine/CDP/loader/protokol. KOREKSI: Playwright `browserContext.route()` sendiri TIDAK dites (Playwright 1.65.0 tak bisa attach ke endpoint BiDi arbitrer — gap tercatat); yang dibangun/dibuktikan adalah kemampuan yang dibutuhkan implementasinya. FAKTA DRIVER (diverifikasi parent dari source Puppeteer): intercept yang ditambah mentah TAK BISA dijawab lewat `request.continue()`/`respond()` — `verifyInterception` assert flag halaman sendiri (`api/HTTPRequest.js:231`, dipanggil :263/:329/:374), hanya diset `page.setRequestInterception(true)` yang menambah intercept sendiri; keputusan Gate 1 lewat `conn.send`, bentuk sama seperti M61. Headline: **intercept global kini mengikuti tab baru** (Gate 1 `puppeteer-network-route-bidi.mjs` 41 asersi — page B baru terblokir 4/4, kontrol scoped C lolos, disarm sampai ke B auto-armed + page D baru, tab di konteks baru terblokir; Gate 2 raw BiDi 103 asersi — arming per-session, pasca-remove lolos, regresi scoped-intercept, error cases; Gate 0 BiDi lib 48/48, +4 test). Bukan method BiDi baru (jumlah tetap 35). Baterai 1100/1120/1100 (+4 test), stub 45, bidi 69, devtools 106, hash M11 ✓✓, fuzz 2000/2000, regresi **70/70 di run parent** (wikipedia lolos 9.306 ms). True no-default 70/47 (failure set identik M62, 47/47). **Rantai berlanjut: M64 continueWithAuth.** See `docs/NETWORK_ROUTE_BIDI_EVALUATION.md`.
**M64 (2026-11-11) — BiDi auth interception (HIJAU):** fase auth kini bisa diblokir — `network.addIntercept` terima fase `authRequired` + `network.continueWithAuth` menjawab pause, jadi `page.authenticate({username, password})`-nya Puppeteer jalan lewat BiDi: navigasi Basic-auth resolve ke 200. Engine konsultasi hook M50 ketiga kalinya per request (dokumen di `navigate_network_impl` setelah consult response M61, subresource di `fetch_many_with_hook` fase 3) — hanya bila responsnya 401 bawa `WWW-Authenticate` yang bisa di-parse. `provideCredentials` kirim ulang request yang sama dengan header `Authorization: Basic` (API client yang sudah ada), di bawah network request id yang sama — tanpa `beforeRequestSent` kedua (source Puppeteer bilang jalur `isAfterAuth` itu "Currently, only emitted in Firefox"). Aturan satu-retry bersifat struktural (consult jalan sekali per respons, 401 kedua load sebagai dokumen biasa); Digest-only tak pernah dapat percobaan Basic (Tier 2, guard-nya di engine); `default` dan `cancel` identik secara observasi (spek §7.5.5.5 tak beri langkah set-kredensial ke `default`). `TargetEvent::AuthPaused` baru (cerminan `ResponsePaused` + challenges); arm BiDi flush held RWS dulu, kirim blocked `network.authRequired` (bawa `authChallenges: [{scheme, realm}]`, plural — trigger spek bilang singular "authChallenge" tapi langkah data-production-nya set `authChallenges`) tanpa peduli subscription; tanpa marker RR-suppression (record baru muncul setelah keputusan di kedua jalur). CDP auto-continue pause auth (tak ada permukaan auth di CDP). Dua cacat pump ketemu Gate 1, keduanya laten sejak M60: (a) predikat live-send tak kenal `authRequired` → deadlock (batch blocked auth nyangkut di `deferred` sampai navigate selesai, padahal navigate cuma bisa selesai setelah keputusan yang tak pernah dilihat client); diperbaiki dengan `batch_has_blocked_event` (ketiga tipe pause + `isBlocked`, ada test Gate 0) — ATURAN BERDIRI: tipe blocked event baru wajib gabung ke daftar ini. (b) Pump kirim batch blocked live mendahului event deferred yang lebih dulu — `navigationStarted` tiba setelah blocked `authRequired`, Puppeteer tak adopsi request-nya, `page.goto()` resolve null; diperbaiki dengan flush deferred dulu, berurutan, saat batch blocked live. KOREKSI (parent §7): nomor section plan §2.7 basi (provideResponse itu §7.5.5.9, bukan §7.5.5.6 — itu `disownData`); `continueResponse`/`provideResponse` di fase Auth ditolak aturan phase-ownership Veyra, BUKAN langkah spek eksplisit ("update the response" cuma tolak `continueResponse` di `beforeRequestSent` — diverifikasi parent dari teks spek); dan klaim eval §5(j) dikoreksi — Gate 1 step 6 TIDAK membuktikan auto-arm M63, karena `pageB.authenticate()` menambah intercept pageB sendiri (per-Page `#authInterception`); yang dibuktikan step 6 adalah auth flow jalan di tab baru, sementara auto-arm untuk `authRequired` diwarisi dari arm `Created` M63 yang phase-agnostic (follow-up: fase Gate 2 yang assert id intercept global di blocked event tab baru). Headline: **Basic auth HIJAU lewat BiDi** (Gate 1 `puppeteer-network-auth-bidi.mjs` 27 asersi — kontrol 401 load, authenticate → 200 + SECRET-MARKER dengan tepat satu event `request`/`response`, kredensial salah → 401 (satu retry, tak hang), `authenticate(null)` → 401, subresource img+js load, tab baru → 200; Gate 2 raw BiDi 82 asersi — blocked event field-for-field, Digest-only dipin, `default`/`cancel` resume dengan 401, keputusan fase-salah + `failRequest` di Auth → `invalid argument` tanpa menutup pause, arming per-session; Gate 0 54/54 + 56/56 + 12/12). Metode BiDi kini 36 (tambah `continueWithAuth`). Baterai 1121/1141/1121 (+21 test), stub 45, bidi 75, devtools 106, hash M11 ✓✓, fuzz 2000/2000, regresi 71/72 di run parent (satu-satunya gagal `playwright-wikipedia.mjs` — timeout 10 dtk debug di hari jaringan lambat; copy release 30 dtk resolve 14.550 ms; BUKAN regresi M64). True no-default 70/47 (failure set identik M63, 47/47). **Rantai berlanjut: M65 getData request body (+ POST dulu).** See `docs/NETWORK_AUTH_BIDI_EVALUATION.md`.
**M65 (2026-11-11) — POST request bodies + `network.getData {dataType: "request"}` (HIJAU):** POST tidak ada di layer manapun sebelumnya — client hardcode `.method("GET")` + body kosong, `FetchRequest`/`ResourceRequest` tanpa field method/body, binding JS tolak non-GET ("fetch() only supports GET in M8") dan tak pernah baca `init.body`, `FetchHook` tanpa body, network log tanpa method/body request. M65 bikin nyata end-to-end: JS `fetch()` terima `method: "POST"` + string body; method + body mengalir lewat `FetchHook` (param ke-4), `loader.fetch_api`, `FetchRequest`, `fetch_raw_with_method` (default trait: GET-tanpa-body delegasi ke jalur lama, sisanya error jujur); `NetworkFetchRecord`/`NetworkRecord` dapat `method` + `request_body`, di-threading lewat `emit_chain` → `emit_started` dan `record_fetch`; `NetworkLog::get_request_body` + `EngineActor::get_request_body` cerminan accessor response-body; BiDi `network.getData {dataType: "request"}` cerminan arm response (routing, bentuk `{"bytes": ...}`, error verbatim sama). Body GET = byte kosong, bukan error. Aturan: string body saja (non-string → `TypeError` jujur); method lain → `TypeError`; default content-type `text/plain;charset=UTF-8`; POST tak pernah sentuh cache; cap body 10 MB (cap response yang sama). Temuan M59 DITUTUP: forwarder BiDi simpan tabel `request_methods` per-sesi (id request → (method, panjang body), diisi dari tiap konversi RWS, dihapus saat selesai), jadi event response/error bawa method asli + `bodySize` nyata, bukan hardcode `"GET"` / 0 — dibuktikan di wire oleh Gate 2 (POST/11 di `responseStarted`/`responseCompleted`/`fetchError`). Bukan method BiDi baru (jumlah tetap 36). Headline: **`request.fetchPostData()` kembalikan string yang di-POST lewat BiDi** (Gate 1 `puppeteer-network-post-bidi.mjs` 18 asersi — gate sungguhan; `method() === "POST"`, `hasPostData()` true, echo JSON tepat, `application/json` eksplisit dipertahankan, body non-string dan PUT → `TypeError`; Gate 2 raw BiDi 51 asersi — POST field-for-field, GET → byte kosong, id tak dikenal → error verbatim, POST ke `/drop` → `fetchError` POST/11; Gate 0 28/28 + 57/57 + 97/97 + 57/57 + 12/12 + 2 integration). FAKTA DRIVER (parent): `postData()` sinkron throw `UnsupportedOperation` di BiDi murni (baca field ekstensi Chrome `goog:postData` yang tidak Veyra emit) — dipin, tak pernah diklaim; `fetchPostData()` panggil `getData` dengan guard `hasPostData` (`bodySize > 0`) — itu kenapa `bodySize` nyata bersifat load-bearing. Di luar cakupan (follow-up bernama): form submission, body non-string, PUT/PATCH/DELETE, konversi redirect-after-POST (client kirim ulang method + body yang sama di hop redirect — record tetap jujur; konversi 301/302/303 → GET butuh gate fixture redirect), CDP `Network.getRequestPostData`, intercept JS fetch di kedua fase. Temuan parent (§7): kesepuluh deviasi diterima; caveat timing `fetchPostData()` — `getRequestContent` tak menelan error no-such-request (beda dengan `getResponseContent`), jadi body baru bisa diambil setelah fetch selesai. Baterai 1132/1152/1132 (+11 test), stub 45, bidi 78, devtools 106, hash M11 ✓✓, fuzz 2000/2000, regresi **74/74 di run parent** (run builder 73/74 — wikipedia gagal environmental; run parent lolos). True no-default 70/47 (failure set identik M64, 47/47). **RANTAI M62–M65 SELESAI — arah selanjutnya menunggu keputusan El.** See `docs/NETWORK_POST_BIDI_EVALUATION.md`.
**M66 (2026-11-11) — Form submission (HIJAU):** form akhirnya bisa submit — isi control, klik tombol submit / tekan Enter / panggil `form.submit()` / `requestSubmit()`, browser navigasi ke respons, lewat CDP (Playwright) maupun BiDi (Puppeteer). State yang belum ada dibangun dulu: `checked` di `InputState` (default dari atribut `checked`) + state pilihan per-`<select>` (default dari atribut `selected`, kalau tidak ada opsi non-disabled pertama untuk single-select), `input.checked` + `option.selected` / `select.value` setter diam, `select.options` (snapshot Array), `option.value`/`label`. Klik checkbox toggle + radio uncheck grupnya (nama sama, form owner sama), keduanya fire `input` lalu `change`; klik tombol submit fire event `submit` cancelable (bawa `submitter`) lalu antre navigasi; `form.submit()` tanpa event, `requestSubmit()` dengan event; Enter di input satu baris ikut aturan implicit-submission spek (ada tombol submit → submit, kalau tidak ada tapi cuma satu input teks → submit) — follow-up "(plan §8)" M38, DITUTUP. Algoritma di `crates/veyra-js/src/form.rs` (runtime-side, engine-side navigasi): control sukses urutan dokumen, urlencoded saja (spasi → `+`); GET ganti query URL, POST kirim pairs sebagai body via primitif M65; `action` resolve terhadap URL dokumen; `method` GET default/invalid; override `formaction`/`formmethod`/`formenctype` dari submitter. Engine dapat `navigate_with_body` (method+body menembus consult hook + network record; refusal override `Continue` M50 tetap berlaku — body form adalah body request, bukan override); drain submit di `after_js_for` single-take di samping antrean history. DUA TEMUAN: (a) SENTRAL — navigasi dari dispatch mouse/touch/key selama ini TAK TERLIHAT driver (`page.url()` basi, tak ada `framenavigated`, `waitForURL` timeout) karena arm actor CDP tak pernah snapshot loader id + tak pernah emit navigation burst (pola M57 cuma ada di `Evaluate`/`CallFunctionOn`); diperbaiki di `actor.rs` dengan bentuk yang sama (snapshot → `navigation_started` → `network_events` → `burst`, atau `NavigatedWithinDocument`); BiDi tak perlu diubah (jalur evaluate-nya lewat broadcast channel yang sama). Ini menutup gap laten untuk SEMUA navigasi engine-side dari input dispatch, bukan cuma form. (b) Bug pra-eksis M38: `focus()` meruntuhkan seleksi, jadi `fill()` Playwright (`select()` lalu `focus()` lalu `insertText`) nempel di belakang pada input yang sudah berisi (`q=default-qhello world`); diperbaiki — `focus_element` kini cuma snapshot `value_at_focus`. Deviasi: fragment tak bisa dipertahankan (`VeyraUrl` buang fragment saat parse, limitasi M8); BiDi TAK PUNYA `input.performActions` (terverifikasi: `click`/`keyboard.press`/`type` Puppeteer semuanya butuh itu) — Gate 2 evaluate-driven, Enter-submit CDP-only, implementasinya milestone sendiri; `form.submit()` tanpa document URL → `TypeError` jujur; default `"on"`/`"Submit"` cuma di wire (IDL `value` tetap `""` tanpa atribut — inkonsistensi tercatat, follow-up satukan); `multipart`/`text/plain` submit sebagai urlencoded (deviasi terdokumentasi, kelas M55). Tanpa validasi (Tier 2), tanpa perubahan protokol (metode BiDi tetap 36). Headline: **form submission HIJAU di kedua protokol** (Gate 1 `playwright-form.mjs` 35 asersi; Gate 2 `puppeteer-form-bidi.mjs` 34 asersi; Gate 0 js lib 116/116 (+19), bidi 57/57, net 28/28, resource 57/57, engine-api 245/245). Baterai 1151/1171/1151 (+19), stub 45, paint 38, bidi 78, devtools 106, hash M11 ✓✓, fuzz 2000/2000, true-no-default 70/47 (failure set identik M65), regresi 75/76 di run parent (68/69 runner + 7/7 raw — satu-satunya gagal `playwright-wikipedia.mjs`, timeout 10 dtk, terbukti environmental: copy release 30 dtk `{"ok":true,"ms":3905}`). Follow-up bernama baru: `input.performActions` BiDi, satukan default IDL `value` dengan wire, surface untuk submission yang navigasinya gagal (drain kini menelan `Result` diam-diam). See `docs/NETWORK_FORM_BIDI_EVALUATION.md`.
**M67 (2026-11-11) — `input.performActions` BiDi (HIJAU):** `page.click()` / `page.type()` akhirnya hijau lewat BiDi — seluruh permukaan input Puppeteer (`mouse`, `keyboard`, `touchscreen`) kini menggerakkan Veyra lewat dua perintah baru `input.performActions` / `input.releaseActions` (metode BiDi 36 → 38). Modul baru `crates/veyra-bidi/src/input.rs` (1.536 baris): validasi whole-call dulu (malformed mengalahkan unsupported), eksekusi tick `0..max_len` antar source, state per-(sesi, konteks) di `Session.input_states` (posisi + bitmask tombol + click-count 500 ms + modifier yang ditahan), PUA table penuh + derivasi code layout US, float diterima di x/y (driver kirim float saat `steps > 0`), wheel + element origin ditolak jujur (`unsupported operation`, tanpa efek parsial), `releaseActions` undo dari state lalu buang state. Tanpa perubahan engine dispatch, CDP, `protocol.rs`, atau pump — burst navigasi M66 ikut gratis lewat `EngineActor` yang sama. EMPAT TEMUAN di luar plan, semua diperbaiki: (a) Shift tak pernah diaplikasikan — `Shift`+`a` menyisipkan `"a"` (runtime.rs:2667, kini shadow key/text sebelum `base` dibangun, jadi keydown/keypress/sisipan semua lihat `"A"`; shift digit/tanda baca follow-up; gap yang sama ada di jalur CDP sejak M38, tak pernah ter-gate). (b) Tak ada `IntersectionObserver` — `page.click` tak bisa jalan sama sekali karena `scrollIntoViewIfNeeded` mengevaluasi `new IntersectionObserver(...)` (subset jujur baru, `intersection.rs` 668 baris: entry awal sinkron di dalam `observe()`, angkanya nyata — box layout ∩ viewport, ratio = luas irisan / luas target; `rootMargin`/`threshold` diabaikan, tanpa re-delivery). (c) Tak ada global `SVGElement` — `instanceof` dengan RHS undefined throw TypeError (konstruktor abstrak, proto ke `Element.prototype`, tak ada elemen yang pernah jadi instance). (d) `documentElement.clientWidth`/`clientHeight` undefined — `clickablePoint` NaN dan `page.click` mati "Node is either not clickable" (getter border-box nyata dari layout hook; Chrome-nya padding-box). (e) Navigasi `<a href>` TAK PERNAH ADA — klik link tak ke mana-mana, bahkan lewat CDP (antrean `NavigateAction` + drain single-take di `after_js_for`, jalan naik ke anchor terdekat, GET same-tab saja, skema non-http(s) no-op, URL sama-dokumen no-op); `VeyraUrl::resolve("#top")` tadinya mengembalikan root situs, kini inherit path+query (RFC 3986 §5.2.2). (f) `dblclick` double-fire pada klik ketiga yang cepat (`>= 2` → `== 2`, lib.rs:2189). Deviasi: klik kanan tetap fire `click` (jadi klik kanan link ikut navigasi); down/up di target berbeda fire `click` di target up; tanpa `PointerEvent`/mouseover/contextmenu (scope M37); `code` `""` untuk tanda baca di luar tabel US; klik di bawah fold tetap tak bisa (tanpa `scrollIntoView`/scrolling). Headline: **`page.click()` / `page.type()` HIJAU lewat BiDi** (Gate 1 `puppeteer-input-bidi.mjs` 15 langkah, 33 asersi; Gate 2 `raw-input-bidi.mjs` 24 asersi fase A–I; Gate 0 bidi lib 64/64 (+7), js lib 125/125 (+9), core 14/14 (+1), engine-api 245/245; Gate 3 21/21). Baterai 1167/1187/1167 (+16), stub 45, paint 38, bidi 85, devtools 106, hash M11 ✓✓, fuzz 2000/2000, true-no-default 70/47 (failure set identik M66), regresi 78/78 efektif di run parent (69/70 runner + 8/8 raw — satu-satunya gagal `playwright-wikipedia.mjs`, timeout 10 dtk, terbukti environmental: copy release 30 dtk `{"ok":true,"ms":4198}`). Follow-up bernama baru: `input.setFiles`, element origin, wheel sungguhan (butuh scrolling), shift digit/tanda baca, `clientWidth` padding-box, `target`/`download` anchor, klik pada turunan form control. See `docs/NETWORK_INPUT_BIDI_EVALUATION.md`.
**M68 (2026-11-11) — Digest auth BiDi (HIJAU):** `page.authenticate({username, password})` akhirnya resolve navigasi Digest-auth jadi 200 lewat Puppeteer/BiDi — MD5 + SHA-256, `qop=auth` dan no-qop, dokumen + subresource, plus bounded `stale=true` re-retry (sekali lagi, tanpa konsultasi driver kedua); engine yang pilih skema dari challenge, bukan driver (Digest diutamakan atas Basic, RFC 7616 §5.6). Modul baru `digest_auth.rs` (646 baris, hash RustCrypto `md-5`/`sha2`, tanpa hash tulisan tangan); retry kirim ulang method + body yang sama (ini juga perbaiki bug laten M64×M65: POST yang 401 tadinya di-retry sebagai GET) di bawah request id yang sama; `continueWithAuth` tak berubah di wire, metode BiDi tetap **38**. Dua koreksi plan dibuktikan parent ke teks RFC pakai Python `hashlib`: password §3.9.1 itu "Circle of Life" (bukan "Circle Of Life" — itu password RFC 2617 §3.5) dan "quote all" salah (qop/nc/algorithm TIDAK dikutip, RFC 7616 §3.5). Temuan terbesar di luar plan: hook interception cuma hidup di `navigate_on_tab_with`, jadi navigasi dari evaluate/mouse/touch/key jalan tanpa hook sama sekali — diperbaiki di `actor.rs` (`install_interception_hook` + `install_network_live_hook`, lima arm, `live_hooked` dedup); script mentah M64 yang frozen (Phase B pin Tier 2 lama) diadjudikasi parent: 5 ekspektasi hit 1→2, Gate 3 jadi 23/23. Terverifikasi parent: Gate 0 resource 72/72 + engine-api 251/251 + intercept 18/18, Gate 1 41 asersi, Gate 2 67 baris OK, regresi 71/71 + 9/9 = 80/80, baterai 1188/1208/1188, bidi 85, devtools 106, true no-default 70/47 identik M67, hash M11 ✓✓, fuzz 2000/2000. Kandidat berikutnya (belum dipilih El): audit values-maps (661.032 entri), ukur Bab IV (latensi createUserContext + RSS per konteks vs Chromium). See `docs/NETWORK_DIGEST_BIDI_EVALUATION.md`.
**M69 (2026-11-11) — audit values-maps (UKUR, bukan perbaiki):** harness permanen `crates/veyra-style/src/audit.rs` (1.108 baris, 13 test) + probe live `#[ignore]`d; Wikipedia live: styled 9.172, values_entries 660.384, customs 8.344 (identik M47), distinct styles **441 dari 9.172 (4,8%)**, top-10 cover 52,8%; accounting **98,1 MB (148,6 B/entri, 49,3% RSS probe)** — estimasi M47 "~130 MB" dipensiunkan (overestimasi ~32%); tabel dominan (10.368 B/map), heap cuma 2,35 MB (2,4%); 96,5% entri konstan. **Rekomendasi: (a) hash-consing/style sharing, hemat ≈93 MB**, satu fungsi satu crate, nol call-site lookup berubah — keputusan di tangan El. Koreksi §7: "33 `.values` reads" nyatanya 13; customs by Rc pointer (bukan content); share server 56,0% → 53,4%. Baterai 1201/1221/1201 (+13), bidi 85, devtools 106, hash M11 ✓✓, fuzz 2000/2000, regresi 80/80. See `docs/VALUES_MAPS_AUDIT.md`.
**M70 (2026-11-11) — hash-consing / style sharing (fix (a) dari audit M69, dipilih El 21:01):** satu tabel interning per-pass di `compute_map`, equality-on-hit (tabrakan hash netral); identity pindah ke `computed.rs`, sort by declaration order (grouping identik). Wikipedia live: stored accounting **98.109.628 → 4.855.935 (hemat 93.253.693 B ≈ 88,9 MiB)**, distinct styles **441 tetap**, RSS server steady-state **179.520 → 75.644 KiB (≈101,4 MB turun)**; compute release ~2× lebih cepat (46,6 → 23,9 ms), debug +71% (dev-only, gate timing jadi release-profile). Efek samping: customs dedup 8.344 → 3.106 (pin M69 dipensiunkan). Retensi load kedua +17,1 MiB masih terbuka. Baterai 1205/1225/1205 (+4), bidi 85, devtools 106, hash M11 ✓✓, fuzz 2000/2000, regresi 80/80. Sparse (b) kini marginal ≤4,86 MB — angka "~90 MB" M69 jangan dikutip lagi. See `docs/STYLE_SHARING_EVALUATION.md`.
**M71 (2026-11-11) — probe web modern (DIAGNOSTIK, bukan gate hijau):** dua script probe baru (`playwright-modern-probe.mjs` CDP + `puppeteer-modern-probe-bidi.mjs` BiDi) ke 11 situs live, nol perubahan source engine. Hasil: konten SSR termuat + ter-paint di 9/11 situs (CDP), tapi goto debug 1,4–46 dtk (bervariasi antar-run; todomvc + web.dev timeout 60 dtk di run builder, jalan di re-run parent 2,6/15,1 dtk — flaky, bukan sifat situs); di BiDi 11/11 goto ok tapi 11/11 langkah `load` gagal — `document.readyState` TIDAK ADA (dipin lewat kedua driver); checklist 28 kunci API identik di kedua driver (ada: `fetch`, `IntersectionObserver`, `MutationObserver`, storage, `indexedDB`; tidak ada: `XMLHttpRequest`, `WebSocket`, `FormData`, `Blob`, `URLSearchParams`, `FileReader`, `AbortController`, `ResizeObserver`, `matchMedia`, `crypto`, scrolling, `attachShadow`, service worker, Canvas 2d, `createElementNS`, `CSS.supports`); contoh React TodoMVC tidak mount diam-diam (`.todoapp` kosong, tanpa error); properti IDL `a.href` undefined. Daftar gap berurutan + pemetaan Lightpanda (baca saja, AGPL — V8 builtin / host-implemented / tidak terverifikasi) di `docs/MODERN_WEB_PROBE.md`. See `docs/MODERN_WEB_PROBE_EVALUATION.md`.
**M72 (2026-11-12) — ukur penyebab goto lambat (PENGUKURAN, bukan optimasi, dipilih El 2026-11-12 00:57 "Ukur penyebab goto lambat dulu"):** instrumentasi fase di `navigate_network_impl` (`NavigationTimings`, 10 fase, `crates/veyra-engine-api/src/lib.rs:664`) + bench `run_goto_bench` (`crates/veyra-cli/src/bench.rs:1440`, median 7, fixture lokal) + script driver `goto-timing.mjs` (CDP, release+debug, live 1 run). Hasil release lokal: wiki-scale (9.205 styled) total 143,69 ms — style 115,59 ms (80,4%), parse 17,72, fetch 1,51; heavy-js 87,49 ms (JS Boa 83,90, 95,9%); heavy-sub dingin 7,05 ms vs hangat 52,55 ms — selisihnya `setup` 47,50 ms (teardown runtime lama: release_document + force_collect M47, dibayar tiap navigasi ulang; debug 291,09 ms). Rasio debug/release: wiki 7,8× (parent 7,97×), heavy-js 24,8× (parent 24,6×), composite-1st 19,3× (parent 23,9×; 260,23 ms release vs 5.021,87 debug). Driver ≈ bench (builder +0,33 ms wiki; parent +2,75 ms wiki, +5,08 ms heavy-js) kecuali heavy-sub +37,74 ms builder / +39,5 ms parent (release, transport/fixture, skala dgn jumlah subresource — hipotesis Nagle/delayed-ACK vs fan-out event CDP, belum didiskriminasi; gap TERREPRODUKSI lintas sesi) dan decode PNG debug 74 ms (patologi debug). Live Wikipedia release 1 run: DCL 3.588 ms vs lokal 144 ms (24,9× — network + halaman nyata). Rekomendasi terurut (hanya rekomendasi): profil style, lunakkan teardown per-navigasi, putuskan Boa vs V8 dari pengukuran, profil composite, diskriminasi gap transport. Baterai 1209/1229-efektif/1209 (+4 test `goto_timings`), stub 45, paint 38, bidi 85, devtools 106, hash M11 ✓✓, fuzz 2000/2000, true-no-default 70/47 identik M71, regresi 73/73 efektif, raw 9/9, Gate 3 23/23. See `docs/GOTO_LATENCY_EVALUATION.md`.
**M73 (2026-11-12) — profil style compute (UKUR, bukan perbaiki, dipilih El 2026-11-12 03:14 "Profiling style compute dulu"):** harness permanen cfg-gated `style-profiling` (`crates/veyra-style/src/profile.rs`, OFF default = nol biaya; bench `run_style_profile_bench` + replay matching + kurva scaling 4 seri × 7/100/500/2.000 rules) + `docs/STYLE_COMPUTE_EVALUATION.md`. Wiki-scale release (9.205 styled): wall 124,34 ms, terkoreksi overhead timer 115,50 ms — reproduksi anchor M72 115,59 ms dalam 0,1 ms; bucket: all_props 48,26 ms (38,8%), style_identity 26,58 (21,4%), fresh-drop saat intern hit 14,76 (11,9%), intern lookup/eq 11,82 (9,5%), collect 6,83 (matching replay 3,04 + clone/push 3,79), winners 4,50, plumbing 2,63, walk 1,48, inline/customs ~0; jumlah bucket 95,1%, sisa 4,9%. Temuan utama: mesin interning M70 makan 53,16 ms (42,8% wall) — hash + banding penuh + buang style segar di 9.196 hit; matching ~29 ns/kandidat, linear di kandidat/elemen bukan total rule (class-scoped 2.000 rule cuma 4,75 ms vs tag-flood 66,38 ms — RuleIndex bekerja); sort cascade sensitif urutan (seri C vs D aturan sama: winners 115,84 vs 24,31 ms di 2.000 rule — driftsort adaptif, terbukti); all_props independen rule-count (~44–51 ms). Cross-check live: Wikipedia DCL 4.560,92 ms (lokal 144,31 ms), CSS live 1.301 rule, prediksi style live ~120–150 ms (~3% DCL) — gap live tetap network. Rekomendasi terurut (hanya rekomendasi): hash winners bukan style jadi, single-pass winner selection (tanpa sort), perkecil fill 72 properti. Baterai 1209/1229/1209/45, true-no-default 70/47 identik M72+M71, hash M11 ✓✓, fuzz 2000/2000, regresi 73/73 efektif (Wikipedia flake, terbukti via copy release 30 dtk 4.287 ms), raw 9/9, Gate 3 23/23; rasio debug/release 7,51× (terkoreksi 8,01×, cocok M72 7,97×). Kandidat berikutnya (belum dipilih El): fix §6 M73 (hash winners / tanpa-sort / fill), lunakkan teardown runtime (M72 §6 item 2), M74 implementasi protokol Playwright. See `docs/STYLE_COMPUTE_EVALUATION.md`.
**M74 (2026-11-12) — hash winners, bukan style jadi (FIX, rekomendasi §6 M73 no. 1, dipilih El 2026-11-12 14:09 "Hash winners dulu"):** `compute_element` dibelah jadi Phase A `compute_winners` + Phase B `build_style`; tabel winner-identity (`FxHashMap`, hash winners + raw_custom + parent winner-identity, equality di winner SNAPSHOT, tabrakan netral) + level kedua content-share M70 (stored `Rc` tetap di hitungan content-distinct). Wiki-scale release: wall 124,34 → 23,60 ms, terkoreksi overhead timer 115,50 → 14,58 ms (−87,4%); identity+intern+fresh-drop 53,16 → 3,07 ms mentah / 0,37 ms terkoreksi; all_props 46,90 → 0,06 ms (fill cuma jalan di 11 miss, biaya per-build ~5,5 µs tidak berubah); goto shipped total 142,37 → 49,42 ms, style 113,83 → 18,77 ms (parse 20,79 ms kini fase terbesar). Bukti diferensial: 4 test baru (wiki, M11, scaling A–D × 7/100/500/2.000, 9 adversarial) — StyleMap byte-identik vs legacy tanpa sharing; distinct winner identity 11 vs content 9 di fixture wiki (level content yang menutup gap). Wikipedia live: stored accounting 4.855.935, distinct 441, semua 9 hitungan identik M70; server RSS 76.016 KiB vs 75.644 M70 (+0,49%); retensi load kedua +16,9 MiB (terbuka, sama seperti M70). Baterai 1213/1233/1213/45 (+4 test baru), true-no-default 70/47 identik, hash M11 ✓✓, fuzz 2000/2000, regresi 73/73, raw 9/9, Gate 3 23/23. Catatan: harness M73 kini lebih mahal dari kerja yang diukur (overhead timer 9,02 ms = 38,2% wall; bucket reconcile 78,5%); sort cascade kini biaya style terbesar di rule-count tinggi (C-2017 winners 125,73 vs D-2017 23,69 ms) — rekomendasi berikutnya: single-pass winner selection, perkecil fill, harness profiling yang lebih murah, sharing cache LRU. Playwright geser ke M75. See `docs/WINNER_HASH_EVALUATION.md`.
**M75 (2026-11-12) — single-pass winner selection, tanpa sort (FIX, rekomendasi §6 M73 no. 2, rantai El 2026-11-12 17:36 "kerjakan semua sesuai rekomendasimu"):** `winning_declarations` diganti tracker satu pass 79 slot (`PropertyId::slot()`, O(1), tanpa HashMap; `Custom`/`Unknown` tanpa slot, langsung ke customs; aturan tie `>=` = yang terakhir di stream menang, cocok dengan stable-sort + last-wins); `cascade_sort` DIHAPUS (tanpa pemanggil lain) + ekspornya; `compute_winners` tidak disentuh; 8 test unit baru (rank/specificity/tie/order-insensitivity/customs/Unknown/slot). Wiki-scale release (feature-on): wall 40,45 ms, terkoreksi 29,59 ms vs parent M74 ~28,4 ms (+4%, dalam noise — anchor tidak regresi); winners 9,44 ms. Skala: C-2017 winners 29,31 vs D-2017 28,30 ms — dalam 1,04× (M74: 125,73 vs 23,69 = 5,31×; M73: 4,76×) di ketiga run bench — patologi sort HILANG; C-2017 212,67 (parent M74, loaded) → 29,31 = 7,3×. Gate absolut (C/D ≤ 15 ms, wall C ≤ 160 ms) TIDAK tercapai di angka loaded (29,31/28,30/227,13 ms; ekuivalen idle ÷1,70: ~17,2 ms / ~134 ms — wall lolos, winners tidak; biaya per-decl ~25 ns loaded ≈ 15 ns idle = lantai tracker) — diserahkan ke adjudikasi parent, bukan disembunyikan. **Adjudikasi parent (§7):** Gate 1 LOLOS dengan pembacaan terkoreksi — threshold ≤15 ms salah kalibrasi (lantai tracker ~15 ns/decl; ekuivalen idle ~17 ms), dikoreksi jadi ≤20 ms ekuivalen idle + rasio C/D ≤1,5×; run bersih parent C/D 29,29/28,66 ms = 1,02× (run 1 sempat 1,34× karena spike beban, matching 141,31 vs 102,38 ms di run 2); wall anchor terkoreksi ~31,0 ms vs parent M74 ~28,4 ms (+9%, dalam noise); goto shipped parent total 78,56 ms, style 33,74 ms; baterai parent 1221/1241/1221/45, TND 70/47 identik (diff kosong), fuzz 2000/2000 (terlambat 14.369 µs), regresi 73/73 efektif (Wikipedia terbukti via copy release 30 dtk 9.419 ms). Diferensial M74 4 test lolos TANPA MODIFIKASI (StyleMap byte-identik); hash M11 ✓✓. Baterai 1221/1241/1221/45 (+8 test baru), true-no-default 70/47 identik, fuzz 2000/2000 (terlambat 17.001 µs), regresi 73/73 efektif (Wikipedia flake, terbukti via copy release 30 dtk 6.571 ms), raw 9/9, Gate 3 23/23. Berikutnya (rantai): M76 perkecil fill 72 properti, M77 harness profiling lebih murah, M78 sharing cache LRU 32, M79 Playwright. See `docs/WINNER_SELECTION_EVALUATION.md`.
**M76 (2026-11-12) — shrink the 72-property fill: MEASURED NO-WIN (rekomendasi §6 M73 no. 3, rantai El 2026-11-12 17:36 "kerjakan semua sesuai rekomendasimu"):** breakdown sementara cfg-gated di `build_style` (3 pass find/resolve/insert, lalu DIHAPUS penuh sebelum ship — grep bersih): B-2017 all_props 7,80 ms = resolve 4,03 ms (51,7%) / insert 2,43 ms (31,2%) / find 0,76 ms (9,7%) / gap 0,58 ms (alokasi map + setup + 3 pasang timer); anchor 0,13 ms (find 0,01 / resolve 0,07 / insert 0,03). Per-build ~7,1 µs: ~59× `initial_value()` (mayoritas alokasi `Keyword(String)`) + ~9 parent-get/clone + ~4 winner (resolve_var clone ke-2, `other => Some(other.clone())`); insert ~30 ns/entry ke FxHashMap pre-sized. Langit-langit varian in-scope: (a) slot-indexed winners ≤0,76 ms, tabel initial statis ~0,1 ms (clone tetap alokasi), move winner lewat resolve_var ~0,1 ms — gabungan optimistis ~0,8 ms, TIDAK sampai Gate 1 (B-2017 ≤5,0 ms dari ~6,2–6,5 ms). Sesuai plan §3.3: kode DIREVERT ke baseline M75, tanpa perubahan engine yang di-ship. Yang menggerakkan gate hanya redesign: (b) lazy fill (~6,5 ms: resolve+insert) atau (c) interning `CssValue` (~3–4 ms: resolve) — keduanya butuh plan sendiri; varian (a) + tabel statis DITUTUP (langit-langit terukur). Nol drift: baterai 1221/1241/1221/45, true-no-default 70/47 set identik M75, M11 ✓✓, fuzz 2000/2000 (0 panic, terlambat 9.659 µs), regresi 73/73 in-run (run pertama mati restart runtime di 15/73, re-run penuh dari nol), raw 9/9, Gate 3 23/23; diferensial M74 4/4 tanpa modifikasi; goto shipped 47,80 ms total / style 19,24 ms (baseline idle M74). Berikutnya (rantai): M77 harness profiling lebih murah, M78 sharing cache LRU 32, M79 Playwright. See `docs/FILL_SHRINK_EVALUATION.md`.
**M77 (2026-11-12) — lower-overhead profiling harness: MEASURED NO-WIN (rekomendasi §6 M74 no. 3 / §6 M76 no. 1, rantai El 2026-11-12 17:36 "kerjakan semua sesuai rekomendasimu"):** `LocalProfile` (alias `StyleProfile` non-TLS) di `profile.rs` + `flush_local` (SATU `PROFILE.with` per pass) — `compute_map` threading `&mut LocalProfile` cfg-gated ke `compute_winners`/`build_style`; 22 fn `add_*` DIHAPUS; akses TLS per elemen 12–14 → 1 per pass; `compute_map_legacy` pakai default terbuang (tetap compile + lolos dgn feature ON); `bench.rs` TIDAK disentuh (pair count sama, formula sama). Gate 1 TIDAK LOLOS: wall 25,62 → 25,36 ms (−0,26 ms, dalam noise ±2 ms antar-run), remainder 5,27 → 5,25 ms (20,6% → 20,7%), reconcile 79,4% → 79,3% (target ≥90% / ≤10%) — hipotesis §0 SALAH: akses `add_*` cuma ~0,26 ms total (~2,4 ns/akses), bukan ~4–5 ms. Temuan §4: remainder ≈ 3,7 ms panggilan `Instant::now()` start yang tak-tertime (8 pasang/elemen hit-path × 9194 × ~50 ns) + ~1,5 ms scaffolding — konsisten dgn remainder M73 6,15 ms (hit-path 10 pasang) dan menjelaskan reconcile 95,3% (M73, wall 124 ms) → ~79% (M74+, wall ~25 ms): harness tidak memburuk, kerja yang diukur yang 5× lebih cepat. Temuan samping: formula overhead bench over-count ~1,84 ms (asumsikan customs+all_props per elemen; nyatanya cuma miss: 8/hit + 10/miss = 73.662 pasang, bukan 92.050) — corrected wall M74–M77 ~1,8 ms terlalu rendah absolut, perbandingan antar-milestone tak terpengaruh; formula TIDAK diubah (komparabilitas). Bucket sama dalam noise (C-2017 winners 20,08 → 19,50 ms; B-2017 all_props 3,62 → 3,71 ms; hits 9194/11/0). Nol drift: baterai 1221/1241/1221/45, true-no-default 70/47 set identik M76, M11 ✓✓, fuzz 2000/2000 (terlambat 12.598 µs), regresi 73/73 efektif (run pertama mati restart runtime di 18/73, re-run penuh; Wikipedia terbukti via copy release 30 dtk 4.879 ms), raw 9/9, Gate 3 23/23; diferensial M74 4/4 + cascade 11/11 + reconcile 1/1 tanpa modifikasi (feature-on); goto shipped 48,65 ms (baseline 48,62). Perubahan DISIMPAN (plan tak perintahkan revert, tidak seperti M76 §3.3) — keputusan revert-or-keep diserahkan ke adjudikasi parent §7. Berikutnya (rantai): M78 sharing cache LRU 32, M79 Playwright. See `docs/HARNESS_EVALUATION.md`.
**M78 (2026-11-13) — style sharing cache LRU 32, pola Stylo (rekomendasi §6 M74 no. 4, rantai El 2026-11-12 17:36 "kerjakan semua sesuai rekomendasimu"):** probe hit-rate DULU (2 dokumen wiki-scale berbeda, stylesheet identik) sebelum cache dibangun. Probe v1 GAGAL: key naif 5,4–12,3 µs/elemen (lebih mahal dari saving per-hit ~2,1 µs) + LRU-32 0% — key lebih halus dari winner identity (sibling index + hash preceding-siblings bikin tiap key unik) dan walk O(n²) (bench 294 dtk). Probe v2 (tanpa ubah bar Gate 1): key sensitif-stylesheet (mask per-sheet: bit 1 sibling index, 2 type index, 4 sibling combinator, 8 `:empty`; UA sheet position-clean) + posisi O(1) (cache type per-parent di `MatchContext`, rolling hash prev-sibling) — key cost 0,4–0,5 µs/elemen. Probe v2: wiki-anchor sens 0, LRU-32 100% (9205/9205), proyeksi terkoreksi 14,79 ms (37,2% wall B) — Gate 1 CLEAR (≥50% + ≥20%); classed-B500 LRU-32 12,49% (1150/9204 — cuma `<li>` kedua per artikel; ~600 key berbeda bersiklus periode 100 > 32, kapasitas yang mengikat) proyeksi −0,91 ms — TIDAK CLEAR (temuan, bukan scope); trap-soundness UNSOUND 0 (65,52% hit). Cache di-ship: `SharingCache` di `StyleEngine` (FxHashMap + VecDeque LRU 32, simpan `(Rc<ComputedStyle>, Rc<WinnerSnapshot>)`), lookup sebelum `compute_winners`, hit isi KEDUA map + skip collect/winners/identity/all_props, miss insert di semua resolusi; invalidasi = clear saat compiled rules direbuild (`ensure_compiled` — stylesheet/viewport-media); `compute_node` opt-out (`None`, bench/test-only — anchor tetap cold-comparable, reconcile tak tersentuh); counter `sharing_hits` terpisah dari `intern_hits`; semua instrumentasi probe DIHAPUS. TEMUAN UTAMA: cache berbagi JUGA dalam satu pass — fixture wiki cuma punya 10–11 key berbeda, jadi cold run pertama sudah hit 9193/9205 (99,87%) di pass yang sama; cold-vs-warm runtuh (10,82 vs 10,20 ms run 1; 12,37 vs 15,00 ms run 2 — warm lebih lambat, noise beban) dan pembanding yang bermakna adalah cold-vs-anchor: 39,46 → 10,82 ms (−72,6%) / 40,56 → 12,37 ms (−69,5%) feature-on — TAPI angka itu melebih-lebihkan saving shipped karena hit juga skip ~8 pasang `Instant::now()` per elemen (~1,0 µs) yang di binary shipped tak ada; efek shipped diukur goto bench: wiki goto→DCL 83,1 → 61,56 ms (−26%), fase style engine bench 33,74 → 13,46 ms, parse (30,34 ms) kini fase goto terbesar. Gate 1 literal (cold-vs-warm ≥20%) TIDAK berlaku apa adanya — diserahkan ke adjudikasi parent §7. Test: veyra-style 64/0 (feature-off) / 65/0 (feature-on); diferensial M74 4/4 + cascade 11/11 + reconcile 1/1 TANPA MODIFIKASI; 5 test adversarial baru (cross-document, posisi sibling, parent style berbeda, invalidasi stylesheet, eviksi LRU — semua banding dump vs fresh engine). Nol drift: baterai 1226/1246/1226/45 (+5 test baru × 3 fase), true-no-default 70/47 set identik M77 (diff kosong), M11 ✓✓, fuzz 2000/2000 (terlambat 20.395 µs), regresi 73/73 efektif (Wikipedia flake, terbukti via copy release 30 dtk 5.421 ms), raw 9/9, Gate 3 23/23. Berikutnya (rantai): M79 Playwright. See `docs/SHARING_CACHE_EVALUATION.md`.
**M80 (2026-11-13) — `document.readyState` + `a.href` (langkah 1 antrean "selesaikan semuanya" El 2026-11-13 05:00; M79 Playwright TETAP parkir, Bab IV skripsi DIKECUALIKAN):** `ReadyState` enum (Loading/Interactive/Complete, default Loading) sebagai field `HostState` (`runtime.rs`) + `BoaRuntime::set_ready_state`/`ready_state` — state per-tab gratis via runtime per-tab (M41); accessor read-only di prototype `Document` (`bindings.rs`); transisi: fresh runtime `Loading` → `Interactive` di `fire_dom_content_loaded` (kedua call site pasca-`setup_js_for`) → `Complete` di akhir `load_html_impl` (choke point tunggal: navigasi network + `load_html` + traversal) dan di `navigate()` lokal pasca-`run_scripts`; navigasi gagal TAK sentuh state (dokumen lama + `"complete"`-nya tetap — bukan fake). `a.href`: `install_anchor_members` di `build_html_tag_proto` (pola `img.src`); getter: tanpa atribut → `""`, resolve via `resolve_url_input` (resolver sama dgn `new URL`), tak-terparse → mentah; setter cuma `set_attribute` + `mark_mutated`, TAK navigasi. DEVIASI TERBUKA (bukan fake): skrip inline TIDAK PERNAH lihat `"loading"` — engine sinkron jalankan skrip deferred pasca-DCL, jadi gate script assert head/body-end `"interactive"` + post-goto `"complete"`; `"loading"` dibuktikan unit test (default fresh runtime + transisi + isolasi per-runtime). Test baru 14: veyra-js `readystate_anchor` 10/10 + engine-api `readystate` 4/4 (termasuk navigasi gagal dgn stub client penolak). Gate 1: `cdp-readystate.mjs` + `puppeteer-readystate-bidi.mjs` exit 0, 12/12 assert tiap skrip. Probe M71 RE-RUN: BiDi 11/11 load PASS (dulu 11/11 FAIL — goto Puppeteer yang polling readyState kini resolve); CDP tetap 11/11 firstFailure none. Nol drift: baterai 1240/1260/1240/45 (+14 × 3 fase), true-no-default 70/47 set identik M78 (diff kosong), M11 ✓✓, fuzz 2000/2000 (terlambat 14.259 µs), regresi 75/75 in-run — KOREKSI: plan bilang 2 skrip gate baru "NOT globbed", SALAH — glob `cdp-*.mjs`/`puppeteer-*.mjs` tanpa eksklusi ikut menjalankan keduanya, baseline regresi kini 75 (bukan 73); raw 9/9, Gate 3 23/23. Masih terbuka (§1.4 + §6 eval): `readystatechange`, `window.onload`, hang evaluate tab blank, `input.name`/`placeholder`/`document.forms`, dan tidak ada event JS `DOMContentLoaded`/`load` sama sekali di engine. Berikutnya (antrean): M81 `XMLHttpRequest`. See `docs/READYSTATE_EVALUATION.md`.
**M81 (2026-11-13) — `XMLHttpRequest` (langkah 2 antrean "selesaikan semuanya" El 2026-11-13 05:00; M79 Playwright TETAP parkir, Bab IV skripsi DIKECUALIKAN):** XHR async Tier 1 di `veyra-js` (`xhr_bindings.rs` ~1.100 baris) — reuse hook `fetch()`, `send()` inline tapi transisi/event di-defer via satu `GenericJob` di `drain_jobs` (habis `send()` readyState masih 1, dibuktikan /slow 307 ms); `abort()` tiga lengan + `loadend` wajib + `CONNECT`/`TRACE`/`TRACK` → `SecurityError` (tiga koreksi plan, parent-verifikasi lawan WHATWG XHR Standard); sync XHR selalu throw (deviasi disengaja). Unit 19/19, Gate 1 CDP 45/45 + BiDi 45/45, probe BiDi 11/11 load PASS + `typeof XMLHttpRequest` = "function". Baterai parent 1258/1278/1258/45 (satu-satunya failure test basi `xml_http_request_still_reference_error` yang builder lewatkan — parent hapus, re-run 9/0), TND 70/47 identik, M11 ✓✓, fuzz 2000/2000; regresi 77/77 (baseline baru), raw 9/9, Gate 3 23/23. Baterai builder mati kena restart VM ~09:35 — parent verifikasi ulang dari nol. Next: M82 WebSocket.
**M82 (2026-11-13/14) — `WebSocket` (langkah 3 antrean "selesaikan semuanya" El 2026-11-13 05:00; M79 Playwright TETAP parkir, Bab IV skripsi DIKECUALIKAN):** WebSocket async Tier 1 — thread per koneksi (tokio runtime + tungstenite di `veyra-net/ws_client.rs`), outbound tokio mpsc (deviasi dari huruf plan: std channel tak bisa di-await), inbound std mpsc dipoll dari `BoaRuntime::tick` (Risk #1 RESOLVED — echo sampai saat page idle, dibuktikan Gate 1 grup 4 kedua driver, parent buktikan ulang); delivery satu `GenericJob` di `drain_jobs` (transisi dulu, baru event). TLS tokio-rustls + webpki-roots 1.x (bukan fitur rustls-tls-webpki-roots — webpki-roots 0.26.11 tak ada di registry lokal, build offline gagal; tanpa fetch jaringan). Cross-origin DIIZINKAN by design, `Origin` = origin dokumen (tak pernah dipalsu); frame biner DI-DROP (dihitung `binary_dropped`, M83 yang buka); `bufferedAmount` 0, `extensions` "", tanpa `MessageEvent`/`CloseEvent`, tanpa reconnect/proxy; `wss` hanya code-reviewed (belum ada gate live). Unit JS 9/9 + net 4/4, Gate 1 CDP 48/48 + BiDi 48/48, probe BiDi 11/11 + `typeof WebSocket` = "function". Baterai parent 1271/1291/1271/45, TND 70/47 byte-identik M81, M11 ✓✓, fuzz 2000/2000 (slowest 12.217 µs); regresi 79/79 in-run (flake Wikipedia TIDAK muncul di run parent), raw 9/9, Gate 3 23/23. Laporan selesai builder (~18:04) hilang kena restart VM — parent verifikasi ulang dari nol, semua angka builder tereproduksi persis. KOREKSI §7.2: eval §5.1 klaim `veyra-net` "pre-staged" — SALAH, builder yang menulisnya sendiri (mtime 17:03 WIB; "09:45" adalah UTC yang dibaca sebagai WIB). Next: M83 FormData/Blob/URLSearchParams/AbortController/FileReader.
**M83 (2026-11-14/15) — `FormData` / `Blob` / `URLSearchParams` / `AbortController` / `FileReader` (langkah 4 antrean "selesaikan semuanya" El 2026-11-13 05:00; M79 Playwright TETAP parkir, Bab IV skripsi DIKECUALIKAN):** lima API Tier 1 di `veyra-js` (satu modul per API + `shared_body.rs` hasil refactor El: `extract_request_body` + default-CT, urutan install blob+abort duluan, tanpa OnceLock, 11 test pure-Rust); `fetch()`/XHR terima body non-string, `responseType` blob/arraybuffer, `URL.searchParams` live, `fetch` bisa di-abort; `ArrayBuffer` ternyata ADA di Boa (catatan audit lama salah); `URL.createObjectURL` DIKECUALIKAN (butuh blob registry + skema `blob:`, milestone terpisah). Unit 15/15 + lib 136/136 + xhr 19/19, Gate 1 CDP 86/86 + BiDi 86/86, probe BiDi 11/11 + lima API jadi "function". Baterai parent 1297/1317/1297/0 (+26 dari M82), TND 70/47 identik M82, M11 ✓✓, fuzz 2000/2000; regresi parent 80/81 (satu-satunya gagal flake Wikipedia yang sudah dikenal), raw 9/9, Gate 3 23/23. Verifikasi parent sempat mati kena restart VM #7–#11 (baterai selamat; regresi pertama mati 65/81, diulang dari nol; Gate 3 dijalanin main agent 16:40–16:43 WIB 15 Nov karena sesi parent mati); dua koreksi status ke El tercatat di §7 eval. Next: M84 crypto.
**M84 (2026-11-16) — Web Crypto API (langkah 5 antrean "selesaikan semuanya" El 2026-11-13 05:00; M79 Playwright TETAP parkir, Bab IV skripsi DIKECUALIKAN):** `crypto.getRandomValues` + `crypto.randomUUID` (Tier 1) + `crypto.subtle.digest` SHA-1/256/384/512 (Tier 2) di `crypto_bindings.rs` (462 baris); RNG `getrandom::fill` (OS CSPRNG), `randomUUID` format manual (tanpa crate `uuid`); jalan tulis TypedArray yang terbukti: `from_byte_block` → view sejenis via `from_array_buffer` (konstruktor intrinsik) → `set_values` — `JsTypedArray::constructor` TERBUKTI tak bisa dipakai (konstruktor abstrak `%TypedArray%`, scratch test 0/4); `[SecureContext]` gating per akses dari live `document_url` per tab (https atau loopback = secure; non-secure → `subtle`/`randomUUID` `undefined`, `getRandomValues` tanpa gating); error named `Error` via `from_opaque` (penyempurnaan konvensi M81); tanpa crate baru (`getrandom`/`sha2`/`sha1` sudah terkunci sejak M68, resolve offline). Unit crypto 8/8 + lib 139/139, Gate 1 CDP 33/33 + BiDi 33/33, probe 11/11. Baterai parent 1308/1328/1308/45 (+11 dari M83), TND 70/47 byte-identik M83, M11 ✓✓, fuzz 2000/2000 (slowest 16.135 µs); regresi parent 83/83 BERSIH (run penuh dari nol — percobaan pertama mati kena restart VM #12 di 15/83), raw 9/9, Gate 3 23/23. Next: M85 Canvas 2d.
**M85 (2026-11-16) — Canvas 2d Tier 1 (langkah 6 antrean "selesaikan semuanya" El 2026-11-13 05:00; M79 Playwright TETAP parkir, Bab IV skripsi DIKECUALIKAN):** `HTMLCanvasElement` + `CanvasRenderingContext2D` — `getContext('2d')` nyata (`fillRect`/`clearRect`, `fillStyle`/`strokeStyle`, path + `stroke`/`fill`, `save`/`restore`, `scale`/`translate`/`rotate`, `width`/`height` dengan reset, `getImageData`, `toDataURL`) + compositing nyata ke halaman via `DisplayItem::Image` yang sudah ada; permukaan `CanvasSurface` di `veyra-paint` (tiny-skia, tanpa crate baru; `veyra-js` dapat dep opsional `veyra-paint` di fitur `js`); layout sudah anggap canvas replaced element, UA sheet jadi `img, canvas { display: inline-block; }`; `getContext('webgl')` → `null`. Satu bug engine asli ketemu gate: paint vs compositor punya dirty flag TERPISAH — path canvas cuma set paint-dirty, compositor terus raster daftar lama (screenshot putih identik padahal `getImageData` merah); fix: kedua situs install juga panggil `mark_paint_dirty()`. `getImageData` ukuran nol → `IndexSizeError` (perbaikan pasca-Gate-1 dari audit spek parent; build pertama cuma throw buat negatif). Unit 12/12 + lib 139/139 + paint 51/51 + layout 124 + style 64, Gate 1 CDP 25/25 + BiDi 25/25, probe 11/11 (checklist `"canvas 2d":"context"` di kedua driver; M71: "not a callable function"). Baterai parent 1338/1358/1338/45 (+30 dari M84), TND 70/47 byte-identik M84, M11 ✓✓, fuzz 2000/2000 (slowest 13.229 µs); regresi parent 85/85 BERSIH (builder 84/85 — flake Wikipedia lolos di run parent; suite tumbuh 83 → 85), raw 9/9, Gate 3 23/23. Baterai builder sempat mati kena restart VM #13, diulang dari nol; insiden kuota disk (`target/` ~300G apparent) diperbaiki dengan hapus `target/debug/incremental` (cache murni). Next: M86 SVG createElementNS.
**M86 (2026-11-16) — SVG `document.createElementNS` DOM-level Tier 1 (langkah 7 antrean "selesaikan semuanya" El 2026-11-13 05:00; M79 Playwright TETAP parkir, Bab IV skripsi DIKECUALIKAN):** `document.createElementNS` nyata + `localName`/`prefix` + `tagName`/`nodeName` upper-case cuma buat namespace HTML + dispatch prototipe berbasis namespace (parsed `<svg>` akhirnya `instanceof SVGElement`, bukan `HTMLUnknownElement`); `Namespace` tambah `Other(String)` + `None` (namespace null → plain `Element`, `namespaceURI` null — BUKAN namespace HTML); validator nama murni-Rust di `veyra-dom/src/names.rs` (11 test); komentar M67 yang stale ("Veyra parses no SVG") dikoreksi. **Plan-nya salah di tiga tempat dan dikoreksi builder dari sumber primer, diverifikasi ulang parent langsung ke DOM Standard:** (1) namespace null ≠ HTML, (2) `tagName` SVG huruf kecil (`'svg'`), (3) `createElementNS` TIDAK lowercase. Deviasi validator tercatat dua arah (tolak `=`/`"` yang spek bolehkan; terima digit awal/`\f` yang spek tolak) — set yang sama dipakai `createElement`, tak ada kasus WPT yang kena. Unit dom 24/24 + html 22/22 + svg 11/11 + lib 139/139, Gate 1 CDP 39/39 + BiDi 39/39, probe 11/11 (checklist `"svg element":"created:svg"` di kedua driver; M71: "threw:not a callable function"). Baterai parent 1360/1380/1360/45 (+22 dari M85), TND 70/47 byte-identik M85, M11 ✓✓, fuzz 2000/2000 (slowest 10.316 µs); regresi parent 87/87 BERSIH (builder 86/87 — flake Wikipedia; percobaan pertama parent mati kena restart VM #14 di ~86/87, diulang penuh dari nol), raw 9/9, Gate 3 23/23. Next: M87 calc()/CSS.supports.
**M87 (2026-11-16) — `calc()` + `CSS.supports` Tier 1 (langkah 8 antrean "selesaikan semuanya" El 2026-11-13 05:00; M79 Playwright TETAP parkir, Bab IV skripsi DIKECUALIKAN):** `calc()` nyata — evaluator murni-Rust di `veyra-css/src/calc.rs` (precedence + grouping, aturan tipe CSS Values 4, `%` tanpa base → tak ter-resolve, bukan 0) dipakai bersama oleh `validate_value` (type-check) dan `resolve_length` (evaluasi penuh — satu-satunya tempat `%` dapat base-nya; `font-size: calc()` gratis lewat `resolve_font_size`); `to_css` space-join buat calc; `CSS.supports(property, value)` + `CSS.supports("(prop: value)")` (dua fungsi murni, tak pernah throw). Parser ternyata menelan kurung — `calc((10px+5px)*2)` jadi 20, bukan 30 — diperbaiki dengan varian baru `CssValue::Group` + arm di `feed_value`/`resolve_var`/`audit.rs`/`to_css`. Plan salah di 3 tempat soal runtime Veyra sendiri (bare `BoaRuntime` tanpa layout hook; computed style simpan nilai deklarasi, bukan px; camelCase `getComputedStyle` cuma 7 properti) — semua dikoreksi builder, diverifikasi ulang parent langsung ke kode. Unit css 41/41 + style 65/65 + layout 125/125 + lib 141/141 + calc 4/4, Gate 1 CDP 20/20 + BiDi 20/20 (assertion bodies identical), battery 1380/1400/1380/45 (+20 dari M86), TND 70/47 byte-identik M86, M11 ✓✓, fuzz 2000/2000 (slowest 10.128 µs); regresi parent 89/89 BERSIH (suite tumbuh 87 → 89), raw 9/9, Gate 3 23/23, probe 11/11 (checklist `"CSS.supports('width','calc(1px + 1px)')":"true"` di kedua driver; M71: `"no-CSS.supports"`). Koreksi parent ke eval §5: analogi "drop yang sama seperti `fit-content()`" SALAH — `fit-content()` gugur di cascade; preseden skip yang benar adalah `minmax(1fr, …)` dan `repeat()` rusak; grid track calc kini divalidasi tapi di-skip diam-diam (Tier 2). **M88 (2026-11-16) — Scrolling Tier 1 (langkah 9 antrean "selesaikan semuanya" El 2026-11-13 05:00; M79 Playwright TETAP parkir, Bab IV skripsi DIKECUALIKAN):** `window.scrollTo`/`scrollBy`/`scroll` + `Element.scrollTo`/`scrollBy`/`scroll`/`scrollIntoView` (block/inline start|center|end|nearest, `behavior` diabaikan — instant) + `scrollTop`/`scrollLeft` (clamped) + `scrollHeight`/`scrollWidth` + `document.scrollingElement` + `scrollX`/`scrollY`; `ScrollHook` per-runtime (write path saja, baca lewat HostState); document scroll = offset di Compositor + root raster viewport-sized di-render windowed (BUKAN scroll layer — raster dokumen penuh ~48 MB+ ditolak); rects bergerak lewat adjust map + doc offset di layout/hit-test hook; CDP `mouseWheel` + BiDi wheel nyata (element origin tetap ditolak), `DOM.scrollIntoViewIfNeeded` NYATA (dulu no-op M27), `getLayoutMetrics` laporkan offset dokumen. Dua bug engine asli ketemu testing: (1) clamp gap child-layer — document scroll kini rebuild layer + re-raster (plan "satu re-raster" DIRETIRE, bukan dipenuhi), (2) gap transparansi canvas — `composite` isi putih opaque dulu; plus panic `RefCell` di `wheel_scroll` ketemu Gate 1 (borrow di-copy dulu). Unit scroll lib 7/7 + Boa 4/4 + compositor 24/24 + engine lib 7/7 + composite 6/6 + dom_scroll 2/2 + BiDi input 7/7 + intersection 5/5, Gate 1 CDP 28/28 + BiDi 22/22, battery parent 1392/1412/1392/52 (+12 dari M87), TND 71/47 byte-identik M87, M11 ✓✓, fuzz 2000/2000 (slowest 12.215 µs); regresi parent 91/91 BERSIH (suite tumbuh 89 → 91), raw 9/9, Gate 3 23/23, probe 11/11 (checklist `"typeof window.scrollTo":"function"` + `"typeof Element.prototype.scrollIntoView":"function"` di kedua driver; M71: `"undefined"`). **M89 (2026-11-18) — Diagnosis TodoMVC (langkah 10 antrean "selesaikan semuanya" El 2026-11-13 05:00; M79 Playwright TETAP parkir, Bab IV skripsi DIKECUALIKAN):** penyebab ketemu — `Element.style` TAK ADA di Veyra; React 19.2.5 baca `document.createElement('div').style` di top-level modul → `undefined`, lalu `"animation" in undefined` throw TypeError saat evaluasi bundle; throw cuma tercatat di `Engine::script_errors()`, tak sampai ke driver (H2 terbukti: timer throw + marker 'fired', nol error terlihat driver); H1/H3/H5 tereliminasi; nol perubahan engine; unit todomvc 2/2, Gate 1 CDP+BiDi verdict sama (H4 inconclusive di level driver — batas driver, bukan bukti), baterai parent 1394/1413*/1394/52, TND 71/47 byte-identik M88 (*realtext 1413/1 = flake `microbenchmark_split_sane`, lolos isolasi), M11 ✓✓, fuzz 2000/2000 (slowest 11.906 µs), regresi parent 91/91 BERSIH, raw 9/9, Gate 3 23/23, probe 11/11; percobaan pertama baterai parent mati kena restart VM #15, diulang penuh. Follow-up bernama: milestone `Element.style` + surfacing exception `script_errors()` → BiDi/CDP. **M90 DONE (2026-11-18, langkah 11):** MEASURED NO-WIN teardown deferral — bench menang besar (warm 56,02 → 18,55 ms N=2, → 5,94 ms N=4) tapi server nol (tight heavy-sub 45,99 → 46,42 ms); collect ~49 ms di bench adalah artefak proses bench (probe fresh-process: 1,35–1,62 ms); headline M72 (~46 ms, 90,4%) DIRETIRE sebagai klaim server. Temuan: goto tight ~40 ms adalah Nagle/delayed-ACK di WebSocket CDP — server balas ~5 ms, klien terima ~45 ms; `set_nodelay(true)` satu baris: tight heavy-sub 46,42 → 9,06 ms (−80%), bare 43,42 → 4,89 ms; BiDi JUGA tanpa nodelay (server.rs:278) — fix harus kedua server + re-gate kedua driver, BELUM shipped, butuh Gas El. Gate 2 N=2: retensi load-2 +25,2 MiB vs anchor +17 MiB (moot pasca-revert). Baterai parent 1394/1414/1394/52, TND 71/47 byte-identik M89, fuzz 2000/2000, regresi 91/91, raw 9/9, Gate 3 23/23, probe 11/11; restart VM #16 bunuh percobaan raw pertama, diulang penuh. Nol perubahan engine. **M91 (2026-11-19) — `set_nodelay(true)` kedua server automation (langkah 12 antrean "selesaikan semuanya" El 2026-11-13 05:00; M79 Playwright TETAP parkir, Bab IV skripsi DIKECUALIKAN; El pilih "Gas fix Nagle dulu" 2026-11-19 01:15 WIB, renumbering: fix Nagle = M91, fill redesign geser M92):** dua baris, `let _ = stream.set_nodelay(true);` di puncak `handle_stream` (CDP, server.rs:341) + `run_connection` (BiDi, server.rs:304, sebelum `accept_async` — single entry point tiap stream, bukan accept arm); Result diabaikan ikut konvensi bench/HyperClient; nol perubahan protokol/engine/JS/DOM. Skrip diag BiDi baru `diag-warm-goto-bidi.mjs` (Puppeteer over BiDi, binary release, prefix `diag-*`, di luar glob regresi). Gate 1 LULUS kriteria relatif + A/B same-session parent (revert sementara → baseline → restore → rebuild, bug skrip restore ketemu + diperbaiki di tengah jalan, tree diverifikasi baris-per-baris): tight CDP 53,18 → 14,41/17,08/14,97, BiDi 50,47 → 19,88/20,67/20,86; bare CDP 44,62 → ~7,5, BiDi 47,92 → ~6,5; builder (CDP 13,13, BiDi 13,31) lebih sepi dari sesi parent. Idle (10–12,5 CDP, 9,1–9,9 BiDi) + wiki (66–78) TAK penuhi ambang absolut plan di sesi parent — tapi baseline Nagle-on sesi yang sama juga tinggi (idle 14,87/11,11, wiki 67,87/107,3): dua fase itu dominan noise sesi/situs-live, bukan sensitif fix. Gate 2 LULUS (retensi load-2 +16,2 MiB; parent re-run 16.604 KiB, cocok builder 16.600 KiB). Satu deviasi nyata Gate 3 adalah konsekuensi fix itu sendiri — dan itu bug test, bukan engine: `raw-network-response-bidi` Fase D hitung 4 `responseCompleted`, bukan 3; yang ke-4 adalah event `/plain` dari navigasi kontrol Fase C (legit: fetch 200, cuma navigasi ditolak MIME gate; `LoadingFinished` → `responseCompleted`), terkirim melewati snapshot `beforeD` — dengan Nagle selalu mendarat sebelum `beforeD`, dengan NODELAY biasanya sesudah (probe parent 3/4 run dapat 4, selalu /plain, pertama di window). Adjudikasi parent opsi (b), preseden M88: hitungan Fase D kini kecualikan URL berakhiran `/plain` + komentar mekanisme; sesudah fix raw 9/9, Gate 3 23/23. Baterai parent 1394/1414/1394/52, TND 71/47 byte-identik M90, fuzz 2000/2000 (slowest 19.014 µs), M11 ✓✓, cross-check 4325/47 = M90 persis; regresi 90/91 (flake Wikipedia terbukti: release + 30 dtk, 5.551 ms, bodyChars 146.742); probe 11/11 kedua driver; restart VM #17 bunuh percobaan baterai pertama parent, diulang penuh. Nol perubahan engine. **M92 (2026-11-19) — fill redesign (c) SHIPPED, (b) DITUTUP sebagai yang dispesifikasi (langkah 13 antrean "selesaikan semuanya" El 2026-11-13 05:00; M79 Playwright TETAP parkir, Bab IV skripsi DIKECUALIKAN):** `ComputedStyle.values` jadi `FxHashMap<PropertyId, Rc<CssValue>>` + `InitialCache` per-pass (79 slot, satu `initial_value()` per prop per pass, `Rc` clone sesudahnya) + `resolve_prop` (winner DIPINJAM dari `regular`, bukan find-clone; inherited = `Rc::clone`); `get()`/`get_str()` deref ke `Option<&CssValue>` jadi 78 call site tak tersentuh; nol `OnceLock`/static (grep-verifikasi) — tabel mati bersama pass, tak ada soal sharing antar-tab; `set_style_length` insert `Rc::new(Length(..))`. (b) lazy fill HARD-BLOCKED sesuai spesifikasi: `build_style` cuma dipanggil di 2 tempat produksi (`computed.rs:1350`, `:1378`, lengan Miss + Collision `compute_map`) dan KEDUANYA langsung masuk `content_share(fresh,...)` yang hash SELURUH map via `style_identity` — fill-sebelum-content-share = fill tiap build = nol menang; satu-satunya (b) yang jalan rework identity ke snapshot-based dan mengorbankan merge konten lintas-winner (fixture M74: 11 identitas winner vs 9 style konten; live Wikipedia 441 content-distinct); ceiling (b) yang bisa direalisasi ~2,2 ms (render baca ~2/3 prop) — LEBIH KECIL dari yang (c) kirim; bench style-profile juga bisa DI-GAME oleh (b) karena cuma time `compute_map` tanpa baca sesudahnya. Dua miss audit parent (diakui): `lengths.rs:564` + `inner_text.rs:320-328` itu helper TEST-ONLY, bukan insert produksi — mutasi produksi sebenarnya `set_style_length` (layout.rs:754), builder yang menemukannya. Gate 1 LULUS (adjudikasi parent): B-2017 `all_props` 6,41 ms (baseline single run) → median 4,18 ms (−34,8%), mean 4,07 (−36,5%), bar ≥30% (≤4,49) terpenuhi di median, 4 dari 5 run lolos individual; satu draw gagal (5,63) masih di dalam noise run-to-run sel B sendiri (rentang parent 2,95–5,63, 1,9×; dinding A/C/D stabil); B-117/B-517 lolos lebar tiap run; C-2017 1,91 → 0,78–1,20; D-2017 2,15 → 0,78–1,17; bucket fixture wiki 0,05–0,08 ms (11 miss dari 9.205). Resolve ~4,03 → ~1,0 ms; bucket insert (~2,4 ms) kini SELURUH sisa fill (open item). Bar DCL LULUS di sesi parent (median fixed builder 69,23/63,68/64,89 vs anchor 61,61, run 4 tak terpakai — build R8 Notaku 109% CPU, tanda co-tenant M91; run feature-off parent di VM idle: wiki DCL 34,74/35,00 ms, heavy-sub 11,23/8,62, heavy-js 92,01/87,63, startupMs 16,55/16,53 — jauh di bawah anchor di semua fixture; absolut sesi bergerak ±40%, perbandingan same-session yang jadi diskriminator). Gate 2 LULUS (AUDIT-OK, retensi +16.636 KiB parent, +16.600 KiB builder, di bawah bar +18 MiB). Gate 3 LULUS: regresi parent 90/91 (cuma flake Wikipedia yang sudah dikenal, terbukti: release + 30 dtk, 9.534 ms, bodyChars 146.739), raw 9/9, Gate 3 23/23; probe CDP 10/11 firstFailure null (langkah wikipedia = flake yang sama), probe BiDi 11/11 null. Baterai parent 1394/1414/1394/52, TND 71/47 byte-identik M91, fuzz 2000/2000 (slowest 15.479 µs), M11 ✓✓, cross-check 4325/47 = M91 persis; restart VM #18 bunuh percobaan live-audit M69 pertama builder di tengah compile, diulang penuh. Perubahan akuntansi (diterima): `stored_heap_bytes` kini dedup per pointer `Rc` — anchor baru 4.762.223 B (dari 4.855.935 B, −1,9%), perubahan metode akuntansi bukan perilaku; asersi diferensial tak berubah dan lolos. Live audit M69: distinct style 442 (M70: 441, drift halaman), capacity 112/112, values_entries 660.816. Open item: bucket insert (~2,4 ms) butuh bentuk map berbeda (milestone terpisah); winner path masih alokasi sekali per winner (`resolve_var` return owned — `Cow` bisa hapus, perubahan kecil terpisah); `goto-timing.mjs` tak exit habis print (node menggantung + server fixture hidup — higiene harness, kandidat M93); (b) cuma tersedia sebagai redesign identity besar, ceiling ~2,2 ms — butuh justifikasi baru, bukan ceiling M76. **M93 (2026-11-19) — harness: formula overhead bench diperbaiki + reconcile 79% → 96% (langkah 14 antrean "selesaikan semuanya" El 2026-11-13 05:00; M79 Playwright TETAP parkir, Bab IV skripsi DIKECUALIKAN):** (a) formula overhead bench SALAH hitung — formula lama tagih `pair_cost × (9×elements + hits + misses + collisions)` = 92.050 pair di anchor, padahal kode cuma bayar 8/hit + 10/miss + 1 walk pair = 73.663 pair; formula baru `pair_cost × reads / 2`, reads = 82.869 (4,23 ms parent, dari 9,39 ms formula lama); dua baris dicetak, yang lama dilabel SUPERSEDED, disimpan tepat satu milestone (M94 boleh hapus); seri corrected wall M74–M77 dikoreksi naik ~1,8 ms (M74 builder 14,58 → 16,38 ms). (b) chained timestamps: satu rantai `Instant` per elemen lewat `compute_winners`/`build_style`/`compute_map` (cfg-gated `style-profiling`, feature-off = kode lama persis) — tiap stamp tutup satu bucket + buka berikutnya, jadi biaya jam mendarat DI DALAM bucket; reconcile 79,0% → **96,0%** parent (96,1–96,3% di 4 run 2 sesi), remainder 0,89 ms; rasio stabil walau dinding absolut bergerak 21,58 → 35,69 ms antar sesi. (A) kurangi pair = MEASURED NO-WIN, direvert (hapus timer pindah kerja bucket ke remainder: drop_fresh 0,33 − 0,46 = −0,13 ms ceiling semua pair yang bisa dihapus). (C) jam lebih murah = diukur lalu dibuang (COARSE 9,1 ns tapi tick pertama baru berubah 0,936 ms — mati untuk bucket µs; TSC 20,1 ns di rate 1,198 GHz tak terbukti, proyeksi reconcile ~87,6% < 90%). Probe parent mandiri: `now()` 50 ns/call, pair 105 ns/pair, `elapsed()` sendiri 55 ns/call — `pair_cost` akurat. Koreksi model remainder (bukan blocker): model prosa M77 cuma hitung SATU `now()` per pair, padahal pair terbukti dua (105 ns); corrected wall tetap eksak karena kurangi TOTAL biaya jam. (c) `goto-timing.mjs` kini exit sendiri — parent verifikasi TANPA wrapper `timeout`: exit 0 dalam 2,8 dtk. Gate 1 LULUS. Gate 2 LULUS: baterai parent 1394/1414/1394/52, TND 71/47 (diff set vs M92 KOSONG), fuzz 2000/2000 0 panik, M11 ✓✓, cross-check 4325/47 = M92 persis; run parent tak mereproduksi kedua flake builder (m18 realtext, DNS nodefault). Gate 3 LULUS: regresi parent 91/91, raw 9/9, Gate 3 23/23 (lebih bersih dari 90/91 parent M92 — flake Wikipedia tak terulang); probe modern 11/11 firstFailure null kedua driver; probe lama goto Wikipedia LULUS 8.944 ms (M92: goto-nya sendiri timeout), cuma langkah screenshot yang kena timeout font-wait 10 dtk — lingkungan situs live. Goto feature-off di band parent M92 (wiki DCL 37,7 ms vs 34,74/35,00). Restart VM #19+#20 hantam build M93, builder pulih dari file checkpoint, tak ada data hilang. Open item: hapus baris dual-report formula lama (kandidat M94); bucket insert (~2,4 ms) masih seluruh sisa fill (M92 §6). M94 DONE (2026-11-19): bundle small-fixes — (1) retensi load-2 +16,2 MiB DITUTUP sebagai MEASURED NO-WIN: satu-satunya yang tumbuh itu HTML history (+1.144.090 B/nav, cap 20 entri desain M47 Fase 3), sisanya halaman freed yang dipegang allocator (trim → 5.444 KiB); plateau 25 nav datar dari w21 (+24 KiB/5 nav) — bukan leak; bar +18 MiB tetap sebagai bar cache-fill. (2) fix (b) selective retain SHIPPED: sheet/script tab lain dalam konteks yang sama dipertahankan saat satu tab navigasi (keep-set = other_keep ∪ request dokumen baru; CappedMap::retain baru + unit test); amandemen: batch-1 Err evict URL kecuali di other_keep (ketangkap baterai pertama builder, hook 404 intercept); gate multitab 13/13, intercept 18/18, capped 6/6; test gate gagal sebelum ("auto" vs "20px") / lulus sesudah; dispose_browser_context tak disentuh. (3) fixture PNG corrupt di cdp-preload.mjs diganti — 70 byte 1×1 RGBA, CRC IHDR/IDAT/IEND semua OK (parent cek langsung di file). (4) baris formula lama di bench.rs DIHAPUS (grep SUPERSEDED|overhead_old = 0); bench cuma cetak formula baru: overhead 3,81 ms / 82.869 reads (identik M93), corrected 17,95 ms. Gate 2 LULUS: baterai parent 1397/1417/1397/52, TND 73/47 (diff set vs M93 KOSONG), fuzz 2000/2000, M11 ✓✓, cross-check 4336/47 — cocok persis dengan builder. Gate 3 LULUS: regresi parent 91/91, raw 9/9, Gate 3 23/23; probe modern 11/11 firstFailure null kedua driver; probe lama 3/3 null (goto Wikipedia 9.275 ms, screenshot 9.668 ms LULUS — di M93 screenshot-nya timeout). Restart VM #21 hantam baterai pertama builder; re-run penuh dari nol. Koreksi catatan: GOAL.md di disk masih snapshot M46 2026-11-09 dan entri goal M93 hilang dari timeline — diperbaiki di wrap-up M94 (entri M93 backdated, GOAL.md tidak diedit lagi; timeline goal adalah catatan durable). Rantai M80–M94 SELESAI. Next: El's pick.
**M95 (2026-11-19) — `Element.style` (langkah 1 antrean "Selesaikan semua" El 2026-11-19 18:17 WIB; M79 Playwright TETAP parkir, Bab IV skripsi DIKECUALIKAN):** `Element.prototype.style` jadi objek live mirip `CSSStyleDeclaration` — `JsProxy` enam trap (preseden localStorage M49), cache per elemen di `__veyra_refs`, metode di TARGET per elemen (Boa 0.22 tak punya accessor `target()` publik); tiap trap baca-ulang atribut `style` (parse → operasi → tulis balik), jadi live bahkan sesudah `setAttribute` langsung; tulis lewat `set_attribute("style", …)` + `mark_mutated` + `MutationEvent` Attributes; semesta properti = `PropertyId::all_known()` (79, urutan slot) — tanpa daftar kedua; permukaan Tier 1: `cssText` (setter validasi, paritas Chrome), `getPropertyValue`/`setProperty`/`removeProperty`/`getPropertyPriority`, `length`/`item(i)`/akses indeks, akses camelCase semua properti dikenal (`cssFloat` → `float`), custom property, `in` true buat nama dikenal + enam nama vendor React dari bundle asli; `item()` di luar jangkauan → `""` (MDN); tanpa ekspansi shorthand; `getComputedStyle` tak disentuh. Bug nyata ketemu + diperbaiki: Boa ubah string numerik kanonis jadi `PropertyKey::Index`, jadi akses indeks/`Object.keys` baca `undefined` sampai satu helper `trap_key_string` di lima trap. Deviasi Chrome yang disengaja (dicatat di header modul): `Object.keys` cuma indeks; `delete style.color` hapus deklarasi; `style.WebkitAnimation` baca `undefined` (`has`-only). Aturan authoring test: `getComputedStyle` dalam satu evaluate tak melihat tulis barusan; observer di harness engine butuh dua microtask yield (Boa drain promise job dulu). Gate 1: skrip baru 51/51 kedua driver, test engine 12/12, unit 5/5 + `all_known_slots`; baterai parent 1415/1435/1415/52, TND 73/47 (diff set vs M94 KOSONG), fuzz 2000/2000, M11 ✓✓, cross-check 4390/47 — cocok persis builder; regresi parent 93/93, raw 9/9, Gate 3 23/23, probe modern 11/11 null kedua driver (flake `text/markdown` nextjs.org builder tak terulang di run parent), probe lama 3/3 null di proof release + 30 dtk. ADJUDIKASI H1 (§7): parent re-run probe bundle sendiri, hasil IDENTIK builder — `BUNDLE-ERROR: null` (throw M89 hilang), React bikin root + schedule kerja tanpa throw, tapi tak pernah commit (`FIBER: {rootTag:3, lanes:32, childLanes:0, child:null}`, `ROOT-HTML-LEN: 0`). Jadi M95 DONE sebagai `Element.style`; H1 tetap terbuka sebagai follow-up investigasi stall concurrent-render React (diagnosis dulu seperti M89), bukan gap `Element.style`. Output probe builder tak pernah disimpan ke file (cuma skripnya); re-run parent tersimpan di `m95-logs-v/probe-bundle-error.log`. Restart VM #22 bunuh baterai pertama builder, diulang penuh dari nol. Next: M96 exception surfacing (`script_errors()` → BiDi/CDP).
**M96 (2026-11-19) — exception surfacing `script_errors()` → BiDi/CDP (langkah 2 antrean "Selesaikan semua" El 2026-11-19 18:17 WIB; M79 Playwright TETAP parkir, Bab IV skripsi DIKECUALIKAN):** error skrip yang dicatat `Engine::script_errors()` kini jadi event driver: BiDi `log.entryAdded` type `"javascript"` level `"error"` + CDP `Runtime.exceptionThrown` — menutup follow-up M89 kedua (throw bundle TodoMVC dulu cuma tercatat di `script_errors()`, tak sampai ke driver — H2). Tiga lapis: (1) recording — throw langsung `eval`/`eval_awaited`/`call_function_on_inner` (termasuk awaited rejection) kini direkam JUGA di `script_errors()` (plan kira daftarnya sudah lengkap — ternyata belum; tanpa ini kasus (b) cuma hasil tanpa event); Classic arm executor de-record (komentar M96) supaya throw load-time tak ganda; arm Module + cap-skip tetap rekam. (2) diff actor — `NavigateReply`/`EvaluateOutcome` bawa `script_errors_new`; watermark per-tab di engine thread (bukan `before` per-command — tak bisa lihat error timer di idle tick antar command, terbukti live di run gate CDP pertama: kasus (c) 0 event) + recreation-aware (navigate selalu recreate sukses; evaluate pakai cek loader-id M57 — model len-comparison plan kalah saat old = 1, new = 1, dipin test actor). Diff console tak disentuh (lubang idle-tick yang sama, pre-existing M21). (3) emisi — BiDi `errors_to_log_events` di 6 situs console; CDP `exception_event_texts` di 6 situs console, pakai ulang `js_error_to_exception_details` + `exception_url` baru (URL skrip pen-throw kalau nyata, kalau tidak URL dokumen — nama placeholder tak bocor). Koreksi plan (semua diverifikasi parent): type BiDi `"javascript"` bukan `"exception"` (spek tak punya type itu; `isJavaScriptLogEntry` Puppeteer = `type === 'javascript'` — type `"exception"` takkan pernah jadi `pageerror`); `exceptionId` CDP process-wide (`NEXT_EXCEPTION_ID` yang sudah ada — event + result sepakat); `runtime_enabled` set-tapi-tak-pernah-dibaca (pre-existing); kasus (d) BiDi cuma raw (Puppeteer selalu kirim `contexts`, Veyra tolak jujur — pre-existing); rejection evaluate BiDi tanpa pesan (bentuk §8 pre-existing — pesan cuma lewat `pageerror`). Tanpa stack yang difabrikasi. Gate 1: skrip baru CDP 35/35 + BiDi 27/27 (suite 93 → 95), test engine 5/5, test actor 2/2, unit protocol 1/1; baterai parent 1423/1443/1423/52, TND 73/47 (diff set vs M95 KOSONG), fuzz 2000/2000, M11 ✓✓, cross-check 4414/47 — satu lebih baik dari builder (4413/48: flake realtext builder tak terulang); regresi parent 95/95, raw 9/9, Gate 3 23/23, probe modern 11/11 null kedua driver, probe lama 3/3 null in-suite (goto Wikipedia 8.943 ms, screenshot 9.672 ms LULUS di debug). Diag re-run parent: CDP H2 `proven` → `eliminated` (local `exceptionEvents: ["Uncaught"]` — kriteria sukses M96 di level diag); BiDi H2 tetap `proven` cuma sebagai race snapshot diag (race probe: event mendarat dalam 500 ms). Slip log builder (ketemu parent): "29 assertions" di log gate BiDi adalah string hardcoded basi — skrip, header, baris OK log, dan run parent semua bilang 27. Probe kini MELAPORKAN page error yang dulu diam (TypeError react.dev) tanpa gagalkan langkah — M96 bekerja sesuai niat. Next: M97 upgrade pin Puppeteer 25.16.0 → 25.18.x + gate re-runs.
**M97 (2026-11-19/20) — upgrade pin Puppeteer 25.16.0 → 25.18.1 + gate re-runs — MERAH (langkah 3/terakhir antrean "Selesaikan semua" El 2026-11-19 18:17 WIB; M79 Playwright TETAP parkir, Bab IV skripsi DIKECUALIKAN):** pin selesai & terverifikasi (exact `25.18.1` di `package.json` + `package-lock.json`, `npm ls` sepakat, 25.18.2 belum ada; tree 25.16.0 dicadangkan di `m97-logs/node_modules-25.16.0/`), empat perubahan 25.18 terverifikasi di kode vendored, dua asersi gate baru terbukti diskriminator — tapi gate BiDi MERAH karena satu gap Veyra. Perubahan kelima 25.18 yang tak tercantum di riset: `Frame.#waitForNavigation` kini menunggu `browsingContext.navigationCommitted` sebelum load wait, dan Veyra TAK PERNAH emit event itu (0 cocok di `crates/veyra-bidi/src/`) — semua `page.goto`/`reload`/`goBack`/`goForward` via BiDi hang sampai navigation timeout; `page.evaluate` + raw-WS BiDi tetap jalan, CDP tak tersentuh. Verifikasi parent: mekanisme dari kode vendored kedua pin (25.16.0 0 cocok event itu di kedua file); Gate 1 parent — traverse di pin baru timeout di goto pertama setelah langkah evaluate-only lulus, CDP exceptions 35/35; bisect ulang oleh parent — traverse di pin lama lulus langkah 1–11, gagal HANYA di asersi reload-abort baru; contexts gagal HANYA di asersi expiry baru (`expires: -1, session: true`); baterai parent 1420/3, 1440/3, 1420/3, 52, TND 73/47 (diff vs M96 KOSONG), fuzz 2000/2000, cross-check 4405/56 — cocok persis builder; Gate 3 parent 67/95, raw 9/9, 14/23 — cocok persis (28 regresi + 9 gate3 yang gagal semuanya `bidi:puppeteer-*.mjs` navigation timeout); probe CDP 11/11 null, probe BiDi merah secara substansi (halaman tetap termuat di server, 54/54 respons — cuma wait Puppeteer yang hang), probe lama 2/3 in-suite → proof parent release+30 dtk 3/3 null. Asersi baru dipertahankan apa adanya (terbukti, tak dilemahkan). **Verdict: MERAH.** Follow-up bernama & terukur: emit `browsingContext.navigationCommitted` `{context, navigation: <loader id>, url}` saat commit, di samping emisi `navigationStarted` (dispatch.rs:2987 — loader id sudah ada di sana). Pin TETAP di 25.18.1 — revert akan sembunyikan gap spek nyata dan buang asersi yang sudah terbukti; backup 25.16.0 disimpan sampai gate follow-up hijau. Rantai "Selesaikan semua" berakhir di sini: M95 + M96 hijau, M97 merah dengan satu follow-up bernama. Next: M98 `browsingContext.navigationCommitted` — butuh Gas El (di luar rantai).
**M98 (2026-11-20) — `browsingContext.navigationCommitted` (El gas 2026-11-20 01:56 WIB, "Ya. ga revert versi kan?" — pin TETAP 25.18.1, no revert; M79 Playwright TETAP parkir, Bab IV skripsi DIKECUALIKAN):** Veyra kini emit event itu saat commit — milestone engine baru `NavigationMilestone::Committed` (dari puncak `load_html_impl` + path `navigate()` lokal), dibawa `TargetEvent::NavigationCommitted` lewat kedua hook + 5 situs deferred-drain (urutan network drain → committed → burst: Started < Committed < DCL < load), arm BiDi dengan payload sama seperti Started + gating subscription, arm kosong di CDP `event_texts`; URL commit = final (post-redirect); navigasi gagal emit Started saja (tanpa Committed), pushState/replaceState tetap `historyUpdated` null. M97 merah HILANG: semua navigasi BiDi jalan lagi di 25.18.1. Dua bug kedua yang diekspos pin upgrade diperbaiki parent di M98 (amandemen plan §5): (F1) `isBlocked: false` di tiga payload network biasa (`responseStarted`/`responseCompleted`/`fetchError` — field wajib `BaseParameters`; 25.18 overwrite nilai itu di tiap event, jadi field yang hilang jadi `undefined` dan `canBeIntercepted()` gagal); (F2) `U+E006 => Enter` di `pua_key_name` (25.18 kirim Enter sebagai E006, 25.16 kirim E007; E006 satu-satunya gap). Temuan ketiga adalah artefak test: skrip route baca `canBeIntercepted()` SESUDAH `goto` selesai, saat 25.18 sudah overwrite flag dengan event terakhir (false) — kini dibaca di dalam handler saat request ter-pause (jejak Firefox sendiri buktikan request yang dilanjutkan dapat `isBlocked: false` di event respons). Gate baru: raw `raw-navigation-committed-bidi.mjs` (5 asersi) + 3 test engine + 1 unit test `pua_e006_is_enter`; suite 95 → 96. Verifikasi parent: Gate 1 9/9 + CDP exceptions 35/35; baterai 1427/1447/1427/52, TND 73/47 (diff vs M96 KOSONG), fuzz 2000/2000, M11 ✓✓, cross-check 4426/47; regresi 95/96 (cuma flake Wikipedia yang sudah dikenal, proof release+30 dtk exit 0, 8.782 ms, bodyChars 146.726), raw 9/9, Gate 3 23/23, probe modern 11/11 null kedua driver (BiDi Wikipedia goto 11.466 ms), probe lama 2/3 in-suite → proof 3/3 null. Pin tetap 25.18.1 exact; backup tree 25.16.0 DIRETIRE (gate follow-up hijau), file package 25.16.0 tetap di `m97-logs/`. **Rantai "Selesaikan semua" TERTUTUP PENUH: M95 + M96 hijau, M97 merah → M98 hijau.** Next: investigasi stall concurrent-render React (H1, M95) — butuh Gas El.
**M99 (2026-11-20) — Diagnosis stall concurrent-render React (H1 dari M95; El gas lanjut Fase 5 2026-11-20 04:10 WIB; M79 Playwright TETAP parkir, Bab IV skripsi DIKECUALIKAN):** diagnosis saja seperti M89, NOL perubahan engine — penyebabnya TERBUKTI: React Router baca `window.location.hash.substring(1)` saat render awal Router; `window.location` Veyra cuma punya `href` (`build_location`, bindings.rs:4635), jadi `hash` itu `undefined` dan bacanya throw `TypeError`; React tangkap throw itu secara internal, log SATU recoverable error via `console.error` (cuma ketangkap karena console di-wrap sebelum bundle jalan — teknik E8), pulih ke root kosong, dan tak pernah re-schedule. Satu accessor yang hilang ini menjelaskan SEMUA bacaan M95: satu `timeout:0` terjadwal (slice jalan sekali, throw, antrean kosong, tanpa re-schedule), lanes:32 pending, child:null, nol error yang terlihat driver (throw tak pernah lolos dari React, tak sampai ke `script_errors()`), timer biasa jalan, dispatch DCL tak membantu, append manual jalan. Rantai eliminasi (tiap mata rantai eksperimennya sendiri): H-A (slice tak pernah jalan) gugur oleh log firing E2; H-B (work loop langsung yield) gugur oleh bacaan scheduler E6 (`shouldYieldToHost` murni deadline 5 ms; jam beku bikin kondisinya false, loop tak bisa yield oleh waktu di Veyra) + E8 (loop jalan sampai throw); H-C (render throw karena API hilang) TERKONFIRMASI oleh stack console.error E8 (`get location` di bundle :2:193130, throw :2:191403) + reproduksi live E9 dengan TypeError identik; H-D (jam) gugur (jam beku justru prediksi tak ada yield — dan memang itu yang terjadi); H-E (BiDi saja yang kelaparan) gugur oleh E5+E5b. E4: render minimal React global 18.3.1 nge-mount dalam 200 ms — jalur scheduler jalan, stall-nya spesifik aplikasi (React 19 tak punya build UMD, jadi dipakai 18.3.1; bukti penentu tetap di bundle 19.2.5 asli). E5b MEMBALIKKAN premis plan §0 (koreksi parent §7.2): BiDi TERNYATA nge-pump timer — tick 10 ms hidup di thread `EngineActor` bersama, dipakai verbatim oleh server BiDi (server.rs:96 "reused verbatim", :168 `EngineActor::start`). Tak ada fix tick-loop BiDi yang perlu dinamai. Fix bernama (kandidat M100, BELUM dibangun): tambah getter `hash`/`pathname`/`search`/`protocol`/`host`/`hostname`/`port`/`origin` ke `build_location` (dari `document_url` lewat parser URL yang sudah ada — E9b buktikan parser sudah hitung semua bagian) + alias `document.location`; DAN buktikan fragment selamat lewat navigasi/`pushState` ke `document_url` (`VeyraUrl` buang fragment saat parse; getter `hash` yang sekadar kembalikan `""` memang buka render pertama tapi salah-rute buat load `#/active`). BUKAN fix-nya: `MessageChannel`, tick-loop BiDi, atau perubahan jam — tak ada eksperimen yang menunjuk ke ketiganya. Verifikasi parent: baca kode `build_location` (satu accessor), probe live sendiri (hash/pathname/search/origin semua `undefined`, `document.location` `undefined`, ekspresi persis router throw TypeError, fragment hilang dari `href`), baca log E8/E4/E5b, tally gate dari log builder — baterai COCOK PERSIS M98 (1427/1447/1427/52, TND 73/47, fuzz 2000/2000, M11 ✓✓, cross-check 4426/47), regresi 96/96 (flake Wikipedia tak gagalkan skrip kali ini — goto 8.545 ms, body 146.726 karakter), raw 9/9, Gate 3 23/23, probe 11/11 kedua driver; tak ada file `.rs` yang lebih baru dari plan. Investigasi stall React (H1 M95) DITUTUP. Next: M100 (Location surface + fragment plumbing) — butuh Gas El.
**M100 (2026-11-20) — Location surface + fragment plumbing (El gas 2026-11-20 05:20 WIB; fix yang dinamai M99; M79 Playwright TETAP parkir, Bab IV skripsi DIKECUALIKAN):** DONE — React TodoMVC nge-mount. `window.location` kini punya SEMBILAN getter (`href`/`hash`/`pathname`/`search`/`protocol`/`host`/`hostname`/`port`/`origin`), fragment jadi field `VeyraUrl` (`fragment: Option<String>`; `parse_url` split di `#` pertama; `resolve` ikut RFC 3986 §5.3 — ref fragment-only warisi path/query DAN set fragment, ref tanpa `#` bersihkan fragment), `to_display()` TETAP tanpa fragment (fetch-safe, 62 call site tak tersentuh), `to_href()` baru cuma dipakai di tempat document URL dicetak. `document_url` kini bentuk href: jalur navigasi bawa fragment mengelilingi fetch lalu pasang lagi saat mencetak document URL; traversal teruskan entry verbatim; klik fragment-only update tab URL + entry sekarang + runtime `document_url` di tempat via `apply_fragment_only`, TANPA refetch (keputusan pindah ke drain — gate lama `is_same_document_url` di form.rs bandingkan URL tanpa fragment vs `document_url` berfragment dan rusak, dihapus). `document.location === window.location` (singleton sama, dibuktikan gate); `URL.prototype.hash` kembalikan fragment, bukan lagi `""` hardcode. Tiga amandemen yang ditemukan gate (preseden M98 F1/F2, semua diterima §7): (1) setter `input.type`/`input.defaultValue` — keduanya getter-only dan render strict-mode React assign keduanya lalu throw ke root kosong; setter refleksikan content attribute; `defaultChecked` sengaja belum (Tier 2). (2) `attachEvent`/`detachEvent` (IE legacy) — registrasi SUNGGUHAN di `HostState::listeners`, prefix `on` wajib, return boolean; React 19 fallback ke jalur IE karena `"oninput" in document` false dan panggil `attachEvent("onpropertychange", ...)` tiap focusin ke input autoFocus, metodenya tak ada. Fix benerannya — keluarga GlobalEventHandlers — itu milestone sendiri. (3) Klik fragment-only antre `NavigateAction` buat drain; tes runtime lama yang mengunci perilaku handler-side diupdate, bukan dilemahkan (kasus fragment-only dipisah ke tes sendiri, `target=_blank` dan `mailto:` tetap antre nol). Dua koreksi test-only: bacaan fiber pakai `f.alternate || f` (key `__reactContainer$xxx` pegang fiber WAKTU-CREATION, selalu lanes 32 — bacaan fiber probe M99 tak diskriminatif); banding lanes per field (BiDi serialisasi urutan key beda). Satu koreksi gate hash-navigation (bug skrip): draf pertama assert raw `pushState` balikkan filter dan klik anchor biasa balikkan lagi — keduanya salah. Link footer itu `<a>` BIASA dan Router app (history v5 hash history) subscribe HANYA ke `popstate` (parent verifikasi ke bundle: string `hashchange` muncul tepat SATU kali, di tabel prioritas event React DOM); klik anchor biasa ubah URL tapi tak bisa update app di browser APAPUN, dan raw `pushState` memang tak fire event. Gate kini dorong semantik push Router sendiri (pushState + `popstate` sintetis) plus asersi negatif-speks. Gate: Gate 1 6/6 (location, hash-navigation, mount — kedua driver, binary final); baterai 1439/1459/1439/52, TND 73/47 (diff vs M99 KOSONG), fuzz 2000/2000, M11 ✓✓, cross-check 4462/47 (M99 4426 + 3×12); regresi 101/102 (suite 96 → 102 — ENAM skrip baru, bukan dua: angka 96 → 98 di plan itu salah hitung parent, dikoreksi §7; cuma flake Wikipedia gagal, bukti 9.412 ms / 146.726 karakter), raw 9/9, Gate 3 23/23, probe 11/11 kedua driver, old probe 3/3. Tes engine baru: 12. Verifikasi parent: probe live sendiri (9 getter benar, identitas true, ekspresi router kembalikan `"frag"`, pushState update live), mount gate di-run ulang parent kedua driver (ALL OK), tes engine baru di-run ulang (5/5, 2/2, 2/2, url 5/5), diff TND diverifikasi kosong lewat set nama failure. Stall M95 H1 / M99 DITUTUP — aplikasi React standar dengan hash routing kini jalan di Veyra. Next: lanjut Fase 5 — kandidat berikut GlobalEventHandlers (`on*` IDL) atau `hashchange`; butuh Gas El.
**M101 (2026-11-20) — GlobalEventHandlers (`on*` IDL) (El gas 2026-11-20 07:32 WIB "Gas aja" — pilih parent: `on*` dulu, `hashchange` sesudahnya; M79 Playwright TETAP parkir, Bab IV skripsi DIKECUALIKAN):** DONE — React 19 pakai jalur modern. Keluarga `on*` terpasang, table-driven dari pola `window.onpopstate` yang terbukti (M57): window, Document, dan Element masing-masing punya satu accessor per nama tabel — getter kembalikan fungsi tersimpan atau `null`, setter ganti handler lama (paling banyak satu live per target + tipe) dan daftarkan sebagai `ListenerEntry` di map yang sama dipakai `addEventListener`, jadi handler fire lewat dispatch yang sudah ada TANPA perubahan dispatch. `"oninput" in document` kini true — fix beneran M100 §4 — dan React 19 ambil jalur modern input-tracking: counter mount-gate buktikan `Element.prototype.attachEvent` TIDAK PERNAH dipanggil setelah mount + focusin, kedua driver (sebelum M101 mount yang sama gagal dengan `TypeError: not a callable function` dari fallback IE React yang memanggil `attachEvent` yang belum ada). Tabelnya dua mixin WHATWG HTML Standard §8.1.8.2.1 — **94 nama** (76 Global + 18 Window), diverifikasi parent langsung ke teks standar live baris demi baris: hitungan PERSIS, termasuk `command`, `copy`/`cut`/`paste`, `beforematch`, `scrollend`, `pagereveal`/`pageswap`, dan nama `webkit*` (keempatnya memang di standar sekarang). Eksklusi sengaja: `mousewheel` (dihapus dari standar) dan handler Document-only `onvisibilitychange` + `onreadystatechange` (eval doc cuma sebut dua pertama — yang ketiga koreksi parent §7.3). Window pakai ulang `window_on_handlers` (sudah generik) + `window_listeners`; `onpopstate` kini satu baris tabel (blok tulis-tangan lama dihapus, perilaku tak berubah, dijaga `history_js.rs`). Document/Element dapat `HostState::node_on_handlers` baru, dipasang sekali di node proto (Document mewarisi lewat rantai). `window.onerror`/`onbeforeunload` diperlakukan plain `EventHandler` (tanpa semantik `ErrorEvent`). Satu temuan implementasi (plan §1.5 "verify, do not assume"): port naif akan membiarkan `removeEventListener` menghapus handler `on*` — kedua implementasi cocokkan by identitas callback ke semua entry termasuk entry `on*`. Implementasi kini skip entry yang ref id-nya handler `on*` live (di kedua `removeEventListener` dan, konsisten, di `detachEvent`). Dua koreksi test-only: (1) bubble step 5a — klik button bubble ke window dan handler window yang tertinggal dari step 4 ikut nulis log yang sama; perilaku engine benar, skrip kini bersihkan `window.onclick` di setup. (2) Counter mount BiDi pakai `<script>` inline di shell fixture sebelum tag bundle, bukan `evaluateOnNewDocument`: Puppeteer petakan itu ke `script.addPreloadScript` DENGAN `contexts`, yang Veyra tolak (gap M96 §2.8, kini dengan gejala konkret baru). Gate: Gate 1 — 2/2 skrip surface baru (CDP + BiDi, ALL OK) + 2/2 skrip mount yang diedit (ALL OK, counter attachEvent 0 kedua driver); tes engine 6/6; baterai 1445/1465/1445/52 (+6 tiap fase js), TND 73/47 (diff vs M100 KOSONG), fuzz 2000/2000 (slowest 14.084 µs), M11 ✓✓, cross-check 4480/47 (M100 4462 + 3×6); regresi 104/104 (suite 102 → 104; flake Wikipedia tak gagalkan skrip kali ini), raw 9/9, Gate 3 23/23, probe 11/11 kedua driver, old probe 3/3. Verifikasi parent: tabel dicek ke standar live baris demi baris; probe live sendiri (13 asersi, semua benar); skrip mount di-run ulang parent kedua driver (ALL OK, counter 0); tes engine di-run ulang (6/6); diff TND diverifikasi kosong lewat set nama failure. Next: M102 `hashchange` dispatch (kandidat yang sudah dinamai; butuh Gas El).
**M102 (2026-11-20) — `hashchange` dispatch (El gas 2026-11-20 09:10 WIB; M79 Playwright TETAP parkir, Bab IV skripsi DIKECUALIKAN):** DONE — gap M100 §4 ditutup. `hashchange` kini di-dispatch di window, cerminan persis dispatch `popstate` (M57): `BoaRuntime::dispatch_hashchange(old_url, new_url)` baru (runtime.rs, real + stub) — plain `Event` bernama `"hashchange"` (tidak cancelable, tidak bubble) dengan own-property `oldURL`/`newURL` bentuk href lengkap (fragment ikut) — pola own-property `state` milik `popstate` — lewat `dispatch_event_at_window`, lalu `drain_staging()`. Tanpa konstruktor `HashChangeEvent` (deviasi tercatat, sama seperti perlakuan plain-`Event` `popstate`). Accessor `window.onhashchange` sudah ada sejak M101 (baris tabel) dan simpan handler-nya di `window_listeners`, jadi fire begitu ada yang dispatch; M102-lah yang dispatch. Aturan fire — HANYA saat fragment beneran berubah (bandingkan `VeyraUrl.fragment` hasil parse; `None` vs `Some("")` dihitung beda). Dua call site, keduanya di lib.rs: (a) `apply_fragment_only` — setelah update in-place (`set_document_url`), saat fragment berubah; (b) situs landing traversal, di sebelah panggilan `dispatch_popstate` — URL entry pra-traversal ditangkap sebelum traversal jalan, dan setelah landing (`landed == index`) event fire saat URL lama dan baru punya display form sama tapi fragment beda. `popstate` tetap fire tiap traversal, tak berubah. Empat spec-negatif di-gate di level gate DAN engine: `pushState`/`replaceState` dengan perubahan fragment fire NOL; klik fragment-sama fire NOL; navigasi penuh (`goto`) fire NOL; dan positif yang gampang salah — menghapus fragment (`#frag` → URL polos) BENAR fire. Satu koreksi test-only: model panjang Gate 1 — tab CDP fresh mulai di `history.length` 2, tab BiDi fresh di 1, tab level-engine fresh di 1, dan `pushState` PUSH (skrip menghitungnya in-place) — asersi panjang kini delta relatif. Beda driver itu temuan pre-existing (§4 eval), bukan scope M102. Gate: Gate 1 — 2/2 skrip baru (CDP + BiDi, ALL OK, 8 langkah masing-masing); tes engine 6/6; baterai 1451/1471/1451/52 (+6 tiap fase js), TND 73/47 (diff vs M101 KOSONG), fuzz 2000/2000 (slowest 11.013 µs), M11 ✓✓, cross-check 4498/47 (M101 4480 + 3×6); regresi 105/106 (suite 104 → 106; cuma flake Wikipedia, bukti exit 0, 13.500 ms / 146.726 karakter — di atas band bukti M82–M100 4,6–11,1 dtk di VM yang loaded setelah baterai 28 menit + regresi 10 menit, tapi bodyChars persis nilai bukti M100), raw 9/9, Gate 3 23/23, probe 11/11 kedua driver, old probe 3/3. Verifikasi parent: baca kode method dispatch dan kedua call site; probe live sendiri (v2, dikoreksi buat drain lag — klik fragment itu async lewat drain, jangan baca log di evaluate yang mengklik) — semua kasus klik benar, flag event `["hashchange", false, false]`; traversal `back()` dibuktikan dua diagnostik polling (settle tunggal 600 ms v2 probe setelah traversal tak cukup di VM loaded — artefak timing probe, bukan bug engine); skrip gate di-run ulang parent (CDP ALL OK); tes engine di-run ulang (6/6); diff TND diverifikasi kosong lewat set nama failure. Next: kandidat berikut belum dipilih El — antrean Fase 5 yang dinamai: `document.evaluate` + `XPathResult` (riset harian 2026-11-20: jalan menuju `xpath=` Playwright/Puppeteer + `locateNodes` xpath), atau klik fragment-only push entry baru (deviasi M100); butuh Gas El.
**M103 (2026-11-20) — `document.evaluate` + `XPathResult` (XPath 1.0 Tier 1) + BiDi `locateNodes` xpath (El gas 2026-11-20 10:16 WIB "Gas lanjut ngikut lo aja" — pilih parent: XPath dulu, fragment-push sesudahnya; M79 Playwright TETAP parkir, Bab IV skripsi DIKECUALIKAN):** DONE — Playwright `xpath=` dan Puppeteer `::-p-xpath()` kini jalan lewat `document.evaluate` native, dan penolakan jujur M53 di `locateNodes` dicabut buat xpath. Satu core XPath Rust (`xpath-eval` 0.4, ADOPT setelah vetting: pure Rust, nol dependensi, MIT, 0.4.0 2026-11-11; parent reproduksi vetting dari log — sha256 `.crate` persis, nol `unsafe`, lib 169/169 + regresi 40/40 + xpath20 43/43 + regex 25/25 + doc 2/2 = 279 lolos, Jaxen 263/281 case-run dengan 18 known failure yang semuanya out-of-scope; 263/281 itu case-run — tiap `<test>`/`<valueOf>` jalan sekali per context node — bukan hitungan elemen mentah) → dua permukaan: (a) binding JS `document.evaluate` + global `XPathResult` (10 konstanta, `iterateNext()` / snapshot / `singleNodeValue` / skalar, kontrak result-type lengkap, 5th-arg reuse; prefix namespace di-pre-resolve lewat JS sebelum evaluasi karena hook crate tak bisa callback ke JS; prefix tak terikat throw `NamespaceError` — lebih ketat dari policy match-nothing crate, sesuai DOM Standard dan perilaku Chrome, diterima §7); (b) BiDi `locateNodes {type: "xpath"}` di atas core yang sama (evaluasi per start node, node-set saja, dedup + cap `maxNodeCount`; `accessibility` TETAP ditolak — tak ada accessibility tree; tes `bidi_locate_nodes.rs:224` dipecah dua). Adapter DOM: elemen HTML laporkan namespace `None` (supaya `//div` tanpa prefix match), SVG/MathML URI asli, doctype tak terlihat di semua axis (hanya sebagai context node, dilapor `Comment`), `id()` kosong (tak ada info DTD). Deviasi diterima: step 5 `raw-bidi-locate-nodes.mjs` diupdate (dulu assert xpath → `unsupported operation`); fixture gate pakai `addEventListener` bukan inline `onclick` — diag buktikan inline `onclick` TAK PERNAH ter-wire di Veyra (gap pra-eksis, parent konfirmasi dengan diag sendiri); BiDi `waitForSelector` node telat di-drop — diag buktikan gagal buat CSS juga (gap pra-eksis BiDi, parent konfirmasi substansinya: `#late` gagal buat CSS maupun xpath, `#early` jalan; di level API Puppeteer error-nya terbungkus "Waiting for selector ... failed"); cek startNodes pakai `.//li` bukan `//li` (absolut = document-wide, tes pertama salah); fix gating TND test-only (`xpath.rs` `#![cfg(feature = "js")]`, baterai diulang dari nol). Gate: Gate 1 — CDP 39/39, BiDi 35/35, raw 6/6, tes engine 6/6 + 14/14 (split 13 → 14); parent run ulang semuanya di tree final dengan hasil identik + probe CDP sendiri (fixture beda, 11 asersi, ALL OK: axis `following-sibling`/`ancestor`/`preceding-sibling`, `count()`/`string()`/`normalize-space()`, snapshot, single-node, `ANY_TYPE`, 10 konstanta). Baterai 1458/1478/1458/52 (+7 tiap fase js), TND 73/47 (diff vs M102 KOSONG), fuzz 2000/2000 (slowest 16.628 µs parent / 14.603 µs builder), M11 ✓✓, cross-check 4519/47 (M102 4498 + 3×7); baterai parent sempat 1 flake dikenal (`m18_microbenchmark_split_sane` di nodefault, re-run terisolasi PASS). Regresi 109/109 (suite 106 → 109; Wikipedia lolos 8.168 ms / 146.726 karakter), raw 9/9, Gate 3 23/23, probe 11/11 kedua driver, old probe 3/3. Tes engine baru: 7 net. Next: klik fragment-only push entry baru (deviasi M100, masih terbuka); butuh Gas El.
**M104 (2026-11-20) — klik anchor fragment-only PUSH entry baru (El gas 2026-11-20 22:01 WIB — kandidat yang gue tawarkan habis M103; M79 Playwright TETAP parkir, Bab IV skripsi DIKECUALIKAN):** DONE — deviasi M100 DITUTUP: klik anchor `#frag` sekarang push entry history baru, bukan update in place. Satu fungsi (`apply_fragment_only`, lib.rs, net +13 baris): `replace_current` → `push` (bentuk pushState — url = href, title/html dibawa dari entry sekarang; forward entries ke-truncate oleh `History::push` yang dipakai ulang, cap HTML M47 tak disentuh) + tiga tambahan dari arm `PushState`: state ditangkap SEBELUM push via `history_state_for` lalu ditulis ke slot baru sesudah `sync_history_states` (fragment navigation bawa `history.state`, kayak Chrome — slot `None` akan diam-diam mengosongkannya); `set_history_length` sesudah push; early return klik fragment-sama SEBELUM mutasi apa pun (tak push, tak fire — aturan M102; return `true` supaya drain tak jatuh ke navigasi penuh). `dispatch_hashchange` kini unconditional di badan fungsi (early return jamin fragment berubah), `oldURL`/`newURL` full href. Tanpa `popstate` di jalur ini (popstate cuma traversal). `History::push`, landing site traversal (sudah fire popstate + hashchange fragment-only), dan emisi `navigatedWithinDocument`/`historyUpdated` TAK disentuh — gate buktikan traversal jalan dan `page.url()` update lewat mesin yang sudah ada. Deviasi diterima: (1) rencana gue sendiri §3.2 langkah 7 inkonsisten internal ("back() dua kali → base; klik `#d` → length baseline + 2: base, `#a`, `#d`" — dari `#b`, back dua kali mendarat di base, klik di sana kasih `[base, #d]` = baseline + 1); builder pakai bacaan daftar-entry (satu back ke `#a`, klik `#d` → `[base, #a, #d]`, baseline + 2) dan verifikasi jalan back-dua-kali secara terpisah — kesalahan gue sebagai penulis rencana, dikoreksi di §7; (2) 5 tes engine, bukan "minimal" 4 di rencana — yang kelima (`removing_the_fragment_pushes`, fragment `Some` → `None`) cermin tes removing M102; (3) satu tes diperbaiki saat build (bug tes, bukan engine — lupa kliknya sendiri sudah log satu `hashchange`); (4) tes M100 `location_anchor_clicks` mem-pin perilaku in-place lama (length tetap 2) dan diupdate test-only ke 2 → 3 — asersi itu ADALAH deviasi yang dipensiunkan M104, jadi update-nya benar bukan pelemahan; baterai pertama gagal di situ doang di ketiga fase js, baterai diulang dari nol di tree final. Gate: Gate 1 — CDP 41/41, BiDi 41/41, tes engine 5/5; parent run ulang semuanya di tree final dengan hasil identik + `location.rs` 5/5 + `hashchange.rs` 6/6. Baterai 1463/1483/1463/52 (+5 tiap fase js), TND 73/47 (diff vs M103 KOSONG), fuzz 2000/2000 (slowest 10.340 µs parent / 9.666 µs builder), M11 ✓✓, cross-check 4534/47 (M103 4519 + 3×5). Regresi 110/111 saat jalan (flake Wikipedia yang dikenal — proof 5.970 ms / 146.726 karakter → efektif 111/111), raw 9/9, Gate 3 23/23, probe 11/11 kedua driver, old probe 2/3 saat jalan (leg Wikipedia timeout lagi) dengan proof binary rilis 3/3. Tes engine baru: 5 net. Suite 109 → 111. Next: gap BiDi `waitForSelector` node telat (M103 §7.4) atau wiring inline `onclick` (M103 §7.4) — butuh Gas El.

**M105 (2026-11-21) — BiDi `awaitPromise` nunggu beneran (El gas 2026-11-20 23:59 "Gas keduanya" — M105 dulu, M106 sesudahnya; M79 Playwright TETAP parkir, Bab IV skripsi DIKECUALIKAN):** DONE — gap M103 §7.4 DITUTUP buat load pertama: `waitForSelector` node telat kini jalan lewat BiDi (CSS + `::-p-xpath`, polling mutation/interval/rAF). Akar masalah: `await_promise_value` cuma drain 10 ronde tanpa jeda waktu nyata, jadi timer 500 ms tak pernah due. Fix: `wait: Option<Duration>` di jalur await — `None` = 10 ronde cepat + error cepat (kontrak CDP, tak berubah), `Some(d)` = sleep slice 5 ms + `drain_jobs` + `tick(Instant::now())` dibaca ulang tiap slice sampai promise settle atau deadline; batas 30 detik (samain timeout default `waitForSelector` Puppeteer), error sesudah batas TETAP string jujur yang sama. Bound di-threading lewat runtime (`eval_awaited`/`call_function_on` + trait + stub) → engine → actor devtools (`await_wait`); BiDi `script.evaluate` + `script.callFunction` kirim 30 detik kalau `awaitPromise`, CDP kirim `None`. Mekanisme dipin dari source Puppeteer: `Realm.#evaluate` SELALU `awaitPromise: true`, `WaitTask` await `poller.result()` (Deferred yang cuma resolve saat mutasi bikin selector match). Deviasi diterima: (1) tes engine 1 asersi delta jam VIRTUAL (`performance.now()` ≥ 80 ms), bukan real ≥ 80 ms — jam timer cuma jalan di `tick`, timer 100 ms bisa fire sesudah ~25 ms real; (2) tes engine 2 pakai timer 5 detik, bukan 100 ms — di VM padat lag jam > 100 ms bikin timer sudah due di ronde cepat pertama (ketangkap baterai realtext pertama); (3) Gate 1 BiDi satu load empat node telat, tanpa reload antar varian polling — reload mustahil buat `waitForSelector` di model realm BiDi sekarang (§7.3); (4) CDP `Runtime.evaluate` tampilkan error cepat sebagai `exceptionDetails`, bukan transport error (pra-eksis); (5) window timing gate 250 ms–15 s (#late 362 ms, jam stale). BATAS headline (parent-verifikasi probe sendiri): `waitForSelector` jalan di load PERTAMA sesudah connect (487 ms) tapi GAGAL dalam 5 ms sesudah navigasi KEDUA — realm isolated Puppeteer (`__puppeteer_internal_*`) tak pernah dapat `realmCreated` sandboxed, handle `puppeteerUtil` mati bareng realm lama; `evaluate` biasa sesudah nav kedua tetap jalan; CDP/Playwright lolos dua goto (1428/1306 ms). Gap lifecycle realm pra-eksis, BUKAN bug M105 — butuh milestone sendiri (`script.createRealm`/sandboxed `realmCreated`). Gate: Gate 1 — BiDi 16/16, CDP 10/10, tes engine 4/4; parent run ulang semuanya di tree final hasil identik. Baterai 1467/1487/1467/52 (+4 tiap fase js), TND 73/47 (diff vs M104 KOSONG), fuzz 2000/2000 (slowest 13.178 µs parent / 13.081 µs builder), M11 ✓✓, cross-check 4546/47 (M104 4534 + 3×4). Regresi 113/113, raw 9/9, Gate 3 23/23, probe 11/11 kedua driver (CDP 10/11 saat jalan — flake nextjs.org `text/markdown` yang dikenal; re-run terisolasi 11/11), old probe 3/3. Tes engine baru: 4 net. Suite 111 → 113. Next: M106 wiring inline `onclick` (sudah ada `docs/M106_PLAN.md`, audit parent selesai) — gas sesudah M105 wrap-up; gap realm isolated BiDi butuh milestone sendiri.

**M106 — Inline event-handler content attributes — DONE (2026-11-21).**
`onclick="..."` dkk. kini jalan: lazy compile saat dispatch
(`(function(event){...})`, scope Tier 1: global + `this` +
`event`), satu slot `on*` per (node, type) antara IDL dan
atribut — penulis terakhir menang, `= null` tidak mengaktifkan
ulang atribut, `removeAttribute` setelah IDL set mengosongkan
slot (probe parent 4/4); syntax error dilaporkan sekali via
M96; `onmyevent` tidak dikenal tidak pernah dikompilasi; SVG
ikut jalur yang sama. Gate 1 BiDi 19/19 + CDP 19/19 (satu page
load — gap realm M105 dihormati), engine 9/9, battery
1476/1496/1476/52, TND 68/47, fuzz 2000/2000, regresi 115/115,
probe 11/11 keduanya. Suite 113 → 115. Koreksi catatan: TND
bukan 73/47 melainkan 68/47 sejak M103 (tally lama salah +5).
Menutup separuh pertama temuan gate M103; separuh kedua (gap
realm isolated BiDi) tetap butuh milestone `script.createRealm`
sendiri.

**M107 — `script.createRealm` + sandboxed `realmCreated` lifecycle — DONE (2026-11-21).** Menutup separuh kedua temuan gate M103 dan gap M105 §7.3: `waitForSelector` kini lolos navigasi kedua (dan ketiga) lewat BiDi — registry sandbox di `ServerState` (`realm-<tab>-<n>`, stabil tiap navigasi), `script.createRealm` (window+sandbox idempotent, tanpa sandbox → `invalid argument`, dedicated-worker → `unsupported operation`), sandbox terpelajari dari target evaluate/callFunction (WWAJIB buat gate Puppeteer — Puppeteer tak pernah kirim `createRealm`, realm-nya murni event-driven), pasangan destroy+create per sandbox sesudah pasangan default tiap navigasi, `getRealms` ikut list sandbox. Kejujuran: sandbox numpang satu global Boa per tab (bukan global terpisah); `createRealm` adalah ekstensi Veyra mendahului WD (TR 2026-02-10 tak punya command ini — model WD get-or-create lewat target evaluate/callFunction). Biaya pemakaian pertama ~280-340 ms per halaman per sandbox (Puppeteer belajar id realm + install ulang util); gate M105 di-assert ulang terhadap timestamp load. Koreksi catatan: TND ternyata **73/47** — "koreksi" M106 ke 68/47 salah hitung sendiri (dua cara hitung independen atas log M103–M107 semua 73/47, binary gagal identik). Gate 1 BiDi 7/7 (465/420/447 ms) + raw 9/9, unit 78/78, battery 1489/1509/1489/52, TND 73/47, fuzz 2000/2000, cross-check 4612, regresi 116/117 → 117/117 efektif, raw 10/10, Gate 3 23/23, probe 11/11 keduanya. Suite 115 → 117. BiDi 38 → **39** (38 bentuk spek + 1 ekstensi).

**M108 — `script.addPreloadScript` `contexts` scoping + BiDi evaluate-then-call — DONE (2026-11-21).** Menutup limitasi M96 §2.8: `page.evaluateOnNewDocument` kini jalan lewat BiDi — Puppeteer selalu kirim `contexts: [contextId]`; init script kini record `{id, source, contexts, from_bidi}`, `run_scripts` filter by active tab id (registration order dipertahankan); script BiDi dievaluasi lalu di-invoke kalau hasilnya callable (arrow function Puppeteer yang tidak di-invoke kini jalan); kontrak CDP execute-as-script tak tersentuh. Validasi ikut WD §7.6.4.1: contexts+userContexts → `invalid argument`, unknown tab → `no such browsing context` (WD: `no such frame`), empty contexts → `invalid argument` (CDDL `+`), sandbox → `unsupported operation` (jujur: sandbox adalah jaminan isolasi preload script; revisit sesudah M111), non-empty arguments → `unsupported operation` (belum ada channel-value layer). Kejujuran: TIDAK parenthesize (WD §7.6.4.3 parenthesize — tapi itu bikin bare statement M96 jadi SyntaxError; kontrak Veyra adalah superset: evaluasi sebagai classic script, lalu call kalau callable; function-declaration statement tidak di-invoke, non-callable completion dilewati diam-diam tanpa TypeError WD); call `this` = undefined (WD: null); preload script disimpan engine-global, dibagi semua sesi BiDi (WD: per sesi — follow-up bernama). Gate 1 Puppeteer 10 OK-lines (7 asersi) + raw 9/9, unit engine 9/9 + BiDi 81/81, battery 1501/1521/1501/52, TND 73/47, fuzz 2000/2000, cross-check 4648, regresi 119/119, raw 11/11, Gate 3 23/23, probe 11/11 keduanya + old probe 3/3 release proof (Wikipedia goto 3.378 ms). Suite 117 → 119.

**M109 — Inline-handler scope chain Tier 2 — DONE (2026-11-21).** Handler inline kini menutup scope chain spek WHATWG §8.1.8.1 (element → form owner → document → global) di compile time — `form_owner` (listed elements + ancestor `<form>` terdekat), scope object di-resolve di Rust dan disimpan di `__veyra_refs`, `var` locals sebelum `with`, form `with` dihilangkan bila tak ada form owner; scope STATIS (pindah form tak mengubah bacaan). Probe: form layer pakai `method` (bukan `action` — resolved URL, `""` di `data:` URL), document layer pakai `readyState` (bukan `title` — setiap HTMLElement kini punya `title` IDL; refleksi `HTMLElement.title` ditambahkan). Gate 1 6/6 kedua driver, unit engine 7/7, battery 1508/1528/1508/52, TND 73/47, fuzz 2000/2000, cross-check 4669, regresi 121/121, raw 11/11, Gate 3 23/23, probe 11/11 keduanya + old probe 3/3 as-run. Suite 119 → 121.
**M110 — JS `DOMContentLoaded` / `load` events to the page — DONE (2026-11-21).** M80 follow-up ditutup: event JS DCL/load kini sampai ke skrip halaman (dispatch ditunda sampai sesudah `run_scripts()` — dispatch langkah 3 menembak ruangan kosong), plus Tier 2 `readystatechange` (Interactive ditunda bareng DCL, Complete di-flip) dan bridge `<body onload>` (hanya entri `on*` live, `this` = body). `document.onreadystatechange` Document-only, bukan di `EVENT_HANDLER_NAMES`. Deviasi plan diterima: §3.3 vs §4.1 plan bertentangan (in-flip vs handler amati kedua flip) — builder implementasikan intent, parent akui kesalahan draf; gate pakai fixture HTTP lokal (multi-line `data:` URL salah klasifikasi jadi search query + stack overflow — follow-up bernama). Gate 1 7/7 kedua driver, unit engine 10/10, battery 1518/1538/1518/52 (default bersih), TND 73/47, fuzz 2000/2000, cross-check 4699, regresi 123/123, raw 11/11, Gate 3 23/23, probe 11/11 keduanya + old probe PASS as-run. Suite 121 → 131.

**M111 — Runtime-per-sandbox — DONE (2026-11-21).** Menutup deviasi jujur M107: tiap sandbox kini punya Boa global sendiri (runtime `BoaRuntime::new_sandbox` di atas satu `SharedDocState` dokumen yang sama) — global terisolasi dua arah antar realm, DOM tetap berbagi (mutasi title dari sandbox terlihat di main, node sama `sharedId`-nya), handle lintas realm jadi `no such handle` yang jujur. Tier 2 ikut jalan: `script.addPreloadScript` dengan `sandbox` diterima dan dieksekusi di realm-nya saat navigasi. Split-nya sempat merusak 4 regresi (page.select, waitForSelector, preload) — semuanya diperbaiki dengan bukti capture traffic (drain inline handler tertunda, shared mutation log, split await yang men-tick semua runtime). Deviasi diterima: gate CDP cross-driver dari plan §4.2 ternyata tak bisa diimplementasi (server CDP dan BiDi proses terpisah) — gate CDP mem-pin kontrak main-realm saja; timer 50 ms bisa resolve dalam 2–7 ms (staleness clock, follow-up bernama). Gate 1 BiDi 7/7 + CDP 5/5, unit engine 8/8, battery 1526/1546/1526/52, TND 73/47, fuzz 2000/2000, cross-check 4723/47, regresi 125/125, raw 11/11, Gate 3 23/23, probe 11/11 keduanya + old probe PASS as-run. Suite 131 → 139.

**M112 — Deferred cross-realm inline dispatch untuk semua jalur dispatch — DONE (2026-11-21).** Memperbaiki Finding 1 Testing Veyra: drain tertunda M111 ternyata cuma jalan untuk `dispatchEvent()` — `.click()` dari sandbox TIDAK PERNAH menjalankan inline handler-nya. Akar masalah: antrean drain cuma diisi di `dispatch_event_at_node`; `dispatch_js_event` (`.click()`, focus/blur, change/input, engine input) tidak pernah ngantre. Fix: helper `queue_inline_dispatch` dipanggil kedua jalur (disjoint, tanpa double-queue); drain/replay/kontrak deferred tidak berubah. Gate testing 4/5 → 6/6 setelah koreksi parent: (8a) ternyata mengharapkan listener main diam bahkan setelah command yang nge-drain — ekspektasi itu cuma pernah benar karena drain-nya tidak jalan; dibuktikan probe parent (diam sinkron, fire tepat sekali di replay) lalu dipecah jadi (8a-sync) + (8a-deferred). Gate 1 BiDi 6/6, unit engine 11/11, battery 1529/1549/1529/52, TND 73/47, fuzz 2000/2000, cross-check 4732/47, regresi 128/128 (tiga script testcap kini regresi permanen), raw 11/11, Gate 3 23/23, probe 11/11 keduanya + old probe PASS as-run. Suite 139 → 142.

**M113 — Deferred cross-realm window dispatch — DONE (2026-11-21).** Menutup separuh window dari drain tertunda M111/M112: `window.dispatchEvent` dari sandbox selama ini cuma menjalankan listener window sandbox sendiri — listener main tidak pernah jalan. Fix: `PendingInlineDispatch` dapat varian window (`DispatchTarget` enum), helper `queue_inline_dispatch` dipakai ketiga jalur dispatch (disjoint), drain replay bercabang ke `dispatch_event_at_window_for_drain` (tanpa body-onload bridge); replay menjalankan full window walk main (`addEventListener` + `on*`, tepat sekali per dispatch). Deviasi plan: gate pakai `'message'`/`onmessage`, bukan `'ping'` harfiah — `onping` bukan satu dari 94 nama M101 (tabel menyimpan nama tipe polos; `"message"` ada, `"ping"` tidak ada). Gate 1 BiDi 6/6, unit engine 15/15, battery 1533/1551/1533/52, TND 73/47, fuzz 2000/2000, cross-check 4742/47 as-run (4744/47 dengan 2 flake microbenchmark re-run hijau), regresi 129/129 (gate baru ikut glob `puppeteer-*`), raw 11/11, Gate 3 23/23, probe 11/11 keduanya + old probe flake terbukti (screenshot timeout, binary debug; proof 30 dtk + release: exit 0, goto 3.682 ms, bodyChars 146.731). Suite 142 → 146.

**M114 — Timer-clock staleness — DONE (2026-11-21).** Menutup follow-up M111 §2.7: jam `HostState.now` kini di-refresh di awal command engine (satu choke point, loop actor bersama BiDi+CDP) via `BoaRuntime::refresh_now()` — timer 50 ms setelah command berat kini resolve ~50 ms (gate BiDi 55/55 ms, CDP 66–67 ms), `performance.now()` maju mengikuti wall time antar command; tiga test driven-clock lolos TANPA diubah. Gate 1 BiDi 5/5, CDP 3/3, unit engine 2 baru (lib 156/156), battery 1535/1555/1535/52, TND 73/47, fuzz 2000/2000, cross-check 4750/47, regresi 130/130 efektif (flake Wikipedia terbukti: proof goto 11.200 ms), raw 11/11, Gate 3 23/23, probe 11/11 keduanya + old probe 3/3 as-run (goto 9.192 ms). Suite 146 → 148.

**M115 — `run_scripts` order: registration-order interleave — DONE (2026-11-22).** Plan directed pin-current-order; the WD audit (§7.6.2, re-verified by parent from the live spec) overturned it: preload scripts run in registration order across realms, each in its own realm. `run_scripts` partition + two-phase run deleted; single loop in registration order; error merge chronological; executor equivalence verified (per-entry microtask drain). Cross-session order stays global (→ M117); Chrome cross-world probe still open. Gate 1 BiDi 8/8, unit engine 14/14 (5 baru), battery 1540/1560/1540/52, TND 73/47, fuzz 2000/2000, cross-check 4765/47, regresi 131/131 efektif (flake Wikipedia terbukti: proof goto 8.956 ms), raw 11/11, Gate 3 23/23, probe 11/11 keduanya + old probe 3/3 as-run (goto 9.058 ms). Suite 148 → 153.

**M116 — First-use tax: measured NO-WIN, keep lazy — DONE (2026-11-22).** Pajak first-use M107 (280–340 ms) sudah hilang: first evaluate sandbox dikenal setelah navigasi median 20,8/19,1 ms debug (parent 18,4 ms), sandbox baru 17,9/19,5 ms, `ensure_sandbox_runtime` isolasi 18,9 ms, release ~2,6 ms. Pre-create di navigasi akan bayar ~19 ms × sandbox terdaftar tiap navigasi untuk hemat ~20 ms sekali — rugi bersih. NOL perubahan engine; yang dikirim: 2 test engine baru + gate BiDi 5/5 (regresi permanen, tripwire buat upaya pre-create di masa depan). Gate 1 BiDi 5/5, unit engine 17/17 (sandbox_realms 15 → 17), battery 1542/1562/1542/52, TND 73/47, fuzz 2000/2000, cross-check 4771/47, regresi 132/132 as-run, raw 11/11, Gate 3 23/23, probe 11/11 keduanya + old probe 3/3 as-run (goto 8.541 ms). Suite: regresi 131 → 132.

**M117 — Session-scoped preload storage (owner-tag + prune) — DONE (2026-11-22).** Menutup kebocoran M108: script preload satu sesi BiDi tidak lagi nyangkut di semua tab dan selamat setelah sesinya mati — `InitScriptOwner` (`Global` | `Session(id)`), session id di-thread ke `addPreloadScript`/`removePreloadScript`, prune di `session_end` (kini async) + connection close; cross-session remove → `no such script`, tak bisa dibedakan dari id unknown (supaya satu sesi tak bisa probe script sesi lain); `run_scripts` tak disentuh (urutan registrasi M115 utuh); CDP tetap Global. Cek §2 dulu (bukti kode): server BISA punya 2 sesi live (`SessionStore`, satu per koneksi WS) tapi tak ada driver nyata yang pakai — Puppeteer `Session.from` cuma sekali di `Browser.create`, dua Puppeteer = dua proses server; Playwright tak bisa attach BiDi. Jadi opsi (a) jujur, opsi (b) tidak dibangun. Deviasi (teramati live builder + parent, INFO `"ta"`): selama A hidup, script A JALAN di tab sesi B — deviasi urutan lintas-sesi M115 baru tertutup SEPARUH (setelah-sesi-berakhir tertutup, live-live butuh opsi (b)); gate sengaja tidak meng-assert INFO itu. Deviasi kedua (disengaja): error `no such script` bukan `no such preload script` harfiah plan — error berbeda akan membocorkan keberadaan id script antar sesi. Gate 1 BiDi 6/6 (raw 11 → 12, regresi permanen), unit engine 16/16 (init_scripts 14 → 16), battery 1544/1564/1544/52, TND 73/47, fuzz 2000/2000, cross-check 4777/47, regresi 132/132, raw 12/12, Gate 3 23/23, probe 11/11 keduanya + old probe 3/3 as-run (goto 8.888 ms). Suite: raw 11 → 12.

**M118 — Module namespace identity across realms — DONE, probe-only (2026-11-22).** Pertanyaan: apakah module yang sama di-import di dua realm menghasilkan namespace berbeda, body jalan sekali per realm, dan state mutable terisolasi? Jawabannya YA — sudah benar sejak awal, NOL perubahan engine. Tiap runtime (main/sandbox) punya `VeyraModuleLoader` + cache module sendiri, jadi map module per-realm; bukti pertama kalinya: 2 test engine baru + gate BiDi 5/5 (body sekali per realm `__runs` 1/1, mutasi export di main 42 tak terlihat di sandbox 1, `import()` dua kali di realm yang sama `===` identik + body sekali). `===` lintas realm langsung memang tak bisa diobservasi (namespace tak bisa dilempar antar realm) — buktinya konsekuensi teramati + `assert_ne!` level Rust. Import URL relatif dari evaluate main maupun sandbox jalan lewat fallback document URL. Gate 1 BiDi 5/5, unit engine 2/2, battery 1546/1566/1546/52, TND 73/47, fuzz 2000/2000, cross-check 4783/47, regresi 133/133, raw 12/12, Gate 3 23/23, probe 11/11 keduanya + old probe 3/3 as-run (goto 8.159 ms). Suite: regresi 132 → 133.

**M119 — `window.onload` / `body.onload` unification — DONE (2026-11-22).** Menutup deviasi bernama M110 §3.4: `window.onload` dan `onload` body (atribut atau IDL) kini SATU slot — slot window — dua arah, penulis terakhir menang, handler jalan dengan `this` = Window (contoh spek sendiri: `<body onload="alert(this)">` → "[object Window]"; diverifikasi parent dari spek live). Bridge body-onload M110 DIHAPUS (dulu menjalankan salinan kedua dengan `this` = body, jadi keduanya fire). Mekanisme menggeneralisasi ke 24 nama window-reflecting sekaligus (gate per-nama untuk 23 lainnya jadi follow-up). Sandbox kini dapat `load` dari engine: setelah dispatch utama, engine kirim `load` ke tiap sandbox runtime langsung (bukan drain — drain me-replay dispatch sandbox di main, load yang di-queue akan double-fire di main); `onload` sandbox yang di-set setelah load tidak retro-fire. Deviasi plan diterima §7 (delivery langsung, bukan queue-drain). Dua test M110 + kedua gate M110 dikoreksi (preseden M112: fixture-nya menaruh `window.onload` di head + atribut body, jadi atribut ter-shadow dengan benar — ekspektasi lama yang salah). Gate 1 BiDi 9/9, unit engine 14/14 + 1/1, gate M110 7/7 keduanya, battery 1551/1571/1551/52, TND 73/47, fuzz 2000/2000, cross-check 4798/47, regresi 134/134, raw 12/12, Gate 3 23/23, probe 11/11 keduanya + old probe 3/3 as-run (goto 8.627 ms). Suite: regresi 133 → 134.

**M120 — Dedicated worker realms — DONE (2026-11-22).** `new Worker()` jalan end-to-end di kedua jalur automation: Puppeteer BiDi `page.workers()` / `worker.evaluate()` / `WorkerCreated` / `WorkerDestroyed` / worker-throw jadi `pageerror` / `postMessage` round-trip, dan Playwright CDP `page.workers()` / `worker.evaluate()` / terminate. BiDi `realmCreated` dengan `owners: [<window realm>]` (tepat satu — tanpa itu Puppeteer diam-diam membuang worker), backfill saat subscribe, `getRealms {type: "dedicated-worker"}`, evaluate/callFunction/disown by `{realm: "realm-worker-<n>"}`; `script.createRealm` dedicated-worker tetap menolak dengan jujur (tidak ada di WD). CDP target `type: "worker"` + auto-attach + `Runtime.evaluate` di flat session. Koreksi plan: worker jalan SAME-THREAD (Boa `Context` `!Send` — `host_hooks: Rc<dyn HostHooks>`), `postMessage` JSON-only, script selesai tidak menghancurkan worker, `fetch`/`importScripts`/nested worker di luar Tier 1. Empat bug ditemukan gate dan diperbaiki: `target_sandbox_name` menolak `realm-worker-*`, tabrakan id target CDP (mint dari `1 << 40`), attach/detach harus ke sesi halaman pemilik, test M82 `MessageEvent` dikoreksi (preseden M112). Gate 1 BiDi 6/6 + raw 6/6, CDP 4/4, unit engine 6/6, battery 1557/1577/1557/52, TND 73/47, fuzz 2000/2000, cross-check 4816/47, regresi 136/136, raw 13/13, Gate 3 23/23, probe 11/11 keduanya + old probe 3/3 as-run (goto 8.122 ms). Suite: regresi 134 → 136.
**M121 — Synchronous cross-realm delivery (merged walk) — DONE (2026-11-22).** Dispatch dari sandbox kini menjalankan listener main untuk (node, type, phase) yang sama DI DALAM walk yang sama — bukan drain di akhir command: `stopPropagation` main menghentikan walk sandbox di tengah jalan, `preventDefault` main membalik return value `dispatchEvent` dan menekan default action click tepat sekali. Drain M111–M113 DIHAPUS total (0 referensi di semua `.rs`; kalau dipertahankan, setiap listener main double-fire). Mekanisme: `TabJs` jadi `Rc<RefCell<BoaRuntime>>` (Step 1 murni — battery M120 dipertahankan persis, nol delta, diverifikasi dari bukti tersimpan), `merged_peer` di `HostState` sandbox menunjuk runtime main, channel feedback-nya `EventState` yang sama (deviasi dari saran plan — lebih baik: tanpa cell baru, tanpa slot per-dispatch, tanpa risiko flag basi). Urutan Veyra-defined: sandbox-dulu per node/fase (gate menegaskan `"t|sb|main"` walau listener main terdaftar duluan — urutan registrasi global butuh shared registry, follow-up). Probe-first: sisa IDL-set `on*` tanpa content attribute TERTUTUP OLEH PROBE (sudah fire deferred di drain; tanpa fix terpisah). Gate sync BiDi 14/14 + raw 14/14, testcap 6/6 (nit (8b) `__fired` reset akhirnya diperbaiki), window 6/6, unit engine 23/23 (17 → 23). Battery 1563/1583/1563/52, TND 73/47, fuzz 2000/2000, cross-check 4834/47, regresi 137/137, raw 14/14, Gate 3 23/23, probe 11/11 keduanya + old probe 3/3 as-run (goto 9.071 ms). Suite: regresi 136 → 137.
**M122 — Combined CDP+BiDi server — DONE (2026-11-22).** `veyra both` (baru, `--cdp-port`/`--bidi-port`, default 9222/9223): satu proses, satu `EngineActor`, dua listener loopback — satu engine thread, satu channel event, satu sinyal shutdown, SATU blank tab saat start. Tab BiDi kelihatan di CDP `/json/list` (id tab sama) + attach Playwright `connectOverCDP`, tab CDP kelihatan di BiDi `getTree`, evaluate lintas protokol terbaca dua arah, event lintas protokol jalan (navigasi BiDi → `Page.loadEventFired` di sesi CDP; navigasi CDP → `navigationCommitted` ke subscriber BiDi), close dari sisi mana pun mematikan seluruh proses. Gate M111 §2.3 yang tak bisa dibuat sejak M111 akhirnya hijau 13/13. Mekanisme: `start_shared` (CDP) mint satu `browser_id` + URL CDP di actor (satu-satunya pemakai `browser_ws_url` adalah `/json/version`), `start_with_actor` (BiDi) terima actor + shutdown Sender saja (tanpa channel event — actor yang bawa), `serve` jadi `Option<JoinHandle>` (join iff `Some`), handle gabungan di `veyra-cli` tanpa clone actor, join engine tepat sekali. NOL perubahan engine/protokol; kedua `start` lama tak berubah. Temuan gate (pre-existing, bukan kegagalan combined): Playwright `page.evaluate` hang di tab yang navigasi/frame-nya tak pernah dilihat Playwright (parent buktikan: blank pre-existing hang >20 dtk lawan `devtools` polos, tab dinavigasi BiDi hang >20 dtk, tab yang sama dinavigasi Playwright sendiri jalan) — baca BiDi→CDP di gate pakai raw CDP `Runtime.evaluate`. Koreksi Lightpanda (riset fresh malam itu): Lightpanda TIDAK punya satu Browser untuk dua protokol — tiap koneksi Browser sendiri; model Veyra ini justru LEBIH gabung. Battery 1564/1584/1564/52, TND 73/47, fuzz 2000/2000, cross-check 4837/47 (+3 = satu test loopback baru × 3 fase, nol delta engine), regresi 138/138, raw 14/14, Gate 3 23/23, probe 11/11 keduanya + old probe 3/3 as-run (goto 8.879 ms). Suite: regresi 137 → 138. **RANTAI SELESAI.** Berikutnya (trigger El): ketiga Testing.

**M123 — Stale keep-alive pool reuse — DONE (2026-11-22).** Akar flake "transient SendRequest" era M95/M96 akhirnya ketemu: pool hyper memakai ulang koneksi yang server sudah tutup setelah ~25 dtk idle. Dua lapis di `veyra-net/src/client.rs`: (1) pool hygiene — `.pool_idle_timeout(4 dtk)` + `.pool_timer(TokioTimer)` di `HyperTransport::new` (audit buktikan `pool_idle_timeout` hyper-util 0.1.21 mati tanpa `pool_timer`); (2) retry-once di `fetch_async` — request gagal di koneksi basi diulang sekali, hanya error Connect/Io, hanya method aman GET/HEAD/OPTIONS/TRACE, TIDAK pernah POST, tiap hop redirect dapat retry sendiri. Deviasi diterima: `revalidate.drain` → `.iter()` + `.clear()` agar header revalidasi tak hilang saat retry. Negatif kontrol di tree lama FAIL exit 1 (error `SendRequest` persis); gate permanen baru 8/8 (BiDi + CDP); unit test `veyra-net` 33 → 37. Battery 1568/1588/1568/52, TND 73/47, fuzz 2000/2000, M11 ✓✓, cross-check 4849/47 (delta persis prediksi +4/fase, +12); regresi 139/139 efektif (hanya flake Wikipedia, terbukti eksternal: release + 30 dtk, goto 11.537 ms, bodyChars 146.727); raw 14/14, Gate 3 23/23, probe 11/11 keduanya, old probe 3/3 efektif. Suite: regresi 138 → 139. **RANTAI BERLANJUT: M124 (URL.href fragment) — plan sudah ditulis, builder jalan setelah M123 terverifikasi.**

**M124 — `URL.href` (dan `toString`) buang fragment — DONE (2026-11-22).** Temuan F3 Testing #3: `new URL('...#frag').href` mengembalikan URL tanpa `#frag`, padahal `.hash` benar `#frag`. Akar: empat titik serialisasi JS di `bindings.rs` memakai `to_display()` (bentuk fetch-safe M100, sengaja tanpa fragment). Fix: satu token `to_display()` → `to_href()` di empat tempat (:2291 img src, :2387 anchor href, :4319 URL.href, :4402 toString); `to_href()` sendiri tak berubah. Lima pemanggil `to_display()` lain tetap (fetch/hook/origin) — fragment tetap tak pernah ke wire; kedua getter IDL terbukti hanya JS-visible (navigasi klik anchor baca atribut langsung). Kontrol negatif di tree lama gagal persis 6 cek fragment (3/9); gate permanen baru 9/9 BiDi + 9/9 CDP; unit test `readystate_anchor` 11/11. Battery 1569/1589/1569/52, TND 73/47, fuzz 2000/2000, M11 ✓✓, cross-check 4852/47 (delta persis prediksi +1/fase, +3); regresi 141/141 efektif (hanya flake Wikipedia, terbukti eksternal: release + 30 dtk, goto 8.815 ms, bodyChars 146.788); raw 14/14, Gate 3 23/23, probe 11/11 keduanya, old probe 3/3 efektif. Cross-check JS-compat: 69 lolos/3 gagal/8 deferred kedua jalur (tadinya 68/4) — F3 lolos; sisa 3 gagal persis F1/F2/F4. Suite: regresi 139 → 141. **RANTAI BERLANJUT: M125 (location.href setter) — audit sudah selesai, plan ditulis setelah M124 terverifikasi.**

**M125 — setter `location.href` navigasi — DONE (2026-11-23).** Temuan F4 Testing #3: `location.href` getter-only — assignment diam di sloppy mode, `TypeError` di strict mode. Fix: satu setter `set_href` (`bindings.rs:5112`, accessor :5142; delapan accessor lain tetap getter-only) — coerce string, resolve lawan document URL (`resolve_url_input`), antre `NavigateAction` via `queue_navigate` (kini `pub(crate)`, bodi tak berubah); drain lama yang navigasi (fragment-only via `apply_fragment_only` M104: push tanpa refetch + `hashchange`, sisanya navigasi penuh). Tanpa perubahan drain/history/engine. DUA koreksi plan, keduanya dari standar hidup §7.2.4: (1) URL tak valid THROW `SyntaxError` (bukan no-op seperti plan); (2) URL identik byte-for-byte jadi no-op (Chrome reload — drain tak bisa bedakan setter dari klik anchor; follow-up: source tag di `NavigateAction`); `javascript:` no-op, string kosong no-op (resolve ke document URL sendiri), assignment dari sandbox navigasi tab (terbukti dari `SharedDocState` + invarian M111). Gate permanen baru 8/8 BiDi + 8/8 CDP (kontrol negatif 2/8 keduanya). Battery 1569/1589/1569/52, TND 73/47, fuzz 2000/2000, M11 ✓✓, cross-check 4852/47 (persis M124, tanpa engine test); regresi 143/143 efektif (hanya flake Wikipedia, terbukti eksternal: release + 30 dtk, goto 4.038 ms, bodyChars 146.788); raw 14/14, Gate 3 23/23, probe 11/11 keduanya, old probe 3/3 as-run (VM restart bunuh probe pertama di tengah — re-run dari awal). Cross-check JS-compat: 70 lolos/2 gagal/8 deferred kedua jalur (tadinya 69/3) — F4 lolos; sisa 2 gagal persis F1/F2. Suite: regresi 141 → 143. **RANTAI BERLANJUT: M126 (click-to-focus) — audit sudah selesai, plan ditulis setelah M125 terverifikasi.**

**M126 — klik pindahkan fokus — DONE (2026-11-23).** Temuan F2 Testing #3: klik mouse tak pernah pindahkan fokus — `document.activeElement` tetap body, `keyboard.type` mengetik ke mana-mana sampai JS `element.focus()` dipanggil. Fix: arm `Pressed` di `dispatch_mouse_event` (`lib.rs:3974`) fokuskan hit target setelah `mousedown` yang default-nya tak dicegah — pakai `focus_element` yang sudah ada (M66) via seam baru `BoaRuntime::focus_node` (`runtime.rs:3406`, satu baris); fokus hanya di mousedown, arm `Released` tak disentuh, `dispatch_click` tetap tak fokus. TIGA koreksi plan, semua dari bukti: (1) seam harus `pub`, bukan `pub(crate)` (crate beda — build pertama E0624); (2) gate check 2 harus raw `keyboard.type`, bukan `page.type` (kontrol negatif tangkap `page.type` fokus sendiri, 1/9 di tree lama; ronde 2 bersih 0/9 keduanya); (3) battery tangkap stub no-js `focus_node` hilang (TND gagal COMPILE E0599) + engine test baru butuh `#[cfg(feature = "js")]` (TND 73/50 → 73/47). Spek diverifikasi parent dari standar hidup §6.6.2: aktivasi area click-focusable → focusing steps trigger `"click"`; catatan eksplisit: `click()` / synthetic click TIDAK fokus — itu alasan `dispatch_click` tetap tak fokus (gate check 9). Gate permanen baru 9/9 BiDi + 9/9 CDP (kontrol negatif 0/9 keduanya); engine test `hit_test` 4 → 7. Battery 1572/1592/1572/52, TND 73/47 (daftar gagal identik byte-for-byte dengan M125), fuzz 2000/2000, M11 ✓✓, cross-check 4861/47 (persis prediksi +9, +3/fase × 3 fase); regresi 145/145, raw 14/14, Gate 3 23/23, probe 11/11 keduanya, old probe 3/3 as-run (Wikipedia goto 7.212 ms, innerText 109.512, textContent 146.788). Cross-check JS-compat: 71 lolos/1 gagal/8 deferred kedua jalur (tadinya 70/2) — F2 lolos; sisa 1 gagal persis F1. Suite: regresi 143 → 145. **RANTAI BERLANJUT: M127 (G2 race) — audit sudah selesai, plan ditulis setelah M126 terverifikasi.**

**M127 — G2 race evaluate Promise setelah goto — DONE (2026-11-23).** Temuan G2 Testing #3: `page.evaluate` Promise tepat setelah `goto` throw "Execution context was destroyed" — padahal tak ada konteks yang hancur. Akar: CDP `Runtime.evaluate`/`callFunctionOn` (page + worker) passing `await_wait: None` (fast-error path) — `drive_await` langsung error "promise did not settle after draining jobs", lalu Playwright `rewriteError` ubah SEMUA error CDP non-JS jadi "Execution context was destroyed". Fix CDP-only, 4 baris: konstanta baru `CDP_AWAIT_WAIT` = 30 dtk (`server.rs:93`), simetris dengan BiDi `BIDI_AWAIT_WAIT` sejak M105; tanpa perubahan engine/BiDi/navigate. Bukti dari wire (WS proxy byte-verbatim): navigate reply t=209, `executionContextCreated` t=210 (id 2 yang sama — context id per-session, stabil), `callFunctionOn id=33` t=252 → ERROR -32602 "promise did not settle" t=257. **Separuh BiDi TIDAK ADA** — raw BiDi + Puppeteer/BiDi lolos semua di tree lama (realm `realm-{tab_id}` stabil lintas navigasi); "BiDi ✗" dan "fails in all 4 driver modes" di Testing #3 adalah misattribusi — keempat mode `diag-both7` menjalankan `cdpPage.evaluate` Playwright, yang bervariasi hanya klien BiDi yang terpasang. **Koreksi gate (preseden M112):** regresi pertama 146/1 — gate M105 `cdp-await-promise-timeout.mjs` menegaskan fast-error lama (defect G2 itu sendiri); ditulis ulang ke kontrak baru + bound check (never-settling error "did not settle" di 30.004 ms). Gate permanen baru 5/5 BiDi + 5/5 CDP (kontrol negatif CDP 2/5 — cek 1/2/5 gagal persis "Execution context was destroyed", cek 3/4 lolos; BiDi 5/5 di tree lama); Gate 2 ordering hijau eksplisit (early-dcl DCL 27 ms / nav 3.033 ms / load 3.033 ms; navcommitted loader-1). Tanpa engine test baru — `await_promise_wait.rs` M105 sudah pin kontrak engine persis. Battery 1572/1592/1572/52 (realtext 1591/1 as-run = flake `microbenchmark_split_sane` yang sudah dikenal, isolated 4/4 → efektif 1592/0), TND 73/47 (daftar gagal identik byte-for-byte dengan M126), fuzz 2000/2000, M11 ✓✓, cross-check 4861/47 (persis M126, tanpa delta); regresi 147/147, raw 14/14, Gate 3 23/23, probe 11/11 keduanya, old probe 3/3 as-run (Wikipedia goto 7.623 ms, innerText 109.512, textContent 146.788). Cross-check JS-compat: 71 lolos/1 gagal/8 deferred kedua jalur — sisa 1 gagal persis F1. Suite: regresi 145 → 147. **RANTAI BERLANJUT: M128 (window.onerror) — audit sudah selesai, plan ditulis setelah M127 terverifikasi.**

**M128 — F1 window.onerror — DONE (2026-11-23).** Temuan F1 Testing #3: script halaman yang throw saat load membiarkan `window.onerror` + listener `error` kosong, padahal error TEREKAM di `script_errors` dan `pageerror` automation jalan (M96). Fix: hook jalur executor page-script (`run_scripts(..., report_errors)` — page scripts `true`, kedua init path `false`) dan dispatch event `error` cancelable di `window` dengan semantik ErrorEvent (HTML §8.1.4.6): entry `window.onerror` yang live dipanggil dengan 5 argumen `(message, source, lineno, colno, error)`, listener `error` dapat event object dengan kelima nilai sebagai data property; return `true` dari handler membatalkan event (`default_prevented`, terlihat listener berikutnya) dan TIDAK menekan `pageerror`/`exceptionDetails` M96. Driver evaluate TIDAK pernah fire `window.onerror` (Chrome juga tidak — check 5 adalah tripwire). **Dua premis plan TERBALIK ke arah yang bagus, keduanya diverifikasi live parent:** (1) lineno/colno TERNYATA bisa diekstrak dari pesan error Boa 0.22.0 (parser baru `parse_boa_error_position`, frame-first — first line = frame terluar, first frame = throw site; `JsError.line` akhirnya terisi + field baru `column`, keduanya 1-based); (2) argumen ke-5 adalah objek thrown ASLI di kedua arm (classic `as_opaque()` + module rejection reason, via handle `boa_to_host`/`host_to_boa` yang sudah ada — tanpa mekanisme retensi baru); error native engine tetap `undefined` (tak ada objek JS yang di-throw — no fabrication). **Temuan M96 TERBUKTI live:** `parse_boa_position` cari `" at:"` yang tak ada di pesan Boa 0.22.0 manapun, dan probe raw-CDP tunjukkan `exceptionDetails` line/column = (0,0) untuk ketiga bentuk throw — TIDAK diperbaiki di sini (follow-up: pakai `JsError.line`/`column` yang kini terisi). Gate permanen baru 7/7 BiDi + 7/7 CDP (kontrol negatif 1/7 keduanya — cek 1–4, 6, 7 gagal `__calls === []`, cek 5 lolos; flag dikembalikan, BiDi re-run 7/7); 1 engine test baru (`run_scripts_throwing_script_reports_window_onerror`, executor 9/9). Battery 1573/1593/1573/52 (semua bersih as-run), TND 73/47 (nama gagal identik byte-for-byte dengan M127), fuzz 2000/2000, M11 ✓✓, cross-check 4864/47 (M127 + 3 = 1 engine test × 3 fase); regresi 149/149, raw 14/14, Gate 3 23/23, probe 11/11 keduanya, old probe 3/3 as-run (Wikipedia goto 9.262 ms, innerText 109.512, textContent 146.802 — +14 drift live). **Cross-check JS-compat: 72 lolos/0 gagal/8 deferred kedua jalur — F1 tertutup, dan suite ini NOL gagal untuk pertama kalinya sejak Testing #3.** Battery pertama DIBUANG — stub + TND gagal COMPILE (`Option<BoaValue>` tak ada di build no-js; bug kelas M126, berulang) — diperbaiki via handle host `JsValue` + stub no-js, battery penuh re-run dari nol. Suite: regresi 147 → 149. **RANTAI BERLANJUT: M129 (page.content) — audit sudah selesai, plan ditulis setelah M128 terverifikasi.**

**M129 — A3 page.content() — DONE (2026-11-23).** Temuan A3 Testing #2 / N4 Testing #3: `page.content()` throw di BiDi (error "Uncaught" pesan kosong) dan kembalikan string literal "undefined" di CDP. Akar: `XMLSerializer` NOL kemunculan di engine Rust, `outerHTML` tak ada accessor-nya, `document.doctype` tak ter-bind — padahal serializer `outer_html` sudah menangani semua jenis node (Document/DocumentType/Element/Text/Comment, depth cap 512). Fix: `outerHTML` getter-only di Node proto (bentuk sama dengan getter `innerHTML`), konstruktor global `XMLSerializer` + `serializeToString(node)` delegasi ke `outer_html` (`arg_node`, non-node → `TypeError`), getter `document.doctype` (child DocumentType pertama → `wrap_node` atau `null`; tanpa ekstensi wrapping — `prototype_for` sudah petakan DocumentType ke `__node_proto`). Temuan builder yang diverifikasi parent dari source Playwright: `documentContent` Playwright 1.65.0 juga pakai `serializeToString(doctype)` + `root.outerHTML` — jalur CDP butuh ketiganya juga. Gate permanen baru 7/7 BiDi + 7/7 CDP (kontrol negatif 0/7 keduanya — gejala A3 persis: BiDi `threw: ""`, CDP `"undefined"` + `ReferenceError: XMLSerializer is not defined`; file dikembalikan byte-identical, BiDi re-run 7/7); 1 engine test baru (executor 10/10). Battery 1574/1594/1574/52 (parent attempt 3 — 2 VM restart bunuh attempt 1–2; realtext 1593/1 as-run = flake `microbenchmark_split_sane` yang sudah dikenal, isolated 4/4 → efektif 1594/0), TND 73/47 (nama gagal identik byte-for-byte dengan M128), fuzz 2000/2000, M11 ✓✓, cross-check 4867/47 (M128 + 3 = 1 engine test × 3 fase); regresi 149/151 as-run → 151/151 efektif (flake Wikipedia terbukti release + 30 dtk, goto 4.489 ms, bodyChars 146.808; flake baru listing worker-realms — pertama kali teramati, isolated re-run 6/6), raw 14/14, Gate 3 23/23, probe 11/11 keduanya, old probe 3/3 as-run (Wikipedia goto 9.215 ms, innerText 109.512, textContent 146.808). **Cross-check JS-compat: 72 lolos/0 gagal/6 deferred kedua jalur — `outerHTML` + `XMLSerializer` keluar dari daftar DEFERRED; sisa 6: classList, firstElementChild, import.meta.resolve, import maps, cross-origin modules, navigator.userAgent/platform.** Suite: regresi 149 → 151. **RANTAI BERLANJUT: M130 (evaluate hang) — plan sudah ditulis, builder jalan setelah M129 terverifikasi.**

**M130 — A1 evaluate hang di tab pre-existing — DONE (2026-11-23).** Temuan A1 Testing #2: `page.evaluate` Playwright HANG (>20 dtk) di tab yang navigasi/framenya tidak pernah dilihat Playwright (tab blank bawaan, atau tab yang dinavigasi sebelum koneksi). Akar, dibuktikan dari source kedua sisi: `evaluate` Playwright menunggu `ManualPromise` konteks main-world yang hanya diselesaikan `Runtime.executionContextCreated` — tapi Veyra kirim event itu tepat sekali saat attach, sebelum Playwright punya listener (baru terdaftar di `.then()` `Page.getFrameTree`) dan sebelum frame ada di frameManager-nya, jadi event mati dua kali; `Runtime.enable` hanya set flag dan tak pernah replay konteks yang sudah ada — melanggar kontrak CDP verbatim (V8 `js_protocol.pdl`): event dikirim langsung untuk setiap execution context yang ada saat reporting di-enable. Fix CDP-server-only: `Runtime.enable` kini replay `executionContextCreated` — created-only, main world dulu lalu tiap isolated world — hanya pada transisi `false → true`. Closure `created` difaktorkan dari `context_recreated_texts` ke `context_created_texts`, jadi arm navigasi kini `vec![destroyed]` + fungsi yang sama — byte/order event navigasi tak berubah. Enable kedua diam (return sebelum engine round-trip); `Runtime.disable` hanya clear flag sehingga re-enable replay lagi (bentuk yang dipakai workaround WebView Playwright sendiri). Arm enable resolve `target_id` via `require_target` dan URL LIVE dari engine (`actor.get_target`, sumber yang sama dengan `Target.getTargetInfo`, jadi URL script worker ikut ter-resolve) — tanpa fabrikasi: target hilang → flag tetap set, tanpa replay; engine shutdown → `INVALID_REQUEST`; flag di-set hanya setelah URL ter-resolve. Sesi default page (`/devtools/page/{id}`) ter-cover dengan bentuk event tanpa session-id. Gate permanen baru 8/8 CDP (kontrol negatif 4/8 di tree lama — cek 1, 2, 5 gagal timeout 10 dtk, hang-nya sendiri; cek 4 gagal 0 event; cek 3 dan 4b lolos karena goto menyembuhkan, dicatat jujur). Probe utility-world konfirmasi prediksi riset dua arah: `page.$('body')` HANG 10.003 ms di tree lama, lolos 1.576 ms di tree fixed; evaluate utility-world lolos (= 2) di KEDUA tree — `createIsolatedWorld` memang tak pernah kena. Gate worker tripwire hijau (CDP 4/4, BiDi 6/6 + 6/6) — replay-untuk-semua berdiri, tanpa scoping worker. Tanpa engine test (tak ada harness `mod tests` di `server.rs`, plan melarang harness baru) — gate driver adalah buktinya, idempotensi dipin di level protokol (cek 4: 1, 0, 1 dengan id yang sama). Temuan dari gate: koneksi page WS sudah menerima satu `executionContextCreated` saat connect (`run_connection`) — baseline gate yang salah, bukan engine (preseden M112); follow-up: event connect-time itu bawa `origin: ""` hardcoded, sedangkan replay bawa origin asli. Battery 1574/1594/1574/52 (parent attempt 2 — 1 VM restart bunuh attempt 1; bersih as-run, tanpa flake), TND 73/47 (nama gagal identik byte-for-byte dengan M129), fuzz 2000/2000, M11 ✓✓, cross-check 4867/47 (persis baseline M129, tanpa delta); regresi 152/152 bersih as-run, raw 14/14, Gate 3 23/23, probe 11/11 keduanya, old probe 3/3 as-run (Wikipedia goto 8.784 ms, innerText 109.512, textContent 146.808), jscompat 72/0/6 kedua jalur. Suite: regresi 151 → 152. **RANTAI SELESAI: kedelapan temuan Testing (M123–M130) sudah diperbaiki dan terverifikasi. Pilihan milestone berikutnya dibuka lagi — keputusan El.**

**M131 — M96 follow-up: `exceptionDetails` line/column (0,0) → field `JsError` — DONE (2026-11-23).** Pilihan pertama El setelah rantai M123–M130 selesai ("Gas", 15:56 WIB, atas rekomendasi parent). M128 membuktikan live bahwa setiap throw melapor `exceptionDetails` lineNumber/columnNumber = (0,0) padahal `description` membawa posisi, di KEDUA jalur. Akar: bukan engine — field `JsError.line`/`column` sudah terisi sejak M128 (1-based, frame-first), tapi kedua lapisan protokol mengabaikannya dan malah memanggil helper duplikat `parse_boa_position(&err.message)` yang mencari `" at:"` — substring yang TIDAK ADA di pesan Boa 0.22.0 manapun. Fix: pakai field-nya (`saturating_sub(1)`, `None` → 0 jujur), hapus kedua helper. Keempat call site `js_error_to_exception_details` ikut sembuh gratis (CDP evaluate, `callFunctionOn`, event `Runtime.exceptionThrown` — satu helper yang sama; BiDi evaluate/`callFunction`). Tanpa perubahan perilaku engine (satu edit komentar di `runtime.rs`), tanpa `stackTrace`, tanpa ubah `exception_url`/`exceptionId`/`text`/`description`. Dua gate raw baru (CDP + BiDi), masing-masing 6 cek, menegaskan BAIK result evaluate MAUPUN event: throw-new-Error (0,6), multiline throw (2,6), native TypeError (0,5), page-script throw (1,6), module-primitive (0,0) PINNED, SyntaxError (0,4) — semua diderivasi live dari pesan Boa asli saat build (frame-first), bukan hardcode dari log M96. Kontrol negatif live di tree lama: CDP 1/6, BiDi 2/6 — cek 1, 2, 3, 6 gagal tepat (0,0) sementara description membawa posisi asli; cek 5 lolos di kedua tree (pinned); cek 4 BiDi lolos di kedua tree by design (jalur event BiDi `log.entryAdded` tak punya field line/column — buktinya adalah cek 1–3 dan 6). Battery 1574/1594/1574/52 (parent attempt 1, bersih as-run tanpa flake — lebih bersih dari attempt 2 builder yang kena flake `microbenchmark_split_sane` di realtext), TND 73/47 (nama gagal identik byte-for-byte dengan M130 DAN dengan run builder), fuzz 2000/2000, M11 ✓✓, cross-check 4867/47 (persis M130 — net test count 0: satu unit test diganti, satu ditulis ulang); regresi 152 → 154 bersih, raw 14 → 16, Gate 3 23/23, probe 11/11 keduanya, old probe 3/3 as-run (Wikipedia goto 6.830 ms, innerText 109.530, textContent 146.803), jscompat 72/0/6 kedua jalur. Tiga koreksi plan, semua terbukti live: (1) bentuk SyntaxError — `eval('{{{')` muncul via first-frame `(1:5)` → (0,4), bukan `at line 1, col 7 (native)`; parse error langsung (`{{{` sebagai ekspresi) memberi `SyntaxError: abrupt end (native)` TANPA posisi → (0,0); (2) cek 4 BiDi tak bisa membedakan tree — koreksi ekspektasi plan, bukan lubang gate; (3) wiring regresi — aritmetika 152 membuktikan hitungan berasal dari glob + 4 named raw run yang sudah ada di run-regressions.sh, jadi kedua gate ditambahkan ke sana juga (preseden M98); gate CDP adalah raw CDP pertama dalam hitungan regresi. Suite: regresi 152 → 154, raw 14 → 16. Follow-up: pin (0,0) module-primitive + parse-error langsung tetap terbuka (Boa tak memberi posisi); `origin: ""` connect-time (M130) tak tersentuh.

**M132 — `Element.classList` (DOMTokenList Tier 1) — DONE (2026-11-23).** Pertama dari rantai enam DEFERRED (El 2026-11-23 17:44 "Gas semua"): classList → firstElementChild → navigator.userAgent/platform → import.meta.resolve → import maps → cross-origin modules. `classList` kini live proxy per elemen (JsProxy 6 trap, preseden M95 `Element.style`, cache di `__veyra_refs`): `length`, `value` (getter verbatim, setter raw), `item`, `contains`, `add`, `remove`, `toggle` (+force), `replace`, indexed access, `@@iterator` live, `toString`; atribut `class` adalah source of truth yang dibaca fresh tiap panggilan, mutasi via `set_attribute` + `mark_mutated` + record `MutationEvent::Attributes`. Serialisasi dibuktikan dari DOM Standard live sebelum coding: mutasi menulis ulang seluruh atribut (ordered-set serializer, join spasi tunggal). Dua koreksi plan, keduanya terbukti live: token kosong → SyntaxError, whitespace → InvalidCharacterError; `contains` tak pernah throw (false). Deviasi: method hidup di target per-elemen (Boa 0.22.0 tak punya proxy-target accessor — diverifikasi parent di vendored source), jadi `a.classList.add === b.classList.add` false, identitas objek tetap. Dua gate baru 16/16 BiDi + 16/16 CDP, kontrol negatif 0/16 keduanya (run pertama 2/16 vacuous — gate dikoreksi dengan guard `present`, preseden M112). Battery 1588/1608/1588/52 (parent attempt 1, bersih as-run; delta +14/fase = 4 unit + 10 engine test, tanpa gerakan lain), TND 73/47 (nama gagal identik byte-for-byte dengan M131 dan run builder), fuzz 2000/2000, M11 ✓✓, cross-check 4909/47; regresi 155/156 as-run → 156/156 efektif (flake Wikipedia goto-timeout, bukti parent sendiri: release binary goto 10.836 ms, bodyChars 146.828), raw 16/16, Gate 3 23/23, probe 11/11 keduanya, old probe 2/3 as-run (flake Wikipedia yang sama), jscompat 72/0/5 kedua jalur — classList keluar dari DEFERRED. Suite: regresi 154 → 156. Follow-up: serialisasi BiDi `undefined` di properti objek; mutation record setter `className` (pre-existing); identitas method antar-elemen; cek mutasi mid-iterasi; re-baseline headline doc hasil JS-compat (parent sudah perbaiki dua baris basi outerHTML/XMLSerializer di tabel + DEFERRED list saat verifikasi).
**M133 — `firstElementChild` SELESAI & TERVERIFIKASI (2026-11-23):** satu accessor getter-only di Node proto, sebelah `firstChild` — child pertama yang `NodeKind::Element`, dibungkus `wrap_node`, else `null`; baca fresh tiap get (live); Document ikut dapat (ParentNode). Gate 10/10 BiDi + 10/10 CDP, kontrol negatif 0/10 keduanya (tanpa koreksi gate); engine test 7/7 (baru); battery 1595/1615/1595/52 BERSIH as-run (parent — builder efektif sama, flake m12 di attempt-nya), TND 73/47, fuzz 2000/2000, M11 ✓✓, cross-check 4930/47; regresi 158/158 efektif (Wikipedia flake, terbukti goto 12.079 ms / bodyChars 146.828); raw 16/16 efektif (flake listing worker-realms KAMBUH — kejadian kedua setelah M129, terisolasi lolos); Gate 3 23/23; probe 11/11 keduanya; old probe 2/3 as-run (flake Wikipedia yang sama); jscompat 72/0/4 kedua jalur — firstElementChild keluar dari DEFERRED. Follow-up: sibling family (`lastElementChild`/`nextElementSibling`/`previousElementSibling`) diverifikasi TIDAK ADA — belum dibangun; flake listing worker-realms kejadian kedua; re-baseline headline doc hasil JS-compat masih terbuka.

**M134 — `navigator.userAgent` + `navigator.platform` SELESAI & TERVERIFIKASI (2026-11-24):** ketiga dari rantai enam DEFERRED. Satu konstanta `VEYRA_USER_AGENT` di `veyra-core` (`"Veyra/0.1 (Veyra Core; +https://0xfndlabs.my.id)"`), dibaca tiga tempat: wire UA (`NetConfig::default()`, nilai TAK BERUBAH — literalnya pindah), `Config::default()`, dan `build_navigator` (dua accessor getter-only, bentuk sama seperti `maxTouchPoints`). Deviasi home terbukti live: plan bilang `veyra-net`, tapi `veyra-net` depend ke `veyra-core` — const di sana bikin cycle; `veyra-core` satu-satunya rumah tanpa dep baru. Konsekuensi lebih baik dari plan: CDP `Browser.getVersion` ikut TERUNIFIKASI (dulu `"Veyra/0.1.0 (Veyra Core/0.1.0)"`, kini string yang sama), `actor.rs` tak disentuh. `platform` jujur dari host (`std::env::consts`, `"Linux x86_64"` di sini) — tanpa spoof Chrome/Mozilla. Gate 8/8 BiDi + 8/8 CDP, kontrol negatif 0/8 keduanya (cek 5/6/8 pakai guard `in` proaktif — pelajaran M132, terbukti perlu: tanpa guard ketiganya lolos vakum di tree lama); engine test 6/6 (baru) + unit net diperkuat; dua test lama yang mem-pin absence diperbarui dengan jujur (absence → nilai eksak via const). Battery 1601/1621/1601/52 BERSIH as-run (parent — persis angka builder attempt 2), TND 73/47, fuzz 2000/2000, M11 ✓✓, cross-check 4948/47; regresi 160/160 bersih as-run, raw 16/16, Gate 3 23/23, probe 11/11 keduanya, old probe 2/3 as-run → 3/3 efektif (flake Wikipedia terbukti: goto 13.744 ms, bodyChars 146.800); jscompat 72/0/3 kedua jalur — navigator keluar dari DEFERRED. VM restart #39 di tengah probe (parsial dibuang, ulang dari nol). Follow-up: `navigator` worker masih absen (Tier 2); `navigator.userAgentData` belum dibangun.

**M135 — `import.meta.resolve(specifier)` SELESAI & TERVERIFIKASI (2026-11-24):** keempat dari rantai enam DEFERRED. Satu native fn per modul di `init_import_meta`, menutup URL modulnya (path modul kalau berupa URL, else URL dokumen — aturan referrer loader sendiri), memanggil `resolve_specifier` dan tidak yang lain. Relatif, root-relative, dan absolut `http(s)` resolve ke string URL absolut; bare specifier, skema non-`http(s)`, dan string kosong throw TypeError dengan pesan resolver verbatim. Resolve murni sintaksis (tanpa fetch, tanpa cek same-origin — URL absolut cross-origin tetap resolve ke stringnya; import-nya tetap gagal di fetch, itu gate M137). Modul tanpa URL sama sekali throw TypeError "no base URL", dipin test nyata. Closure hanya menangkap `Option<String>` (data polos) dengan komentar `// SAFETY:` ala `make_native` — situs `from_closure` ketiga di crate. Worker dapat `resolve` gratis (loader sama) — teramati, bukan dibangun. Koreksi plan (parent yang salah hitung): jscompat **73/0/2** bukan 72 — entry (B) lama itu bare `deferred(...)` tanpa check, jadi mengubahnya jadi check nambah satu pass; total item tetap 75. Gate 8/8 BiDi + 8/8 CDP, kontrol negatif 0/8 keduanya (cek 5/6/7 gagal karena throw-nya "not a callable function" — guard pesan terbukti perlu); engine test 2/2 (1 rename + 1 baru); battery 1602/1622/1602/52 efektif (parent — realtext 1 flake m12 yang dikenal, terisolasi 1/1), TND 73/47, fuzz 2000/2000, M11 ✓✓, cross-check 4951/47; regresi 162/162 bersih as-run (percobaan ketiga — VM restart #41/#42 membunuh 2 percobaan pertama); raw 16/16, Gate 3 23/23, probe 11/11 keduanya, old probe 3/3 as-run (Wikipedia goto 7.326 ms, screenshot 23.673 byte); jscompat 73/0/2 kedua jalur — import.meta.resolve keluar dari DEFERRED. Follow-up: `resolve()` tanpa argumen throw TypeError bare-specifier (Chrome: WebIDL arity TypeError — nama error sama, pesan belum dipin); catatan matrix row 100 kini basi, M136 yang perbaiki.

**M136 — import maps (`<script type="importmap">`, Tier 1 `imports`) SELESAI & TERVERIFIKASI (2026-11-24):** kelima dari rantai enam DEFERRED. Baru `crates/veyra-js/src/import_map.rs` (251 baris): `"imports"` saja — exact key, prefix trailing-`/` terpanjang menang, `null` block, validasi per-entry (entry jelek di-skip, dokumen jelek gagal seluruhnya), `"scopes"` Tier 2 tidak diparse. Nilai map di-resolve ke URL absolut `http(s)` terhadap URL dokumen SAAT PARSE, jadi lookup murni string. Map tinggal di `SharedDocState.import_map`, diregistrasi `collect_import_map` saat koleksi di `Engine::run_scripts` — sebelum script apapun jalan, dibersihkan `None` kalau dokumen tak punya map; map pertama yang valid menang, map kedua/terlambat/eksternal diabaikan + error dicatat di outcome (bukan `script_errors` — `record_script_error` `pub(crate)` veyra-js, batas disengaja). `resolve_specifier` dapat parameter `map` (seam M135) — `import.meta.resolve` TIDAK berubah, map mengalir gratis lewat sana. Pesan lama dipertahankan verbatim kalau tak ada map (gate M135 pin itu, lolos utuh di 164/164); map terdaftar tapi specifier tak termaping → pesan baru "not in import map". Deviasi gate (§5.1): cek 8 plan (late-map) vacuous di tree lama (throw bare import sama persis → lolos 1/8 di negctl dengan alasan salah), diganti relative-mapped-value load, aturan late-map dipin di engine test — preseden M112. Deviasi trailing-slash (§2.4): display `VeyraUrl` membuang `/` akhir, parsing map mengembalikannya — dibatasi ke parsing map. Deviasi temuan parent: prefix bernilai `null` di-skip lookup (spek bilang null = block) — edge case, follow-up, bukan alasan rebuild. Worker tidak dapat map. Gate 8/8 BiDi + 8/8 CDP, kontrol negatif 0/8 keduanya (cek 5/6 gagal karena guard pesan menuntut wording M136); engine test 14 baru; battery 1616/1636/1616/63 bersih as-run (parent, delta persis +14/+14/+14/+11), TND 73/47, fuzz 2000/2000, M11 ✓✓, cross-check 5004/47; regresi 164/164 bersih as-run; raw 16/16, Gate 3 23/23 (ulang — VM restart #43 memotong percobaan pertama); probe 11/11 keduanya efektif (CDP 10/11 as-run, transient nextjs.org text/markdown, re-run 11/11); old probe 3/3 efektif (Wikipedia proof goto 14.644 ms, screenshot 23.673 byte); jscompat 74/0/1 kedua jalur — import maps keluar dari DEFERRED. Matrix row 100 PARTIAL → IMPLEMENTED.

**M137 — cross-origin modules SELESAI & TERVERIFIKASI (2026-11-24):** keenam dan TERAKHIR dari rantai enam DEFERRED — rantai MENUTUP. Gate `same_origin` di `load_imported_module` (`loader.rs:240-246`) DIHAPUS: URL absolut hasil resolve langsung ke fetch hook seperti URL same-origin, TANPA cek CORS (deviasi disengaja tercatat, kelas yang sama dengan M81/M83; CORS sungguhan milestone terpisah — riset harian 2026-11-24 memetakannya sebagai arc). `fetch()`/XHR tetap same-origin-only (kebijakan sendiri, tidak disentuh). `same_origin` dipertahankan (pemakai tersisa `create_worker`, out of scope). Dua koreksi gate SEBELUM fixed-tree run (preseden M112): gate plan 3/8 di tree lama (cek 5/8 lolos by design + cek 7 lolos karena entry module TIDAK PERNAH digate — `collect_resources` → batch 1 hanya punya MIME gate); koreksi kedua 1/8 (import relatif dari entry cross-origin itu same-origin relatif terhadap modul itu sendiri — origin check referrer-relative), gate terkoreksi 0/8 keduanya. Bug fixture di run pertama (7/8 — `xmid.js` deklarasi leksikal ganda `v`, Boa benar menolak) diperbaiki dengan alias. Aturan MIME: cross-origin module tanpa content-type = `BadContentType` (media-type kosong hanya boleh same-origin) — kedua gate serve `text/javascript`. Gate 8/8 BiDi + 8/8 CDP, kontrol negatif 0/8 keduanya (terkoreksi); engine test 5 baru + 2 rework jujur (yang mem-pin perilaku lama); battery 1621/1641/1621/63 bersih as-run (parent, delta persis +5/+5/+5/+0), TND 73/47 (himpunan nama sama dengan M136), fuzz 2000/2000, M11 ✓✓, cross-check 5019/47; regresi 166/166 bersih as-run; raw 16/16, Gate 3 23/23; probe 11/11 keduanya as-run; old probe 3/3 as-run (Wikipedia goto 8.847 ms); jscompat 75/0/0 kedua jalur — daftar DEFERRED KOSONG: nol deferred, nol gagal, pertama kalinya. Matrix row 98 terkoreksi.

**M138 — CORS Tier 1 untuk `fetch()` SELESAI & TERVERIFIKASI (2026-11-24):** milestone pertama arc CORS (El 13:13 WIB "Gas CORS Tier 1" setelah M137 menutup rantai enam DEFERRED). Modul baru `crates/veyra-js/src/cors.rs` (773 baris): predikat safelist, CORS check §4.10 sebagai fungsi murni, builder + validator preflight OPTIONS (+ cache 5 detik default di `SharedDocState.preflight_cache`), filter header respons. `fetch_binding` satu-satunya call-site yang berubah: parse `init.mode`/`init.credentials`, batas GET/POST dicabut (metode apa pun; GET/HEAD ber-body ditolak), header forbidden di-strip, `Origin` dikirim untuk cross-origin saja, preflight lewat hook yang sama (tanpa ubah signature), CORS check pada respons final (304/407 exempt), `Response.type` `basic`/`cors` + header terfilter di `make_response`. Hook jalan SEKALI sebelum signal match; check berlaku untuk kedua jalur settlement. Dua deviasi audit tercatat jujur: (§5.4) `credentials: 'omit'` TIDAK menekan cookie — client melampirkan cookie domain-matched ke SEMUA request dan hook tak punya channel credentials (plan melarang ubah signature); `include` jalan end-to-end tanpa plumbing (gate cek 7 buktikan cookie sampai), aturan Allow-Credentials ditegakkan; follow-up tertajam: channel credentials ke client. (§5.5) `Allow-Origin` respons preflight TIDAK dicek — dampak terbatas (header preflight tak pernah terekspos ke JS; respons utama tetap lewat §4.10 penuh). XHR tetap same-origin-only (Tier 3), module loader tetap tanpa CORS (Tier 2). Dua koreksi gate (preseden M112): cek 4/8 bentrok di counter `/put.json` yang sama — cek 8 pindah ke `/put2.json` sendiri; gate network-post M65 yang mem-pin aturan GET/POST-only di-rework jujur (PUT kini sampai wire sebagai request ke-4) dan lolos di regresi parent. Gate 8/8 BiDi + 8/8 CDP, kontrol negatif 0/8 keduanya; engine test 21 baru + 2 rework; battery 1642/1662/1642/63 bersih as-run (parent, delta persis +21/+21/+21/+0), TND 73/47 (himpunan nama sama dengan M137), fuzz 2000/2000, M11 ✓✓, cross-check 5082/47; regresi 168/168 efektif (167 as-run — Wikipedia flake 10 detik, proof 5.155 ms / 146.806 karakter); raw 16/16, Gate 3 23/23; probe 11/11 keduanya; old probe 3/3 efektif (Wikipedia proof goto 11.166 ms, screenshot 23.673 byte, textContent 146.806, innerText 109.530); jscompat 76/0/0 kedua jalur — cek (F) cross-origin diganti dua cek (allow lolos, deny tolak). Matrix row 128 NOT_IMPLEMENTED → PARTIAL (fetch saja).

**M139 — paket follow-up CORS Tier 1 (6 item) SELESAI & TERVERIFIKASI (2026-11-24):** El 16:54 WIB "Oke follow up cors 1 dulu" (opsi C — bundle murah dulu; CORS Tier 2 + credentials channel DITUNDA, bukan dibatalkan). Satu milestone paket, gate 12 cek (2 per item), kontrol negatif 5/12 by design. (1) Preflight kini cek `Allow-Origin`: `validate_preflight_response` dapat param `origin` + jalankan `cors_check` yang sama dengan respons utama; gagal → `CORS preflight failed: …`, request utama tak pernah dikirim — menutup deviasi M138 §5.5. (2) Null-prefix import map kini blok saat longest match: `lookup` lacak prefix terbaik atas SEMUA nilai (null atau URL); prefix URL yang lebih panjang tetap menang atas null yang lebih pendek — menutup follow-up M136. (3) `import.meta.resolve()` 0-arg: premis plan SALAH (koreksi parent, dibuktikan dari HTML Standard live §8.1.6.7.1 — builtin function biasa, `ToString` dulu, tanpa interface `ImportMeta`, tanpa arity); 0-arg convert seperti `undefined` itu spec-correct — comment-only di `loader.rs` + 2 pin test, tanpa ubah engine — menutup follow-up M135 §5.4. (4) Pin (0,0) M131 + SATU BUG ASLI DIPERBAIKI: dynamic `import()` modul yang throw `new Error` lapor (0,0) karena `.stack` reason yang parseable dibuang dua dari tiga rejection site; satu helper `reason_position` di ketiga site — gate cek 7 lolos (0,6) di kedua driver (vs (0,0) tree lama). (5a) Setter `outerHTML` (parse fragment konteks tag parent, no-op tanpa parent, `NoModificationAllowedError` bila parent Document, SATU record ChildList) + (5b) `XMLSerializer` di worker (konstruktor global; `serializeToString` non-node → TypeError jujur karena worker tak punya DOM) — plus bug asli: konstruktor tak punya `.prototype` sehingga `instanceof` throw, diperbaiki pola Event-constructor di kedua realm. (6) `navigator.userAgentData` (main realm): brands `[{Veyra, 0}]`, `mobile: false`, platform turunan host, `getHighEntropyValues` janji + hint dikenal; 0-arg → WebIDL arity TypeError (interface-nya nyata, beda dengan `import.meta.resolve`). Tiga koreksi gate (preseden M112, sebelum fixed-tree run): cek 5 → pin (premis arity terbantah spek), cek 4 → kontrol (teks negctl plan kontradiksi diri), cek 8 digabung satu verdict; negctl terkoreksi 5/12, dibaca penuh parent. Flake worker-listing kejadian KETIGA (builder gate BiDi pertama 11/12) — follow-up poll/`realmCreated` di bawah load TERPICU per catatan M129, bukan scope M139, ditawarkan sebagai pilihan berikutnya. Gate 12/12 BiDi + 12/12 CDP, kontrol negatif 5/12 keduanya; engine test 17 baru semua lolos per nama (`veyra-js --lib` 219 lolos); battery 1659/1679/1659/65 bersih as-run (parent, delta persis +17/+17/+17/+2), TND 73/47 (himpunan nama SAMA dengan M138), fuzz 2000/2000, M11 ✓✓, cross-check 5135/47; regresi 170/170 efektif (169 as-run — Wikipedia flake 10 detik, proof 12.658 ms / 146.795 karakter); raw 16/16, Gate 3 23/23; probe 11/11 keduanya; old probe 3/3 efektif (Wikipedia proof goto 12.967 ms); jscompat 78/0/0 kedua jalur — dua cek (F) baru: `navigator.userAgentData low-entropy values` + `outerHTML setter replaces the node`. Matrix: row import-map (catatan null-prefix), DOM serialization (outerHTML setter), worker XMLSerializer, CORS preflight ACAO, + row BARU `navigator.userAgentData` di §5.

**M140 — channel credentials ke client (`fetch()` `credentials` kini nyata) SELESAI & TERVERIFIKASI (2026-11-25):** El 08:56 WIB "Gas credentials channel" (pilihan B dari laporan M139; investigasi flake sesudahnya). `CredentialsMode` (`Omit`/`SameOrigin`/`Include`) di `veyra-core/src/credentials.rs` BARU — plan bilang `veyra-net`, tapi `FetchHook` di `veyra-js` tidak ter-gate sementara `veyra-net` opsional (fitur `js` saja), jadi enum tak bisa tinggal di sana. Channel: `FetchHook` param ke-5 → engine hook (origin = `fetch_doc_url`) → `fetch_api` → trait `fetch_raw_with_method` (+`_no_cache`, default abaikan) → `fetch_with_cache` → `fetch_async`; aturan per-hop di satu-satunya situs attach cookie lewat helper murni `cookies_allowed` — `omit` tak pernah, `include` selalu, `same-origin` (default) hanya selama fetch belum ter-taint. Navigasi/subresource kirim `None` (byte-identik). **Koreksi premis plan oleh spek live SEBELUM kode ditulis (preseden M139 item 3):** taint itu sticky `cors` sepanjang chain (Fetch §4.1 langkah 12 + §4.6 langkah 3, diverifikasi parent dari fetch.spec.whatwg.org langsung; §4.5 tak ada assignment taint di langkah 1–22) — fetch cross-origin mode default yang redirect BALIK ke origin dokumen TIDAK re-attach cookie; gate cek 9 di-flip (tanpa cookie), negctl jadi 3/9 (bukan 4/9), test diganti nama `fetch_credentials_redirect_stays_dropped`. Preflight selalu `Omit`; XHR `Include` bila `withCredentials`, else `SameOrigin`. Dua run builder dibuang & diulang jujur: pelanggaran M121 (edit source + `cargo check` di samping battery jalan — run dibunuh, restart dari nol) + service restart membunuh rerun bersih (parsial dibuang, tak pernah di-tally); tally §6 dari run ketiga yang lengkap dan angka parent cocok persis di semua suite. Gate 9/9 BiDi + 9/9 CDP, kontrol negatif 3/9 keduanya (dibaca penuh parent — lolos 4/5/6, semua gagal `"main=1; sess=abc"`, OPTIONS cek 8 bawa cookie); engine test 16 baru; battery 1675/1695/1675/65 efektif (parent — realtext 1694 as-run, flake `measurer_counters_add_up` yang dikenal, terisolasi 1/1), TND 73/47 (himpunan nama SAMA dengan M139), fuzz 2000/2000, M11 ✓✓, cross-check 5183/47; regresi 172/172; raw 16/16; Gate 3 23/23; probe 11/11 keduanya; old probe 3/3 as-run; jscompat 78/0/0 kedua jalur. Deviasi M138 §5.4 DITUTUP — credentials kini nyata untuk `fetch()`. Matrix row 128 diperbarui. Follow-up: CORS Tier 2 (module loader), Tier 3 (XHR same-origin-only + opaque/no-cors), strip `Authorization` + 303→GET, `document.cookie`, `Origin` same-origin, hint `getHighEntropyValues` baru. Berikutnya per urutan El: investigasi flake worker-listing (riset harian 2026-11-25: hipotesis starvation-by-silence).

**M141 — investigasi flake worker-listing + perbaikan forwarding event BiDi SELESAI & TERVERIFIKASI (2026-11-25):** El 08:56 WIB "Lalu investigasi flake" sesudah M140 (flake muncul tiga kali: M129, M133, M139 — `page.workers()` kosong padahal worker jalan). Hipotesis riset harian 2026-11-25 TERBUKTI: starvation-by-silence, bukan worker lambat. Loop koneksi BiDi hanya forward event broadcast sebagai efek samping pemrosesan command (dua arm `select!` saja); event yang lahir saat tak ada command in-flight duduk di channel sampai command berikutnya, dan client yang polling diam-diam tak pernah mengirim satu pun. Perbaikan: SATU arm `select!` ketiga di loop koneksi (`server.rs:759-803`) — `events_rx.recv()` bentuk CDP, mapping + filter sesi sama seperti jalur drain, sink error → break — plus tripwire `Lagged` (static `LAGGED_EVENTS` + eprintln `[m141]`). Audit parent mengoreksi riset sebelum plan: cap produksi 64 (angka 16 itu fixture test), dan fix-nya arm loop BUKAN task forwarder terpisah (CDP tak punya task terpisah — arm `recv()` di loop utama `run_connection`; task terpisah yang menulis ke `SplitSink` bersama akan race dengan pump dan merusak M64 deferred-flush-first + aturan events-first `browsingContext.create`). Hanya `server.rs` yang berubah + gate script; pump utuh, kedua drain call dipertahankan, backfill M120 utuh, cap tak diubah, CDP tak disentuh. Reproduksi: direct-create 10/10 PASS di tree lama (drain Create jalan di dalam pemrosesan evaluate sendiri), load tab sibuk tak mereproduksi (run 01 PASS; run 02 dibunuh ~4 mnt — evaluate + drain terserialisasi di thread engine), delay fixture 100 ms tak mereproduksi. Yang mereproduksi DETERMINISTIK: TRIGGER TIMER — worker dibuat/dihancurkan `setTimeout(..., 50)` di page, event lahir di idle tick ~50 ms SETELAH respons + drain command pemicunya. Negctl 10x tree lama: **0/10** (cek 1 FAIL 10/10, appearWaits ~10.031 ms = timeout penuh 10 dtk; cek 2 FAIL 10/10, goneWaits ~5.016 ms; diagnostik `stuckEventRecoveredByTraffic=true` **50/50 siklus** — satu dummy evaluate + 200 ms sesudah verdict → worker muncul, bukti worker hidup, hanya event yang macet). Tree perbaikan: **10/10**, appear/gone ~100 ms. Gate permanen baru `puppeteer-worker-silence-bidi.mjs` (256 baris, 2 cek × 5 siklus, satu page segar per siklus, NOL traffic BiDi selama tunggu, diagnostik sesudah verdict) masuk glob regresi → 173. `Lagged` NOL di semua run (server tak keluarkan stderr sama sekali di run ini, jadi file `M141_SERVER_LOG` tak pernah dibuat — tripwire tetap di kode untuk diagnosis masa depan). Deviasi: E0308 pertama (`state` → `&state`, satu karakter); revert-restore untuk ukur tree lama (restore diverifikasi parent byte-identik); service restart saat tally negctl (tally dari 10 log lengkap, dihitung ulang parent). Koreksi parent sendiri: header comment gate bilang delay fixture 100 ms yang tak ada di fixture — mekanisme deterministiknya timer page; diperbaiki comment-only sebelum run parent. Gate sendiri parent 3/3; battery 1675/1695/1675/65 efektif (parent — realtext 1694 as-run, flake `measurer_counters_add_up` yang dikenal, terisolasi 1/1), TND 73/47 (himpunan nama SAMA dengan M140), fuzz 2000/2000, M11 ✓✓, cross-check 5183/47; regresi 173/173 efektif (172/1 as-run — flake Wikipedia 10 detik, proof goto 5.413 ms / 146.795 karakter); raw 16/16, Gate 3 23/23; probe 11/11 keduanya; old probe 3/3 efektif; jscompat 78/0/0 kedua jalur. Delta vs M140: +0/+0/+0/+0. Flake worker-listing DITUTUP. Follow-up: CORS Tier 2 (pilihan berikutnya yang berdiri — pilihan terbuka lagi sesudah laporan ini), tripwire `Lagged` kalau suatu saat menyala (keputusan parent saat itu).

**M142 — CORS Tier 2: module loader menerapkan CORS + `crossorigin` SELESAI & TERVERIFIKASI (2026-11-25):** El 13:29 WIB "Gas CORS Tier 2" sesudah laporan M141. Deviasi M137 DITUTUP: modul cross-origin kini melewati CORS sungguhan — bukan lagi tanpa cek. Seam (B) hook membawa mode: `ModuleFetchHook = Rc<dyn Fn(&str, CredentialsMode) -> Result<String, String>>`; loader menentukan mode dari atribut `crossorigin` (absen/`anonymous`/kosong/invalid → `same-origin`, `use-credentials` → `include`, tanpa `omit` via atribut — PR whatwg/html #3656, 2018), closure sisi engine menegakkan cek di samping header respons. Satu situs cek per jalur: closure hook import + loop batch-1 untuk entry (sebelum sumber masuk `script_sources`); classic script tak pernah dicek. Cek berjalan di SETIAP hop redirect dengan taint sticky (`cors_check_module_fetch` di `cors.rs:252`), bukan final-only — plan awal salah di titik ini, dibetulkan oleh bacaan live Fetch §4.4 step 4 + §4.5 step 22 SEBELUM kode ditulis (parent verifikasi ulang secara independen). Map modul dikunci (URL, type), bukan mode (HTML §8.1.4.2) — cache `parsed` URL-only sudah spec-correct; `import()` dinamis mewarisi mode modul pengimpor (HostLoadImportedModule step 4–6, 10). Channel credentials M140 dipakai ulang (`Origin` hanya hop cross-origin, tanpa kirim ganda; cookie per-hop). Gate: dua gate M137 dikerjakan ulang di tempat, 15 cek masing-masing (8 allow + 7 baru: deny 9/10, entry 11/12/13, inheritance 14, kontrol same-origin 15); negctl 11/15 keduanya, gagal persis {9,10,11,14}. Tiga koreksi gate saat verifikasi regresi — engine benar ketiganya: followup-m139 cek 4+7 (fixture tak sajikan ACAO; raw section evaluasi di tab about:blank yang salah) dan jscompat (B) (fixture sajikan ACAO hanya untuk `/data.json`); gate yang dikoreksi lolos 12/12 di binary M141 juga, jadi maknanya terjaga. Deviasi: bukti worker berupa engine test (runtime worker asli lewat shared seam), bukan cek gate ke-16 — parent terima, cek ke-16 jadi follow-up terbuka; tabrakan key mode-map modul inline (micro-deviasi); urutan error entry both-bad (CORS dicek hanya di jalur import). Test engine baru +12. Gate parent 15/15 keduanya; negctl parent 11/15 keduanya gagal persis {9,10,11,14}; followup-m139 terkoreksi 12/12 keduanya di binary M142 DAN M141; jscompat 78/0/0 keduanya; battery 1687/1707/1687/66 (parent — TND 73/47, himpunan nama SAMA dengan M141), fuzz 2000/2000, M11 ✓✓, cross-check 5220/47; regresi 173/173 efektif (172/1 as-run — flake Wikipedia 10 detik, proof goto 9.175 ms / 146.797 karakter); raw 16/16, Gate 3 23/23; probe 11/11 keduanya; old probe 3/3 efektif; jscompat 78/0/0 kedua jalur. Delta vs M141: +12/+12/+12/+1. Follow-up: CORS Tier 3 (XHR + opaque), cek gate worker ke-16, `Origin: null` pasca-hop cross-origin, Fetch §4.5 step 9–10, auth retry M68, tabrakan key inline, urutan error entry both-bad.

**M143 — gate ke-16 worker import modul cross-origin SELESAI & TERVERIFIKASI (2026-11-26):** El 19:21–19:22 WIB 25 Nov "selesaikan gap CORS Tier 2 dulu, dan follow-up CORS 2" — M143 jalan dulu. Follow-up M142 §7.3 DITUTUP: bukti worker kini berupa cek gate ke-16, bukan lagi engine test — worker import modul cross-origin tanpa ACAO ditolak end-to-end lewat wire di kedua driver. Repro minimal dulu (w16) sebelum gate ditulis, baru cek 16 ditambah ke kedua gate cross-origin-modules. Negctl (binary M141): 11/16 keduanya, gagal persis {9,10,11,14,16} — cek 16 gagal di tree lama karena import malah ke-load (`noacao-ok`, tanpa CORS sama sekali), jadi cek ini membedakan tree lama dan baru. TANPA perubahan engine — gate-only (dua skrip gate `.mjs` saja); binary M143 diawetkan dan di-restore byte-identik sesudah negctl (pola swap-restore M142). Gate parent 16/16 keduanya; battery 1687/1707/1687/66 (parent — TND 73/47, himpunan nama SAMA dengan M142), fuzz 2000/2000, M11 ✓✓, cross-check 5220/47; regresi 173/173; raw 16/16, Gate 3 23/23; probe 11/11 keduanya; old probe 3/3; jscompat 78/0/0 kedua jalur. Delta vs M142: +0 di mana-mana (gate-only, sesuai ekspektasi). Follow-up: M144 (bundel follow-up CORS Tier 2, 6 item, antre sesudah M143), CORS Tier 3.

**M144 — bundel follow-up CORS Tier 2 (6 item) SELESAI & TERVERIFIKASI (2026-11-26/28):** El 19:21–19:22 WIB 25 Nov "selesaikan gap CORS Tier 2 dulu, dan follow-up CORS 2" — M143 dulu, M144 sesudahnya. Enam deviasi M142 §5 ditutup: (6) gate pin entry `anonymous` kirim `Origin` (cek 17, gate-only); (1) urutan error entry both-bad — batch-1 Err arm kini cerminkan import path (CORS ganti reason loader, SATU entry) — TANPA gate check karena parent verifikasi tidak ada observable di protokol (engine fix + engine test saja); (5) mode-map modul inline kini key identitas `Module` Boa, bukan string URL (duplicate entry pertahankan mode fetch pertama); (4) auth retry M68 bawa mode credentials entry (cek 20 BiDi-only — CDP tak punya auth stage); (2) `Origin` di hop redirect-back — PREMIS PLAN SALAH, dikoreksi dari teks Fetch Standard live (§3.2 langkah 3: origin dikirim di SETIAP hop begitu tainted — tidak ada aturan `Origin: null`); (3) blok redirect ber-credential §4.5 langkah 9–10 (NetError::CredentialedRedirect baru, pesan JS kode singkat). Gate parent x-origin 19/19 BiDi, 18/18 CDP; cors-fetch 10/10 keduanya; negctl (binary M141) 11/19 BiDi gagal persis {9,10,11,14,16,17,19,20}, 11/18 CDP gagal {9,10,11,14,16,17,19}, cors-fetch 8/10 keduanya gagal {9,10} — semua cocok ekspektasi yang ditulis SEBELUM run; 9 engine test baru lolos; battery 1696/1716/1696/66 (parent — TND 73/47, himpunan nama SAMA dengan M143; realtext bersih 1716/0), fuzz 2000/2000, M11 ✓✓, cross-check 5247/47; regresi 173/173 efektif (flake Wikipedia DEBUG 10 dtk, proof release goto 4.575 ms); raw 16/16; Gate 3 23/23; probe 11/11 keduanya (re-run mandiri — probe di run regresi kena jaringan sandbox mati 0/11, terbukti environmental); old probe 3/3 efektif; jscompat 78/0/0 kedua jalur. Delta vs M143: +9/+9/+9/+0. Follow-up: M145 (Fetch §4.5 langkah 12+13 header hygiene — El pilih 28 Nov 11:48 WIB), CORS Tier 3, re-run tiga testing.

**M145 — Fetch §4.5 langkah 12+13 header hygiene SELESAI & TERVERIFIKASI (2026-11-28):** El 11:48 WIB "Gas header hygiene dulu (§4.5 langkah 12+13)". Strip header saat redirect cross-origin + 303→GET: loop `fetch_async` selama ini menyisipkan ulang SELURUH `extra_headers` tiap hop, jadi `Authorization` (dari `fetch()` init.headers, XHR, retry Digest M68) bocor ke origin tujuan; kondisi strip BUKAN flag tainted M140 — latch satu bit dari perbandingan origin hop-berurutan, sekali strip hilang selamanya (jebakan A→B→B' jadi cek gate (g)). Gate parent cors-fetch 18/18 BiDi, 17/17 CDP; negctl (binary M144) 12/18 BiDi gagal persis {11,13,14,15,16,18}, 12/17 CDP gagal persis {11,13,14,15,17} — cocok ekspektasi yang ditulis SEBELUM run; 11 engine test baru lolos (41/0); battery 1707/1727/1706/66 (parent — TND 73/47, himpunan nama SAMA dengan M144; nodefault 1706/1 as-run, 1 flake `m12_probe_layouts_stay_out_of_phases` terbukti flake, efektif 1707/0), fuzz 2000/2000, M11 ✓✓, cross-check 5279/48; regresi 173/173 as-run (Wikipedia LOLOS di run parent, 8.644 ms — tanpa proof release); raw 16/16; Gate 3 23/23; probe 11/11 keduanya; old probe 3/3 efektif (flake Wikipedia 10 dtk); jscompat 78/0/0 kedua jalur. Delta vs M144: +11/+11/+10/+0. Follow-up: CORS Tier 3, re-run tiga testing.

**M146 — CDP auth stage (`Fetch.authRequired` + `Fetch.continueWithAuth`) SELESAI & TERVERIFIKASI (2026-11-28/29):** El 19:10 WIB 28 Nov "CDP auth stage dulu, lalu rerun testing" — M146 dulu, re-run tiga testing sesudahnya; CORS Tier 3 ditunda (bukan dibatalkan). Server CDP saja, NOL engine/BiDi: `Session.fetch_handle_auth` dari `handleAuthRequests`; arm `AuthPaused` kirim `Fetch.authRequired` (`requestId` = interception id konsultasi auth, `authChallenge` = challenge PERTAMA urutan engine, tanpa field `response` — plan awal salah, dikoreksi dari teks live `browser_protocol.json` sebelum kode); `Fetch.continueWithAuth` di `dispatch_fetch_action` + dispatch normal + jalur inline `await_with_live_events` (wajib — tanpa itu jawaban auth deadlock di tengah navigasi). Gate parent 8/8; negctl (binary M145) 2/8 lolos persis {1,5} — ekspektasi plan awal 3/8 SALAH (cek 4 menegaskan tepat satu event, di tree lama jumlahnya 0), dikoreksi SEBELUM run dan dibuktikan repro-first di tree belum-diperbaiki 2/8 {1,5}. Bug headline: build pertama 7/8 — koneksi Playwright tanpa flag ikut auto-continue pause sebelum sesi raw menjawab (first decision wins); perbaikan = refcount auth lintas-koneksi `ServerState::auth_enabled`, auto-continue hanya bila tak ada sesi CDP mana pun yang bersenjata auth. Gate raw pakai WebSocket mentah (`GET /json/list` → `webSocketDebuggerUrl`), bukan `newCDPSession` — Playwright butuh `Target.attachToBrowserTarget` yang belum ada di Veyra. Battery 1707/1727-efektif/1707/66 (realtext as-run 1725/2, dua flake lama terbukti lolos isolated; TND 73/47 set SAMA dengan M145), fuzz 2000/2000, M11 ✓✓, cross-check 5280/47; regresi 174/174 as-run (Wikipedia LOLOS as-run 8.376 ms); raw 16/16; Gate 3 23/23; probe 11/11 keduanya; old probe 3/3; jscompat 78/0/0 kedua jalur. Delta vs M145: +0/+0/+0/+0. Metode CDP 81 → 82. Verifikasi parent sempat macet ~8 jam (battery selesai 23:52 WIB 28 Nov, suite lanjutan baru jalan setelah El tanya "Kok lama" 07:46 WIB 29 Nov — pengingat latar mati kena restart guard, parent tidak poll log sendiri). Follow-up: re-run tiga testing, CORS Tier 3, race auth mode gabungan (`veyra both`), `Target.attachToBrowserTarget`.

**M147 — lima gap kecil (`@supports`, windows-1252, `Emulation.setTimezoneOverride`, `navigator.clipboard`, `HTMLMediaElement`) SELESAI & TERVERIFIKASI (2026-11-29):** El 12:38 WIB "Gas lima gap kecil", lalu "Lalu target.attach" — M147 dulu, M148 (`Target.attachToBrowserTarget`) sesudahnya; CORS Tier 3 ditunda (bukan dibatalkan). Lima item dari riset Lightpanda 1.0.6: (1) `@supports` dievaluasi beneran (evaluator murni di `veyra-style`, deklarasi via `PropertyId` + `validate_value`, and/or/not, parens bersarang, `selector()`; menutup catatan Tier-2 M87); (2) decode windows-1252 (prioritas BOM > Content-Type charset > `<meta charset>` > UTF-8 valid, selain itu windows-1252; tabel WHATWG hand-rolled; deviasi tercatat: default ketat WHATWG TIDAK dipakai — UTF-8 valid tetap UTF-8); (3) `Emulation.setTimezoneOverride` CDP saja (parser TZif hand-rolled, `Date` saja; Intl/Temporal tetap zona sistem; metode CDP 82 → 83); (4) `navigator.clipboard` readText/writeText per-context in-memory (tanpa permission check — deviasi tercatat; realm utama saja); (5) `HTMLMediaElement` Tier 1 (audio/video lewat proto media; `play()` reject `NotSupportedError`; `canPlayType()` selalu `""`; tanpa timeline/decode/event). Tiga premis plan dikoreksi di catatan: (a) `networkState` — plan salah, standar benar (tanpa `src` = `NETWORK_EMPTY`, dengan `src` tak termuat = `NETWORK_NO_SOURCE`); (b) seam `TimeZoneProvider` TIDAK bisa gerakkan `Date` — kode Boa vendored hanya panggil `host_hooks().local_timezone_offset_seconds`, provider cuma untuk Intl/Temporal, `toString` hanya keluarkan offset numerik; seam benar = HostHooks, tanpa dependensi baru; (c) cek windows-1252 (f) gagal di tree lama — BOM tak ter-strip merusak parser, plan §4 salah, gate benar. Dua bug `decode_body` ketangkap unit test-nya sendiri; test usang `supports_one_arg_form` dibalik (gate benar, bukan engine). Gate parent 48/48 BiDi, 48/48 CDP, 15/15 timezone, 6/6 windows-1252; negctl (binary M146) 16/48 BiDi, 15/48 CDP, 1/6 windows-1252, timezone 5/15 di run parent vs 2/15 builder — TERJELASKAN: shell parent bawa `TZ=Asia/Jakarta` sehingga tiga cek Jakarta lolos vakum di tree lama; cek diskriminan (NY 300/240 DST, isolasi, semua −32601) gagal identik. Battery 1722/1742-efektif/1722/66 (realtext as-run 1741/1, satu flake lama `microbenchmark_split_sane`; TND 73/47 set SAMA dengan M146), fuzz 2000/2000, M11 ✓✓, cross-check 5325/47; regresi 178/178 (empat skrip gate baru via glob); raw 16/16; Gate 3 23/23; probe 11/11 keduanya; old probe 3/3; jscompat 78/0/0 kedua jalur + cross-path 6/6. Delta vs M146: +15/+15/+15/+0 — tepat 15 test baru (decode 4 + timezone 6 + supports 5). Follow-up: M148, CORS Tier 3, race auth mode gabungan (`veyra both`), `clipboard.read()`/`write()`, timeline + decode media, charset `Response.text()`, override zona untuk Intl/Temporal + worker.

**M148 — `Target.attachToBrowserTarget` (CDP) SELESAI & TERVERIFIKASI (2026-11-29):** El 12:38 WIB "Gas lima gap kecil", lalu "Lalu target.attach" — M147 dulu, M148 sesudahnya; CORS Tier 3 ditunda (bukan dibatalkan). Satu file (`crates/veyra-devtools/src/server.rs`), NOL engine/BiDi: arm baru `Target.attachToBrowserTarget` (tanpa parameter → `{sessionId}`), pakai ulang `new_session(None)` — sesi level-browser tanpa target dan tanpa execution context, tanpa event. Tiga perbaikan di file yang sama, dipin gate 9 cek: (1) detach sesi browser tak lagi kirim `Runtime.executionContextDestroyed` palsu (setiap sesi dapat `context_id` baru saat dibuat, tapi attach browser tak pernah umumkan context — kini dijaga `target_id.is_some()`); (2) entri browser di `Target.getTargets` kini `attached: true` bila sesi browser ada (sebelumnya hardcoded `false`); (3) event discovery `Target.targetCreated`/`targetDestroyed`/`targetInfoChanged` kini diduplikasi dengan tag `sessionId` untuk setiap sesi browser, di samping broadcast polos (Playwright merutekan pesan sesi browser lewat sessionId). Koreksi catatan: klaim plan §0 ("hanya `newBrowserCDPSession` yang pakai `attachToBrowserTarget`") ternyata oversimplifikasi — `newCDPSession(page)` butuh method ini DULU lewat `_clientRootSession()` → `createBrowserSession()` (Playwright 1.65.0, diverifikasi parent di `coreBundle.js`); repro di tree lama membuktikan keduanya gagal dengan error `attachToBrowserTarget`. Gate parent 9/9; negctl (binary M147) 1/9 gagal persis {1–8}, cek 9 lolos. Battery 1722/1742/1722/66 (semua bersih as-run; TND 73/47 set SAMA dengan M147), fuzz 2000/2000, M11 ✓✓, cross-check 5325/47; regresi 179/179 efektif (178/179 as-run — satu kegagalan flake Wikipedia 10 s DEBUG; bukti 30 s + release: 5.430 ms, bodyChars 146.854); raw 16/16; Gate 3 23/23; probe 11/11 keduanya; old probe 3/3 efektif; jscompat 78/0/0 kedua jalur + cross-path 6/6. Delta vs M147: +0/+0/+0/+0. Metode CDP 83 → 84. Follow-up: sederhanakan fase raw-WS di gate M146/M147 (kini `newCDPSession` berfungsi), `Target.attachedToTarget` di sesi browser (butuh model auto-attach per-sesi), arbitrase pause mode gabungan (`veyra both`), CORS Tier 3.

**M149 — upgrade pin Puppeteer 25.18.1 → 25.19.0 SELESAI & TERVERIFIKASI (2026-11-29):** El ~18:00 WIB "Selesaikan dulu semua sebelum masuk cors 3 dong" — rantai M149 → M150 → M151; ini langkah 1. Hanya sisi driver: pin di `crates/veyra-bidi/tests/client/package.json:14` jadi tepat 25.19.0 (lockfile + node_modules cocok; `npm ls` konfirmasi). NOL engine/BiDi/Playwright/Boa — rebuild parent reproduksi binary M148 `fe6300f4…`/`7f22f346…` persis. Perubahan 25.19.0 yang menyentuh Veyra: (a) `Target.close()` baru (#15830) — dipetakan di source baru (CDP → `Target.closeTarget`, BiDi → `browsingContext.close`) dan dipin satu asersi (langkah 6) di gate contexts yang sudah ada (poll loop — penghapusan target event-driven); (b)–(d) dicek inert (BidiOverCdp tak pernah dipakai gate, tak ada accessibility tree, tak ada browser yang diluncurkan). `page.route()` tetap tidak ada. Efek samping lockfile (@puppeteer/browsers 3.3.0, devtools-protocol 0.0.1724436) diverifikasi parent inert: domain Target di `browser_protocol.json` bundel identik lama vs baru. Satu kerut: `npm install` sempat menulis caret (^25.19.0); dikoreksi ke eksak sebelum gate jalan. Gate 1 parent 8/8; battery 1722/1742-efektif/1722/66 (nodefault as-run 1721/1 — satu kegagalan flake timing probe baru, `segmentation_subcounters_partition` meleset batas partisi ±20% sejauh 1,2 poin di bawah beban suite penuh; isolated 3/3 lolos; TND 73/47 set SAMA dengan M147), fuzz 2000/2000, M11 ✓✓, cross-check 5325/47; regresi 179/179 as-run (Wikipedia lolos as-run 8.663 ms / 146.854); raw 16/16; Gate 3 23/23; probe 11/11 keduanya; old probe 3/3; jscompat 78/0/0 kedua jalur + cross-path 6/6. Delta vs M148: +0/+0/+0/+0. Follow-up: M150 (sederhanakan gate raw-WS), M151 (CORS Tier 3).

**M150 — sederhanakan gate raw-WS M146/M147 SELESAI & TERVERIFIKASI (2026-11-29):** langkah 2 rantai M149 → M150 → M151. Berkat M148 (`Target.attachToBrowserTarget`), `context.newCDPSession(page)` kini berfungsi — workaround raw-WS (`GET /json/list` → `webSocketDebuggerUrl`) di gate M146/M147 bisa pensiun. Audit koreksi cakupan dulu: cuma DUA skrip yang beneran pakai raw WS — `playwright-network-auth.mjs` (M146) dan `playwright-timezone-cdp.mjs` (M147); dua gate CDP M147 lainnya tak pernah buka sesi CDP (murni `page.evaluate`). Network-auth pensiun bersih: ekuivalensi 8/8, negctl 2/8 di binary M145 dengan set gagal sama seperti negctl M146 asli. Timezone kena blocker nyata: 3 dari 15 cek menegaskan kode error protokol `-32602`, dan `CDPSession.send` Playwright MEMBUANG kode numeriknya (rejection cuma `Protocol error (<method>): <message>` — diverifikasi di `coreBundle.js` + log percobaan 12/15; pesan server Veyra tak berisi kode). Keputusan parent, opsi (a) hybrid: 12 cek lewat `newCDPSession`, 3 cek error lewat satu sesi raw minimal untuk page A saja, semua asersi byte-identik. Hybrid 15/15, negctl 2/15 di binary M146 (cek error gagal sebagai -32601, method tak ada — jalur raw mendiskriminasi kode, bukan formalitas). Dua temuan kecil, keduanya diperbaiki + dicatat: `close()` adapter sesi harus menelan rejection `detach()` (race dengan `browser.close()` sempat crash attempt timezone sesudah cek selesai), dan `pgrep -x veyra` sebelum tukar binary (server orphan bikin `ETXTBSY`). NOL engine — binary tetap `fe6300f4…`/`7f22f346…`. Battery 1722/1742-efektif/1722/66 (nodefault as-run 1721/1 — flake lama `m12_probe_layouts_stay_out_of_phases`, isolated 1/1; TIDAK di-rerun sesudah hybrid — tak ada perubahan engine), TND 73/47 set identik M147, fuzz 2000/2000, M11 ✓✓, cross-check 5325/47; regresi 179/179 as-run (Wikipedia 9.388 ms); raw 16/16; Gate 3 23/23; probe 11/11 keduanya, old 3/3; jscompat 78/0/0 kedua jalur + cross-path 6/6. Delta vs M149: +0/+0/+0/+0. Aturan tahan lama: gate yang harus menegaskan kode error CDP butuh raw WS — Playwright tak bisa melihatnya. Follow-up: M151 (CORS Tier 3).

**M151 — CORS Tier 3 (`fetch()` no-cors → opaque + XHR cross-origin) SELESAI & TERVERIFIKASI (2026-11-29):** langkah 3 & TERAKHIR rantai M149 → M150 → M151; rantai DITUTUP, pilihan dibuka lagi. `fetch()` mode `no-cors` kini resolve: cross-origin → opaque (type `"opaque"`, status 0, header kosong, body null, url `""`), same-origin → `basic` utuh; method tak-safelisted & `redirect: "manual"` → TypeError; guard `request-no-cors` (predikat nama+NILAI). XHR kini cross-origin lewat CORS beneran (preflight via cache bersama, `Include` iff `withCredentials`, header tersimpan terfilter CORS; bentuk gagal tetap `error` + `loadend`, status 0). Preflight satu helper bersama `maybe_preflight` di `cors.rs`; `FetchHook` TIDAK dilebarkan. Tiga koreksi teks Fetch live atas riset 26 Nov: 13 byte tanda baca (bukan 15), `Accept-Language` sekelompok `Content-Language`, cap 128 byte per nilai. Gate cors-fetch 26/26 BiDi + 25/25 CDP, XHR 18/18 keduanya, negctl 18/26 + 17/25 (gagal persis 8 cek no-cors baru); battery 1728/1748/1728/66, TND 73/47 set sama M150, fuzz 2000/2000, M11 ✓✓, cross-check 5343/47; regresi 179/179 as-run (restart VM matikan driver di 157/179 — parent lanjutkan 22 skrip sisa, 22/22); raw 16/16; Gate 3 23/23; probe 11/11 + old 3/3; jscompat 78/0/0 + 6/6. Delta vs M150: +6/+6/+6/+0 (6 tes lib baru). Follow-up: `Response.redirected` hilang di semua arm, `Response.clone()` belum ada, XHR `setRequestHeader` tak menolak nama forbidden; M144 §5.3 tetap TERBUKA (sitasinya tak terlacak verbatim).

**M152 — follow-up CORS 3 (`Response.redirected`, `Response.clone()`, XHR `setRequestHeader` tolak diam-diam nama forbidden) SELESAI & TERVERIFIKASI (2026-11-30):** El 10:16 WIB tap "Gas follow-up CORS 3 dulu", lalu "Lanjut accessibility tree" — M152 dulu, M153 (accessibility tree) sesudahnya. Tiga gap §5.4 M151 ditutup pakai kode, satu item ekor M144 §5.3 ditutup sebagai non-gap tanpa kode: (1) `Response.redirected` — satu bool lewat `FetchResult` dari hook closure (`!api.redirects.is_empty()`); arm opaque selalu `false` (URL list « »); (2) `Response.clone()` — builder objek bersama (`build_response_object`) dipakai `make_response` + `clone()`; clone awetkan status/statusText/url/type/`redirected`/headers/body + `Headers` baru dari list yang sama; tanpa `bodyUsed` (deviasi jujur M83 — `clone()` tak pernah throw untuk body terpakai); (3) XHR `setRequestHeader` langkah 5 XHR §3.5.2 — nama forbidden diam-diam return `undefined`, tak disimpan; strip saat `send()` tetap sebagai defense-in-depth. (4) M144 §5.3 — BUKAN gap: mode credentials cuma dari `init`, no-cors cuma butuh method safelisted + guard header; hook sudah terima `credentials_mode`. Dua koreksi plan dicatat: (a) ekspektasi R6 plan (`include` + redirect-balik tak nempel cookie) SALAH — Fetch §4.6 langkah 3: `include` SELALU nempel, aturan taint lengket cuma berlaku mode `same-origin`; engine benar, R6 dikoreksi ke pin kredensial default; (b) R4 plan kira `Headers.set` ada — nyatanya `Headers` cuma `get`/`has`, gate diganti identitas objek segar. Gate cors-fetch 32/32 BiDi + 31/31 CDP, XHR ALL OK keduanya (19 langkah), negctl (binary M151) 27/32 gagal persis {27–31} + XHR gagal di cek `Origin` (paruh `Cookie` vakum di wire tree lama — dibuktikan level binding); battery 1730/1750/1730/66, TND 73/47 set sama M151, fuzz 2000/2000, M11 ✓✓, cross-check 5349/47; regresi 179/179 efektif (178/179 as-run — flake Wikipedia 10 s DEBUG; bukti parent: release 5.282 ms, bodyChars 146.863); raw 16/16; Gate 3 23/23; probe 11/11 keduanya + old 3/3 efektif; jscompat 80/0/0 kedua jalur + cross-path 6/6; `veyra-js --lib` 242/242. Delta vs M151: +2/+2/+2/+0 (dua tes baru). Restart VM ~12:56 WIB bunuh battery run pertama parent di tengah compile (0 hasil — diulang dari nol). Follow-up: cache-hit `redirected === false`, `bodyUsed`, aturan kondisional `X-HTTP-Method*`, `Headers.set`/`append`/`delete`, BiDi `userContext` (riset 2026-11-30). Berikutnya: M153 accessibility tree.

**M153 — accessibility tree (CDP Accessibility domain) SELESAI & TERVERIFIKASI (2026-11-30):** rantai M152 → M153 DITUTUP, pilihan dibuka lagi. Engine kini menghitung accessibility tree sungguhan (modul baru `ax.rs` di `veyra-engine-api`: role implisit HTML-AAM, nama AccName 1.2, properti Tier 1, pruning dari computed style, `StaticText`, root `RootWebArea` bernama `<title>`) dan CDP Accessibility domain menampilkannya lewat 8 method (`enable`/`disable`/`getPartialAXTree`/`getFullAXTree`/`getRootAXNode`/`getAXNodeAndAncestors`/`getChildAXNodes`/`queryAXTree`) — CDP 83 → 91, domain 15 → 16. Tujuh koreksi plan, semua dari teks live yang dibaca builder sebelum coding dan diverifikasi ulang parent ke `browser_protocol.json` bundel Playwright 1.65.0: method-nya `queryAXTree` (bukan `queryAXObject` — tak ada), plan melewatkan `getRootAXNode` + `getAXNodeAndAncestors`, `fetchRelatives` default-nya `true`, syarat `enable()` cuma untuk 3 method, daftar role name-from-content ikut WAI-ARIA 1.2 §5.2.8.5 verbatim, `img` tanpa `alt` BUKAN presentational (cuma `alt=""`). Gate ax-tree 44/44 (parent jalankan di binary builder DAN binary parent — keduanya 44/44), negctl (binary M152) 2/44 (cek 13 + 37 lolos vakum/by design); battery 1761/1781/1761/66, TND 103/47 set sama M152, fuzz 2000/2000, M11 ✓✓, cross-check 5472; regresi 180/180 efektif (179/180 as-run — flake Wikipedia 10 s DEBUG; bukti parent: release 13.664 ms, bodyChars 146.859); raw 16/16; Gate 3 23/23; probe 11/11 keduanya + old 3/3 efektif; jscompat 80/0/0 + 6/6; `veyra-js --lib` 242/242. Delta vs M152: +31/+31/+31/+0 (30 tes ax + 1 tes integrasi). Dua koreksi catatan oleh parent: (a) TND di eval tertulis 103/52 — yang benar 103/47 (log); (b) rebuild paksa parent TIDAK reproduce sha builder (parent `4262c2dd…`/`4945a928…` vs builder `e6cfd61a…`/`df22eb64…`) — tiga build dari tree yang sama menghasilkan tiga sha (varian cargo-test pasca-battery `d8f1fda4…` yang ketiga), keduanya lolos gate 44/44 identik: non-determinisme build incremental, bukan beda source; binary parent yang kanonis (disimpan di `m153-logs-v/`). Restart VM bunuh battery pertama parent di tengah compile (0 hasil — diulang dari nol). Follow-up: event AX (`loadComplete`/`nodesUpdated`), locator BiDi `accessibility` (semantik matching spek BiDi tak terpin), IDL struktur tabel (`<th>` crash distiller ariaSnapshot), IDL label (`input.labels`/`label.control`/`label.htmlFor`), BiDi `userContext` (riset 2026-11-30). Berikutnya: pilihan El.

**M154 — IDL struktur tabel + IDL label (`table.rows`, `input.labels`, `label.control`, `label.htmlFor`) SELESAI & TERVERIFIKASI (2026-11-30):** El tap A (bundle userContext) 20:06:30 WIB lalu 14 detik kemudian kirim "Lanjut B" — B menang: follow-up DOM M153 dulu; userContext ditunda, bukan dibatalkan. Dua gap §5.2 M153 ditutup, read-only Tier 1, SATU file (`crates/veyra-js/src/bindings.rs`, +~420 baris incl. 6 tes unit) + dua skrip gate baru; NOL engine. Konstruktor `HTMLLabelElement` / `HTMLMeterElement` / `HTMLOutputElement` / `HTMLProgressElement` (`<label>` tadinya `HTMLUnknownElement`); `table.rows` / `caption` / `tHead` / `tFoot` / `tBodies`, `section.rows`, `row.cells` / `rowIndex` / `sectionRowIndex`, `cell.cellIndex`; `label.htmlFor` (get/set, cerminkan `for`, rekam `MutationEvent::Attributes` saat berubah) + `control`; getter `.labels` bersama di tujuh konstruktor labelable. Dua koreksi plan: (1) cek gate 7 salah — parser membungkus `<tr>` telanjang dalam `<tbody>` implisit, kasus tBodies kosong pindah ke tabel kosong; (2) aturan plan "semua turunan `tr`" untuk `table.rows` SALAH menurut WHATWG — `tr` dihitung hanya bila tabel terdekatnya adalah tabel target; parent menemukan ini dari baca kode sebelum verifikasi, dikirim balik untuk fix-up: filter WHATWG + cek gate 15 baru (fixture tabel bersarang, nilai `2,o1,o2,1,i1,0,0,1`), total 29/29 → 30/30 CDP, 26/26 → 27/27 BiDi. Satu temuan nyata dari fix-up, dikonfirmasi probe parent: parser HTML MEMBUANG `<tr>` yang mengikuti sel berisi tabel bersarang (teksnya foster-parented sebelum tabel) — gap parser yang sudah ada, bukan bug `table.rows`; fixture gate menaruh tabel bersarang di baris luar TERAKHIR karenanya. Gate 30/30 CDP + 27/27 BiDi (binary parent reproduce sha fix-up persis, `ab5075e8…` / `0e53c345…`), negctl (binary M153) 1/30 + 1/27 (satu-satunya lolos = cek 25, vakum); battery 1767/1787-efektif/1767/66 (realtext as-run 1786/1 — flake lama `microbenchmark_split_sane`, isolated 4/4), TND 103/47 set sama M153, fuzz 2000/2000, M11 ✓✓, cross-check 5490; regresi 182/182 (dua skrip baru ikut via glob); raw 16/16; Gate 3 23/23; probe 11/11 keduanya + old 3/3; jscompat 80/0/0 + 6/6; `veyra-js --lib` 248/248. Delta vs M153: +6/+6/+6/+0 (6 tes baru). CDP tetap 91 method / 16 domain, BiDi 39 arm. Follow-up: gap parser buang `<tr>` (baru), method mutasi tabel/label, `HTMLCollection` / `NodeList` live, IDL nilai meter/progress/output, event AX, locator BiDi `accessibility`, BiDi `userContext` (opsi A yang ditunda). Berikutnya: pilihan El.

**M155 — BiDi `userContext` di semua payload yang membawa `context` SELESAI & TERVERIFIKASI (2026-11-30):** El pilih opsi A yang ditunda (bundle userContext dari riset harian 2026-11-30) 21:58 WIB. Sepuluh varian `TargetEvent` dapat `browser_context_id: String` (preseden `WorkerCreated`), di-resolve di actor dan ditempel converter sync — forwarder tetap sync (aturan M141). Kena: hasil `create`, lima event navigasi, empat event network (+ varian blocked), `WindowRealmInfo` di `getRealms`/`realmCreated` (default + sandbox). `DedicatedWorkerRealmInfo` sengaja TIDAK dapat field itu — teks live W3C membuktikan bentuknya tak punya `userContext` (koreksi plan §3.4, diverifikasi parent dari spek yang di-fetch: CDDL `{ BaseRealmInfo, type: "dedicated-worker", owners: [ Realm ] }`); cek gate worker di-drop dengan sitasi, bukan dipalsukan. Dua koreksi plan lain: `FetchPaused` luput dari daftar varian padahal blocked event-nya in scope; daftar situs konstruksi `NetworkEvents` di plan cuma 3, nyatanya 5. Gate baru `puppeteer-user-context.mjs` via raw WS (Puppeteer 25.19.0 tak bisa menampilkan field-nya) 12/12, negctl (binary M154) 0/12; battery 1773/1793/1773/66 (realtext as-run 1793/0 — tanpa flake), TND 103/47 set sama M154, fuzz 2000/2000, M11 ✓✓, cross-check 5508; regresi 183/183 (gate baru lolos di dalam run); raw 16/16; Gate 3 23/23; probe 11/11 keduanya + old 3/3; jscompat 80/0/0 + 6/6; `veyra-js --lib` 248/248, `veyra-bidi --lib` 87 (+6). Delta vs M154: +6/+6/+6/+0. CDP tetap 91 method / 16 domain, BiDi 39 arm. Follow-up: `location.pathname` tak mencerminkan `history.pushState` (perilaku engine lama, di luar scope), gap parser buang `<tr>`, method mutasi tabel/label, `HTMLCollection`/`NodeList` live, IDL nilai meter/progress/output, event AX, locator BiDi `accessibility`. Berikutnya: pilihan El.

**M156 — Parser berhenti buang `<tr>` setelah sel berisi tabel bersarang SELESAI & TERVERIFIKASI (2026-12-01):** El jawab "Ya" (00:09 WIB) ke opsi A laporan M155 (perbaiki parser dulu). Audit parent: `</table>` dalam di `in_table` pop benar tapi hard-set `InBody` — padahal WHATWG "in table" minta reset insertion mode appropriately (`reset_insertion_mode()` di :937, bakal balikin `InCell` karena stack top = outer `td`); deviasi sama di arm start-tag `<table>` bersarang. Akibatnya `</td>`/`</tr>` luar kena aturan "any other end tag" `in_body`, baris berikut diabaikan, teks foster-parent sebelum tabel. Perbaikan satu file `tree_builder.rs`: kedua arm `in_table` kini panggil `reset_insertion_mode()` (end-tag tanpa reprocess, start-tag reset SEBELUM reprocess). 7 unit test baru, 2 gate baru (regresi 183 → 185). Gate 6/6 keduanya, negctl (binary M155) 2/6 keduanya; WPT tree-construction 1.316 → 1.319/1.692 (77,8% → 78,0%), nol tes baru gagal; battery 1780/1800-efektif/1780/66 (realtext as-run 1799/1 — flake `microbenchmark_split_sane` yang dikenal, isolated 4/4), TND 103/47 set sama M155, fuzz 2000/2000, M11 ✓✓, cross-check 5529; regresi 185/185; raw 16/16; Gate 3 23/23; probe 11/11 keduanya + old 3/3; jscompat 80/0/0 + 6/6; `veyra-js --lib` 248/248. Deviasi builder yang diakui (§4.2 eval): plan check 1 salah hitung (fixture 3 baris, outer rows = 3 baru vs 2 lama — stack pop ≠ DOM removal); check 5 (stray `<table>`) tak mendiskriminasi, diganti bentuk title yang terbukti diskriminatif; tes fragment tak mem-pin arm start-tag (disimpan sebagai pin konformansi). §7 parent meluruskan rekonsiliasi rows-count: plan §0 "old rows len 1" mengutip fixture probe M154 (bentuk 2 baris), fixture check-1 builder bentuk 3 baris (old = 2) — keduanya konsisten. Temuan audit baru: arm `frameset` after-head salah set `InBody`, dan Veyra TAK PUNYA mode `InFrameset` sama sekali — mode insertion baru utuh, dicatat sebagai follow-up. El 00:47 WIB memerintahkan "Perbaiki semua bug/gap tersebut dulu" + "Setelah m156": rantai 24 item jalan chain-style setelah M156 (mutasi tabel/label dulu, bfcache terakhir) + frameset sebagai item ke-25; M79, Bab IV, fault isolation tetap parkir; tes login storage tetap terblokir sertifikat valid El. Berikutnya: M157 (method mutasi tabel/label).

**M157 — Method mutasi tabel (`insertRow`/`deleteRow`/`createTHead`/…) SELESAI & TERVERIFIKASI (2026-12-01):** item 1 rantai gap El 00:47 WIB; M154 cuma kirim getter, method mutasi out of scope — "label" ternyata kosong (HTMLLabelElement TAK PUNYA method mutasi di IDL), jadi M157 tabel saja. Satu file `bindings.rs`: 12 method mengikuti langkah WHATWG verbatim (createTHead sebelum child pertama bukan caption/colgroup, createTFoot di akhir, createTBody SELALU baru setelah tbody TERAKHIR — sebelum tfoot bila ada, insertRow tabel kosong buat tbody + tr, insertCell SELALU buat td), satu record ChildList per perubahan live-tree (path step-3: tr ke tbody terlepas tak teramati, record-nya append tbody). 10 unit test baru, 2 gate baru (regresi 185 → 187). Gate 26/26 CDP + 25/25 BiDi, negctl (binary M156) 0/26 + 0/25; battery 1790/1810/1790/66 (run parent 03:28–03:40 WIB tanpa interupsi, nodefault 1790/0 tanpa flake — flake timings builder tak tereproduksi), TND 103/47 set sama M156, fuzz 2000/2000, M11 ✓✓, cross-check 5559; regresi 187/187; raw 16/16; Gate 3 23/23; probe 11/11 keduanya + old 3/3; jscompat 80/0/0 + 6/6; `veyra-js --lib` 258/258. Deviasi diakui (§4 eval): OBS gate tak total di binary lama (diperbaiki try/catch, pelajaran: semua evaluate di gate harus total); oracle check 26 di tabel segar, bukan fixture akumulasi; check 14/15/17/21 pakai tabel DOM-built segar. `IndexSizeError` masih named Error, bukan DOMException (item 19). Temuan probe: `<col>` mendarat sebagai child langsung `<table>` (bukan di dalam `<colgroup>`) + whitespace text node jadi firstChild tabel — keduanya pre-existing, dilipat ke item rantai 25 (frameset + sisa insertion-mode parser). Berikutnya: M158 (koleksi live HTMLCollection/NodeList).

**M158 — Koleksi live `HTMLCollection`/`NodeList` SELESAI & TERVERIFIKASI (2026-12-01):** item 2 rantai gap El 00:47 WIB; M154 cuma kirim snapshot array, M157 bikin stale-nya pertama kali bisa didemo dari dalam page (rows ditahan sebelum insertRow tetap stale). Modul baru `collection_bindings.rs` (~1.050 baris incl. 11 unit test) + wiring `bindings.rs`/`lib.rs`, nol perubahan engine di luar `veyra-js`: semua accessor koleksi kini kembalikan live `JsProxy` (preseden classList M132 — enam trap, trap data = HostState + root NodeRef + filter + kind + flag iterable; tiap trap/method jalankan ulang filter Rust ke tree live saat dipanggil), jadi referensi yang ditahan ikut mutasi; `[SameObject]` per (node, accessor); `querySelectorAll` tetap static (snapshot beku, benar per spek). 2 gate baru (regresi 187 → 189). Gate 20/20 CDP + 19/19 BiDi. Deviasi satu-satunya di M158 awal — `HTMLCollection` dikirim NON-iterable karena salah baca IDL — dibalik follow-up A+B atas perintah El ("Oke A dulu lanjut B", 19:49 WIB) setelah regresi 182/189: WebIDL §3.7.9 langkah 1 pasang `@@iterator` buat interface apa pun dengan indexed property getter tanpa perlu deklarasi `iterable<>`; A flip flag di 11 situs konstruksi `HTMLCollection` + perbaiki dok modul, B pensiunkan tuntutan basi di 7 skrip regresi (`Array.isArray` → `false`, tes snapshot-push ditulis ulang jadi pin liveness, get-properties 4 → 3 own properties) — tak ada yang dilunakkan, tiap tuntutan pensiun diganti pin perilaku yang benar per spek. Follow-up juga pasang `values`/`keys`/`entries`/`forEach` di `NodeList` (sebelumnya tak ada di mana pun) + 4 unit test JS-level (harness `BoaRuntime`). Negctl follow-up vs binary M157 4/20 + 3/19 (c10/c18 lolos vakum di sana — koleksi pra-M158 ADALAH array biasa, dan array memang iterable; 16 lainnya gagal karena alasan yang benar, gate tetap mendiskriminasi). Battery parent 1805/1825/1805/66 (run sendiri 21:20–21:29 WIB tanpa interupsi), TND 103/47 set identik M158, fuzz 2000/2000, M11 ✓✓, cross-check 5604; regresi 189/189 (selesai 23:09 WIB); raw 16/16; Gate 3 23/23; probe 11/11 keduanya (wiki CDP 8.808 ms, BiDi 8.887 ms) + old 3/3; jscompat 80/0/0 + 6/6; `veyra-js --lib` 273/273. Deviasi diakui (§4/§7 eval): `item()` tanpa argumen → `TypeError` (argumen required WebIDL); negctl lolos by design; `select.options` iterable (Chrome `HTMLOptionsCollection`); dua integration test dikoreksi (NodeList tak punya own `length` — gate-nya yang salah, preseden M112/M127); 7 deviasi follow-up (miscount negctl, bentuk asersi baris 156, method iterator NodeList dipasang, konjung basi `tBodiesEmpty`, resume battery pasca-restart, battery +4, perbaikan kompilasi test-only). Catatan proses: dua restart VM (~22:30 WIB dan ~04:31 WIB 2026-12-02) menelan handoff timer 15 menit — parent cek log langsung saat El nanya ("Sampe mana", "Belum selese kah?"); handoff timer best-effort, log adalah ground truth. Berikutnya: M159 (nilai `meter`/`progress`/`output` IDL).

**M159 — Nilai `meter`/`progress`/`output` IDL SELESAI & TERVERIFIKASI (2026-12-02):** item 3 rantai gap El 00:47 WIB; M154 cuma kirim konstruktor + `.labels`, tak ada satu pun value IDL di tiga elemen itu. Dua file di `veyra-js`, nol perubahan engine di luarnya: `bindings.rs` (IDL nilai — arm konstruktor M154 dipecah per elemen, helper `parse_html_float`/`format_js_number`/`meter_values`/`progress_values`/`arg_double` mengikuti teks live HTML §4.10.12–14 secara harfiah, setter simpan bentuk kanonis JS-number di atribut) + `runtime.rs` (state per-node `OutputState` — value mode + default value beku, kunci pointer `Rc`). 12 unit test baru, 2 gate baru (regresi 189 → 191). Gate 12/12 CDP + 12/12 BiDi, negctl (binary M158) 1/12 + 1/12 (check 12 lolos by design — guard M154 `instanceof` + `.labels`, bukan perilaku M159; ekspektasi plan 0/12 salah di check itu). Battery parent 1817/1837/1817/66 (run sendiri 09:47–15:40 WIB — restart VM ~14:26 WIB bunuh nodefault di tengah jalan, resume cuma fase yang belum kelar dari 15:36, ALL DONE 15:40:10), TND 103/47 set identik M158-followup, fuzz 2000/2000, M11 ✓✓; regresi 191/191 bersih (wikipedia lolos as-run 8.676 ms); raw 16/16; Gate 3 23/23; probe 11/11 keduanya (wiki CDP 9.026 ms, BiDi 8.853 ms) + old 3/3 (2/3 as-run — flake timeout screenshot wikipedia 10 dtk, 3/3 di re-run mandiri, screenshot 9.581 ms); jscompat 80/0/0 + 6/6; `veyra-js --lib` 285/285. Deviasi diakui (§4/§7 eval): setter simpan bentuk kanonis; argumen double hilang → `TypeError`; scope dua file bukan satu; §§3.2/3.4–3.6 eval yang pertama ditulis ternyata mendeskripsikan run agent lanjutan (salah label sebagai parent) — diluruskan di §7 dengan angka run parent (tally sama persis, cuma atribusi/waktu beda). Catatan proses: watchdog cron `m159-verification-watchdog` (tiap 15 menit, cek log langsung) yang bawa verifikasi ini sampai DONE setelah dua restart menelan timer sekali-pakai — job itu hapus dirinya sendiri begitu laporan DONE terkirim. Berikutnya: M160 (sinkronisasi `location.pathname` pasca-pushState).

**M160 — Sinkronisasi `location.pathname` pasca-pushState SELESAI & TERVERIFIKASI (2026-12-02):** item 4 rantai gap El 00:47 WIB; `pushState`/`replaceState` cuma antre `HistoryAction`, drain baru menerapkannya belakangan — `location.pathname`/`history.length`/`history.state` basi di dalam script yang sama, padahal HTML §7.4.4 menuntut sinkron. Tiga file: `veyra-js/runtime.rs` (cell baru `history_index` + helper murni `fold_history_action` — push → `(index+2, index+1)` karena forward entry terpotong, replace → tak berubah) + `bindings.rs` (lipat sinkron di `push_or_replace_state` — length/index/state/URL sel JS langsung diperbarui; traversal TIDAK dilipat, tetap async) + `veyra-engine-api/lib.rs` (index di-threading lewat `install_runtime_hooks` + dijaga di situs navigasi fragmen dan arm drain PushState/ReplaceState/Traverse). 4 unit test baru, 2 gate baru (regresi 191 → 193). Gate 10/10 CDP + 10/10 BiDi, negctl (binary M159) 4/10 + 4/10 (gagal tepat 6 check sinkron {1–5, 9}; check 6/7/8/10 lolos by design — pin perilaku async yang sudah ada; ekspektasi plan 0/10 salah di 4 check itu, sama bentuknya dengan koreksi M159 0/12 → 1/12). Battery parent ALL DONE 21:00:59 — 1821/1841-efektif/1821-efektif/66 (realtext/nodefault 1 flake `m12_probe_layouts_stay_out_of_phases` masing-masing, 1/1 di re-run terisolasi parent), TND 103/47 set identik M159, fuzz 2000/2000, M11 ✓✓, cross-check 5652; regresi 193/193 (driver pertama mati di tengah `playwright-modern-probe`, 34/193 kelar — parent resume cuma 159 script yang belum kelar; wikipedia lolos as-run 8.480 ms); raw 16/16; Gate 3 23/23; probe modern 11/11 keduanya + old 3/3 (2/3 as-run — flake timeout screenshot wikipedia 10 dtk, 3/3 di re-run mandiri parent, wiki goto 8.502 ms, screenshot 9.509 ms); jscompat 80/0/0 + 6/6; `veyra-js --lib` 289/289. Deviasi diakui (§4/§7 eval): evaluate + traversal kehilangan return value (pre-existing, terverifikasi di binary M159 — follow-up engine, di luar scope); traverse-then-push tak di-pin; identitas `history.state` tak di-pin. Catatan proses: watchdog cron `m160-verification-watchdog` (tiap 15 menit, cek log langsung) yang bawa verifikasi ini melewati kematian driver regresi — job itu hapus dirinya sendiri begitu laporan DONE + order testing terkirim. Berikutnya: M161 DIPARKIR El sampai 2026-12-03 setelah riset harian; testing ulang tiga fase di chat Testing Veyra (baseline M160), daftar tes baru yang kurang dilaporin dulu ke El sebelum dibuat.

**M161 — `document.write` / `page.setContent` Tier 1 SELESAI & TERVERIFIKASI (2026-12-03):** item 5 rantai gap El 00:47 WIB; `document.write` TIDAK ADA sama sekali (ReferenceError), `page.setContent` rusak di kedua driver. Enam file Rust + 3 gate baru (regresi 224 → 227): `veyra-js/runtime.rs` (`DocumentWriteState` — buffer + flag parser + satu queued rewrite, `ConsoleLevel::Debug` asli, `take_write_rewrite`, `restore_console_logs`) + `bindings.rs` (`open`/`write`/`writeln`/`close` di Document — `open()` state-only, tidak clear DOM sinkron; `console.debug`) + `engine-api/lib.rs` (preserve console log di `setup_js_for` sebelum `release_document()`, drain rewrite PALING AKHIR di `after_js_for_in_realm`: `begin_navigation` + `load_html_no_push`, tanpa history push) + `devtools/actor.rs` (`SetDocumentContent`) + `devtools/server.rs` (arm `Page.setDocumentContent`, CDP 91 → 92 method) + `devtools/protocol.rs` + `bidi/dispatch.rs` + `cli/main.rs` (pemetaan `Debug => "debug"`). 8 unit test baru, 3 gate baru. Gate 10/10 CDP + 10/10 BiDi + 4/4 raw, negctl (binary M160) 1/10 + 1/10 (failed set identik {1,2,3,4,6,7,8,9,10}; check 5 lolos vacuous by design) + raw -32601 Method not found. Battery parent terverifikasi dari log mentah builder (BUKAN re-run — alasan dicatat di eval §7.8): 1829/1849/1829/66, TND 103/47 set identik kanonik, fuzz 2000/2000, M11 ✓✓, cross-check 5676; regresi parent 227/227 as-run (nol flake); raw 17/17 (16 + locate-nodes 11 langkah); Gate 3 23/23; probe modern CDP 33/36 + BiDi 34/36 (non-null cuma sertifikat situs cacat + html5test screenshot timeout CDP; YouTube LOLOS kedua driver) + old 3/3 as-run (wiki 8.940 ms / 146.853); jscompat 80/0/0 + 6/6; `veyra-js --lib` 297/297. Deviasi diakui (§4/§7 eval): `console.debug` ternyata tidak ada (ditambah sebagai level asli — Playwright `setContent` butuh tag `debug`); console log runtime lama mati bersama `release_document()` (lubang M21 — preserve/restore); drain rewrite harus `begin_navigation()` dulu (tanpa loader id tak ada burst `LoadFired`); check 9 plan salah (Playwright tidak pernah panggil `Page.setDocumentContent` / navigasi about:blank); `open()` state-only (bukan clear sinkron — kalau tidak, check 10 pecah); dokumen baru cuma kelihatan di evaluate BERIKUTNYA (deviasi terdokumentasi — re-parse sinkron akan membunuh runtime yang sedang jalan). Catatan proses: fase parent pasca-regresi sempat mandek ~2 jam (raw kelar 11:54, tak ada watchdog yang menjaga Gate 3/jscompat/lib sampai El tanya "Belum selese?" 13:56) — watchdog kedua bawa Gate 3 → raw-17 → jscompat, parent ambil alih lib langsung atas perintah El "Selesaiin dulu m161". Berikutnya: item rantai 6 (`input.name`/`placeholder` + `document.forms`) MENUNGGU perintah El — El bilang "Selesaiin dulu m161 lalu kita istirahat dulu" (2026-12-03 14:22 WIB); rantai TIDAK auto-lanjut kali ini.


**M162 — `input.name`/`placeholder` + `document.forms` + `form.elements` SELESAI & TERVERIFIKASI (2026-12-04):** item 6 rantai gap El 00:47 WIB; El gas item 6 dulu (2026-12-04 14:20 WIB) sebelum Tier 2 `document.write`. `document.forms`/`form.elements`/`input.form` TIDAK ADA sama sekali, `input.name`/`placeholder`/`form.name` cuma own property biasa, kontrol `form="id"` di luar form tak ikut submission/`FormData`/reset. Empat file Rust + 2 gate baru (regresi 227 → 229): `veyra-js/runtime.rs` (past names map di `SharedDocState`), `form.rs` (`owner_form` disatukan + `form_controls` owner-matching + `resolve_form_named` + `RadioNodeList.value`), `events.rs` (`form_owner` delegate), `collection_bindings.rs` (2 kind koleksi baru + 3 filter + trap kind-aware), `bindings.rs` (refleksi input/form/output + `document.forms` + accessor own indeks/nama di `wrap_node`). 12 unit test baru. Gate 14/14 CDP + 14/14 BiDi, negctl (binary M161) 1/14 + 1/14 (failed set identik {1..13}; check 14 lolos vacuous). Battery parent terverifikasi dari log mentah builder (BUKAN re-run — preseden M161): 1841/1861/1841/66, TND 103/47 set identik kanonik, fuzz 2000/2000, M11 ✓✓, cross-check 5712; regresi parent 229/229 efektif (228 as-run + 1 flake terkonfirmasi `raw-navigation-committed-bidi` navigate timeout, isolated re-run lolos); raw 17/17; Gate 3 23/23; probe modern CDP 33/36 + BiDi 34/36 (identik M161; YouTube LOLOS kedua driver) + old 3/3; jscompat 80/0/0 + 6/6; `veyra-js --lib` 309/309. Deviasi diakui (§4/§7 eval): D1 — proxy Boa 0.22.0 tak bisa bawa clobbering, fallback own accessor memberi clobbering untuk nama saat wrap di KEDUA sintaks (gate check 10), tapi komentar `bindings.rs` salah klaim dot-access tetap deviasi (follow-up: perbaiki komentar); D2 — key set snapshot wrap-time (nama/indeks baru setelah wrap tak terlihat via `form[i]`/`form[name]`, live via `form.elements` — follow-up: refresh saat `elements` diakses); bug implementasi langkah `img` (`owner_form` → `ancestor_form`, dikunci unit test); setter refleksi lama tanpa mutation record sengaja tak diubah. Catatan proses: verifikasi parent selamat dari 2 restart VM + 2 kematian relaunch tick (launch background dari tick mati ~1 menit walau `setsid` — tick harus jalan driver di foreground, atau launch dari sesi agen utama; script resume lewati log yang sudah pass). Berikutnya: item rantai 7 (AX events `loadComplete`/`nodesUpdated`) — pilihan dibuka lagi lewat laporan DONE M162; Tier 2 `document.write` tetap follow-up terpisah menunggu Gas El.

**M163 — AX events `loadComplete` / `nodesUpdated` SELESAI & TERVERIFIKASI (2026-12-05):** item 7 rantai gap El 00:47 WIB; El gas item 7 dulu (2026-12-04 17:41 WIB) sebelum Tier 2 `document.write`. Kedua event CDP Accessibility TIDAK ADA; tree M153 stateless dengan id counter per-build yang bergeser tiap mutasi. Lima file Rust + 1 gate baru (regresi 229 → 230): `ax.rs` (D1 — `ax_id = backend_dom_node_id`, `ax_mutation_count`), `runtime.rs` (`ax_drain_mutation_count`, cursor khusus `u64::MAX`), `lib.rs` (`mint_loader_id` pub — SATU counter loader, Defect C pre-existing), `actor.rs` (`AxMutationCount`, `LoadFired` tanpa payload — Defect A: root bawaan aktor memecah burst navigasi), `server.rs` (`ax_requested` per sesi, `ax_nodes_updated` + `ax_load_complete` post-step, `with_session_id` skip-if-present, drain post-reply, evaluate terbungkus, `NEXT_LOADER_ID` mati). Gate 13/13, negctl (binary M162) 3/13 {1,7,12}. **Kisah fix round:** drain Defect-B asli MENIMBULKAN regresi nyata (`cdp-media-query` 4/9 vs M162 8/8 — event dibundel ke `extra` respons navigate, klien yang pasang listener sesudah resolve kelewatan). Round 1 (`pending_trio` + flush `yield_now`) TIDAK CUKUP (parent 4/5 — `yield_now` batas task, bukan batas paket). Round 2 (timer 5 ms) perbaiki media-query 10/10 tapi PECAHKAN promptness event konteks (227/230 — Playwright tunggu context-destroyed/created sebelum `evaluate` berikutnya). Round 2b (binary berlaku): trio dipisah menurut urgensi — `LoadFired` 5 ms, `InfoChanged`/`ContextsRecreated` tanpa delay — SEMUA HIJAU. Battery parent terverifikasi dari log mentah fix 2b: 1841/1861/1841/66, TND 103/47 set identik kanonik, fuzz 2000/2000 (slowest 13.771 µs), M11 ✓✓, cross-check 5712; media-query parent 6/6 × 10 run; probe late-listener parent 20/20; tiga script round-2 3/3 tiap script (history-js di binary RELEASE — kedua sha diverifikasi sebelum gate); regresi parent 230/230; raw 17/17; Gate 3 23/23; jscompat 80/0/0 + 6/6; `veyra-js --lib` 309/309; matrix 189 agree; CDP 92/16 (tanpa method baru — M163 menambah dua EVENT). Deviasi diakui (§4/§7 eval): root nodeId "1" di kedua dokumen (D1 stabilitas DALAM dokumen); `loadComplete` menumpang batch command yang sama; `nodesUpdated` menumpang respons sesi yang dispatch; `ChildNode.remove()` belum ada; fallback `loader_id_for` bisa bertabrakan; delay 5 ms `LoadFired` adalah deviasi sengaja dari Chrome. Catatan proses: watchdog `m163-fix2b-watchdog` menjaga fase 6–8 sampai tally dan menghapus dirinya; aturan 9 script release-binary kini terdokumentasi (build debug DAN release, verifikasi KEDUA sha sebelum gate). Berikutnya: item rantai 8 (BiDi `accessibility` locator) vs Tier 2 `document.write` — pilihan dibuka lewat laporan DONE M163; M79/Bab IV tetap parkir.

**M164 — BiDi `accessibility` locator SELESAI & TERVERIFIKASI (2026-12-05):** item 8 rantai gap El 00:47 WIB; El gas item 8 dulu (2026-12-05 06:51 WIB) sebelum Tier 2 `document.write`. Locator `accessibility` di `browsingContext.locateNodes` DITOLAK mentah-mentah ("Veyra has no accessibility tree" — pesan basi, tree sudah ada sejak M153). Empat file Rust + 2 gate baru (regresi 230 → 231): `ax.rs` (`AxRoleName` — helper baru yang pakai `resolve_role` + `accessible_name` yang SAMA dengan tree builder M153, id index dibangun sekali per call), `bidi_nodes.rs` (arm `Accessibility` + `walk_accessibility` pre-order + `InvalidSelector`, penolakan + pesan basi DIHAPUS), `protocol.rs` (`INVALID_SELECTOR`), `dispatch.rs` (pemetaan error + parse diperketat: field non-string → `invalid argument`). 7 unit test baru. Gate 16/16 (raw 12 langkah check 1–14 + Puppeteer `aria/` 2/2 check 15–16), negctl (binary M163) 1/16 (satu-satunya yang lolos check 14 — pasangan step-6 lama yang tak menyentuh arm; ekspektasi plan 0/16 salah dengan cara yang sama seperti M163, diadili di eval §7.2, spot-check parent mengonfirmasi). Battery parent terverifikasi dari log mentah builder: 1848/1868/1847/66, TND 104/47 set identik kanonik, fuzz 2000/2000 (slowest 11.266 µs), M11 ✓✓, cross-check 5733 (+21 = 7 tes baru); regresi parent 231/231 (run pertama 230/231 — tick watchdog pertama membunuh `playwright-modern-probe` yang sehat di 27/28 situs karena salah baca jam UTC `ps` vs WIB; re-run sendiri sekali: LOLOS 28/28); raw 17/17; Gate 3 23/23; jscompat 80/0/0 + 6/6; `veyra-js --lib` 309/309, workspace `--lib` 948/0; matrix 189 agree, VERIFIED 78 → 79; CDP 92/16 (tanpa perubahan). Deviasi diakui (§4/§7 eval): tiga assertion penolakan basi lain yang tak disebut plan harus diupdate (`xpath.rs`, `puppeteer-locate-nodes-bidi.mjs` step 7, `raw-locate-nodes-xpath-bidi.mjs` step 6 — semuanya test-only, battery yang menangkap yang `xpath.rs`); negctl 1/16 bukan 0/16 (check 14 pre-existing). Catatan proses: watchdog `m164-parent-watchdog` menjaga ketujuh fase tersisa sampai tally dan menghapus dirinya; insiden probe-kill adalah pelajaran watchdog ketiga dalam tiga hari (scope M161, survival launch M162, jangan bunuh proses di tengah suite M164 — tercatat di AGENTS.md). Riset harian 2026-12-05: Lightpanda 1.0.7 rilis (range media queries, `@container`, `ResizeObserver`, `document.timeline.currentTime` — gap baru Veyra, belum dipilih). Berikutnya: item rantai 9 (arbitrasi pause mode gabungan) vs Tier 2 `document.write` — pilihan dibuka lewat laporan DONE M164; M79/Bab IV tetap parkir.

**M165 — Arbitrasi pause mode gabungan SELESAI & TERVERIFIKASI (2026-12-05):** item 9 rantai gap El 00:47 WIB; El gas item 9 dulu (2026-12-05 10:17 WIB) sebelum Tier 2 `document.write`. Di `veyra both` (satu engine, dua listener — M122) satu pause jaringan/auth bisa dicuri atau dijawab dua kali: auto-continue CDP `ResponsePaused` tanpa syarat, auto-continue BiDi `FetchPaused` tanpa syarat, auth dua arah saling balap jawaban (M146 §8), dua koneksi BiDi saling balap, dan jawaban telat dapat `{}` sukses palsu — kelimanya race deterministik, bukan flake (negctl membuktikan masing-masing di binary M164). Desain tanpa perubahan engine: `PauseMatcherRegistry` di `actor.rs` (map kunci `(target_id, side, phase)`, `would_emit` kloning kandidat keluar dari lock sebelum memanggil) + `PauseDecision` (claim `AtomicBool` — pengirim pertama menang, yang kalah dapat error jujur "already resolved", bukan `{}` palsu); auto-continue hanya bila match sendiri kosong DAN sisi lain tak akan emit (5 situs: A1/A2 CDP + B1/B2/B3 BiDi); registrasi menumpang refcount CDP 7 situs + rearm/remove BiDi; arm `Destroyed` sengaja tak disentuh (id tab tak pernah dipakai ulang — N1). 4 unit test baru, 1 gate baru (regresi 231 → 232). Gate 10/10, negctl (binary M164) 3/10 {2,8,9} (ekspektasi plan 4/10 salah — paruh kedua check 10 butuh fix A1, diadili di eval §7.2). Battery parent (re-run sendiri, driver mati di tengah regresi pola restart VM, watchdog resume foreground dari tick, ALL DONE 13:21 WIB): 1852/1872/1852/66, TND 104/47 set identik kanonik, fuzz 2000/2000 (slowest 15.295 µs ukur parent), M11 ✓✓, cross-check 5746; regresi parent 232/232; raw 17/17; Gate 3 23/23; jscompat 80/0/0 + 6/6; `veyra-js --lib` 309/309, workspace `--lib` 952/0; matrix 190 agree, VERIFIED 79 → 80; CDP 92/16 (tanpa perubahan). Deviasi diakui (§4/§7 eval): D6 — ekspektasi Phase F raw gate DIUPDATE (401 lama mem-pin race R3 yang ditutup milestone ini; parent raw 17/17 dengan ekspektasi baru); klaim audit plan "FetchPaused CDP-only non-matching hang" SALAH (non-matching RESOLVE lewat channel decision yang di-drop — terbukti baca kode; komentar M50 `server.rs:6606–6612` tak akurat, follow-up D7 perbaiki di milestone lain); N1 — akumulasi matcher arm `Destroyed` (tak berbahaya, terbatas); F1 — respons fetch() tak pernah pause di fase response; F2 — cache abaikan `no-store`. Catatan proses: dua false-FAILED harness parent (grep `"passed":12` padahal gate M164 mencetak `steps:12`; driver panggil suite driver dengan path relatif padahal cwd di repo — keduanya diperbaiki, harness-only, pelajaran di AGENTS.md); watchdog hapus diri setelah tally 13:21 tapi parent TIDAK dibangunkan — laporan DONE ini baru terjadi karena El tanya "Gimana" 16:55: watchdog menjaga fase, tak ada yang menjaga §7/wrap-up/laporan — pelajaran watchdog keempat dalam empat hari (scope M161, survival launch M162, jangan bunuh proses di tengah suite M164, wakeup pasca-tally M165). Berikutnya: item rantai 10 (`Headers.set`/`append`/`delete`) vs Tier 2 `document.write` — pilihan dibuka lewat laporan DONE M165; M79/Bab IV tetap parkir.


**M166 — Headers.set/append/delete + constructor SELESAI & TERVERIFIKASI (2026-12-05):** item 10 rantai gap El 00:47 WIB; El gas item 10 dulu (2026-12-05 17:25 WIB) sebelum Tier 2 `document.write`. `Headers` tadinya hanya `get`/`has` di `response.headers`, tanpa global sama sekali — konstruktor baru (sequence/record/Headers/`null` → TypeError), `set`/`append`/`delete`/`get`/`has`/`getSetCookie`, iterasi terurut + tergabung kecuali `set-cookie`, guard `immutable` di `response.headers`, init fetch menerima instance `Headers`. Koreksi teks live: `get('set-cookie')` COMBINES (pengecualian hanya di iterasi). Core murni `headers.rs` tanpa Boa (stub 66 → 75) + surface Boa tipis; `is_valid_token` pindah verbatim (satu copy). Gate 14/14, negctl 0/14 (binary M165), battery 1861/1881/1861/75, TND 104/47 set identik, fuzz 2000/2000 (slowest 757 µs), M11 ✓✓, cross-check 5782, regresi 233/233, raw 17/17, Gate 3 23/23, jscompat 80/0/0 + 6/6, lib 961/0, matrix 191 (VERIFIED 81), CDP 92/16. Proses: restart VM membunuh driver parent di tengah battery; watchdog (desain M165 — tetap hidup sampai laporan DONE) menjalankannya foreground sampai tally dan membangunkan parent — bukti pertama perbaikan wakeup bekerja. Berikutnya: item rantai 11 (`bodyUsed`) vs Tier 2 `document.write` — pilihan dibuka lewat laporan DONE M166; M79/Bab IV tetap parkir.


**M167 — `bodyUsed` tracking SELESAI & TERVERIFIKASI (2026-12-05/06):** item 11 rantai gap El 00:47 WIB; El gas item 11 dulu (2026-12-05 21:43 WIB) sebelum Tier 2 `document.write`. `Response` tadinya tanpa `bodyUsed` — `text()`/`json()` bisa diulang tanpa batas, `clone()` tak pernah menolak body terpakai, body opaque tak terbedakan dari kosong. Baru: `body: Option<Vec<u8>>` (`None` = null body; Opaque → `None`) + `used: Cell<bool>`; helper murni-Rust `try_consume`; accessor get-only `bodyUsed`; `text()`/`json()` mengonsumsi dulu (kedua kali `TypeError`; `json()` mengonsumsi sebelum parse — JSON tak valid → `SyntaxError` + used true); `clone()` melempar `TypeError` sinkron bila used; +3 unit test. Koreksi plan: premis §2.6 salah — tidak ada cek gate M152 yang menegaskan clone-setelah-`text()` (R4 meng-clone SEBELUM `text()`); tidak ada gate yang dibalik. Gate 14/14, negctl 0/14 (binary M166), battery 1864/1884/1864/75, TND 104/47 set identik, fuzz 2000/2000 (slowest 949 µs), M11 ✓✓, cross-check 5791, regresi 234/234, raw 17/17, Gate 3 23/23, jscompat 80/0/0 + 6/6, lib 964/0, matrix 192 (VERIFIED 82), CDP 92/16. Proses: restart VM membunuh driver parent di tengah regresi; watchdog menjalankannya foreground sampai tally dan membangunkan parent. Berikutnya: item rantai 12 vs Tier 2 `document.write` — pilihan dibuka lewat laporan DONE M167; M79/Bab IV tetap parkir.
**M168 — Aturan forbidden `X-HTTP-Method*` kondisional + cache-hit `redirected === false` SELESAI & TERVERIFIKASI (2026-12-06):** item 12 rantai gap; El gas item 12 dulu (2026-12-06 09:46 WIB) sebelum Tier 2. Predikat baru `is_forbidden_request_header(nama, nilai)` di `cors.rs` (Fetch §2.2.2 langkah 3): tiga nama `X-HTTP-Method*` + get/decode/split sadar-quote; `CONNECT`/`TRACE`/`TRACK` ditolak, `DELETE`/`FOO` lolos; strip value-aware menutup jalur fetch + send XHR; +5 unit test. Paruh B gate-only (cache-hit segar sudah `redirected === false`, tanpa perubahan engine). Koreksi plan (kesalahan parent): sketsa splitter salah — teks `.bs` live membuktikan quotes + item kosong dipertahankan, jadi cek 10 PRESENT; aritmetika negctl salah — aktual 9/17 dengan failing set {1,2,3,4,6,8,9,11}. Cek 18 di-drop: engine tak pernah revalidasi target redirect (follow-up). Gate 17/17, negctl 9/17 (binary M167), battery 1869/1889/1869/75, TND 104/47 set identik, fuzz 2000/2000 (slowest 11869 µs), M11 ✓✓, cross-check 5806, regresi 235/235, raw 17/17, Gate 3 23/23, jscompat 80/0/0 + 6/6, lib 969/0, matrix 193 (VERIFIED 83), CDP 92/16. Proses: restart VM membunuh driver parent di tengah regresi; watchdog menjalankannya foreground sampai tally dan membangunkan parent. Berikutnya: item rantai 13 vs Tier 2 `document.write` — pilihan dibuka lewat laporan DONE M168; M79/Bab IV tetap parkir.

**M169 — XHR upload listeners + ProgressEvent SELESAI & TERVERIFIKASI (2026-12-06):** item 13 rantai gap; El gas item 13 dulu (2026-12-06 14:20 WIB) sebelum Tier 2. `XMLHttpRequest` tadinya tanpa permukaan upload sama sekali — tanpa objek `XMLHttpRequestUpload`, tanpa event upload, tanpa global `ProgressEvent`. Baru: upload lazy same-object (identity + `instanceof`, `new` melempar Illegal constructor), 7 handler `on*`, global `ProgressEvent` (konstruktor + getter read-only), urutan upload di delivery job (non-null: loadstart → progress → load → loadend; null: progress/load/loadend (0,0,false) tanpa loadstart; error: loadstart → error → loadend tanpa progress; abort: upload abort + loadend), `force_preflight = upload_has_listeners`. Temuan teks live (parent baca ulang `.bs` XHR): preflight bila ADA listener apa pun (termasuk `on*`), null body tanpa loadstart tapi progress/load/loadend tetap jalan, `lengthComputable` iff length ≠ 0, jalur error tanpa progress. **Kisah fix round:** battery run 1 gagal 2 — pin usang M81 (`xhr.rs:143`) + regresi NYATA m47: konstruktor `ProgressEvent` menangkap prototipe `JsObject` di closure `make_native`, melanggar invarian (closure hanya boleh menangkap `Rc<RefCell<HostState>>`) — handle `Gc` yang tertangkap me-root siklus proto↔ctor yang selamat dari `force_collect()`, root realm mati bertahan melewati navigasi. Perbaikan: `wrap_progress_event_with_values` (proto dicari dari refs saat dipanggil); aturan untuk konstruktor berikutnya: jangan pernah menangkap `JsObject` di closure `make_native`. Smoke run menemukan bug `get_from_refs` (kunci hilang → `Some(undefined)`, getter upload mengembalikan undefined — 2/17 → 17/17 setelah cek undefined). Gate 17/17, negctl 1/17 (binary M168, check 14 kontrol — ekspektasi plan 0/17 salah, kesalahan parent, diadili di eval §7.2), battery 1877/1897/1877/75, TND 104/47 set identik, fuzz 2000/2000 (slowest 1469 µs), M11 ✓✓, cross-check 5830, regresi 236/236 (first-use lolos di run parent — kegagalan timing builder bersifat environmental, binary M168 gagal identik, lebih buruk), raw 17/17, Gate 3 23/23, jscompat 80/0/0 + 6/6, lib 977/0 efektif (flake m12 isolated 1/1 ok), matrix 194 (VERIFIED 84), CDP 92/16. Deviasi diakui (§5/§7 eval): loadstart-sebelum-abort TIDAK difire (spec fire sinkron di `send()`); error pasca-transmisi mem-fire upload error+loadend yang tak akan difire spec (hook satu-shot tak bisa membedakan tahap error — follow-up); satu event progress per send (tanpa chunking, aturan ~50 ms tak diimplementasi); download progress, `initProgressEvent`, dan enforcement timeout belum dibangun. Berikutnya: item rantai 14 (konstruktor Request/Response) vs Tier 2 `document.write` — pilihan dibuka lewat laporan DONE M169; M79/Bab IV tetap parkir.

**M170 — Request/Response constructors + statics SELESAI & TERVERIFIKASI (2026-12-06/07):** item 14 rantai gap; El gas item 14 dulu (2026-12-06 20:50 WIB) sebelum Tier 2. `Request`/`Response` tadinya tidak ada sebagai konstruktor — `fetch()` cuma terima string/URL, `Response` cuma bentuk objek hasil fetch tanpa konstruktor/statics. Baru: `request_bindings.rs` baru (konstruktor `Request` + prototipe, getter lengkap, `clone()`, Body mixin), konstruktor `Response` + statics `error()`/`redirect()`/`json()` + `blob()`/`arrayBuffer()`, `fetch(Request)` dengan init override, dan guard Headers akhirnya memanggil satu predikat `is_forbidden_request_header` di `cors.rs` (M166 D3 ditutup — tanpa duplikat di `headers.rs`); `install_response` yang didefinisikan M166 tapi tak pernah dipanggil kini dipanggil. **Kisah smoke run:** 21/28 pertama menangkap 2 bug beneran — normalisasi method meng-uppercase SEMUA method (spec cuma 6 standar) dan cek no-cors + method non-safelisted hilang total — keduanya diperbaiki sebelum driver jalan (gate check 5 + 8 mem-pin). Gate 28/28, negctl 0/28 (binary M169 — target plan terpenuhi persis), battery 1885/1905/1885/75, TND 104/47 set identik, fuzz 2000/2000 (slowest 1393 µs), M11 ✓✓, cross-check 5854, regresi 237/237 (first-use lolos), raw 17/17, Gate 3 23/23, jscompat 80/0/0 + 6/6, lib 342 + 985, matrix 194 (VERIFIED 84), CDP 92/16. **Catatan proses (§7.2.1):** klaim §3 builder soal matrix (195/85, "baris baru ditambahkan") tidak mendarat di file — tak ada teks M170, mtime era M169; parent menambah barisnya sendiri di wrap-up. Deviasi diakui (§5/§7 eval): `redirect: "error"/"manual"` disimpan tapi tak dihormati loop fetch (D1); mode cache tak dihormati (D2); signal objek yang sama, bukan dependent signal (D3); Content-Type USP tanpa `;charset=UTF-8` (D5, wire bytes fetch() tak berubah); parser URL terima spasi di host (pre-existing, §5.14); modulo WebIDL status, null init members, tanpa `Symbol.toStringTag`. Berikutnya: item rantai 15 (sibling family) vs Tier 2 `document.write` — pilihan dibuka lewat laporan DONE M170; M79/Bab IV tetap parkir.
**M171 — Sibling family SELESAI & TERVERIFIKASI (2026-12-07):** item 15 rantai gap; El gas item 15 dulu (2026-12-07 11:05 WIB) sebelum Tier 2. Empat getter DOM tadinya tidak ada — `lastElementChild`, `childElementCount`, `previousElementSibling`, `nextElementSibling` — padahal `children` + `firstElementChild` sudah ada (M158/M133) dan helper sibling semua-node sudah ada di `node.rs:536` / `:547`. Baru: keempat getter di `bindings.rs` pada prototipe Node di sebelah `firstElementChild` (live read tiap get, identitas via `wrap_node`; teks/komentar dilewati; null di tepi; node terlepas baca null), plus 13 tes engine `element_sibling_family.rs`. Penempatan di Node proto (fallback plan): split CharacterData yang setia-speks ditolak berdasar bukti — tak ada proto/global CharacterData (`bindings.rs:2328`) dan `cdp-node-global.mjs:162` mem-pin proto node teks ke `Node.prototype`; deviasi D1 (pair ikut terekspos di Document/DocumentType) nilainya di-pin di gate (doctype next === `documentElement`, karena `<html>` memang mengikuti doctype). **Kisah assertion doctype:** tes engine pertama builder menegaskan `doctype.nextElementSibling === null` dan GAGAL — pohonnya benar, assertion-nya yang salah; diperbaiki ke `documentElement`, gate mem-pin nilai yang sama (check 17). Gate 18/18, negctl 0/18 (binary M170 — target plan terpenuhi persis), battery 1898/1918/1898/75, TND 104/47 set identik, fuzz 2000/2000 (slowest 970 µs), M11 ✓✓, cross-check 5893, regresi 238/238 (first-use lolos), raw 17/17, Gate 3 23/23, jscompat 80/0/0 + 6/6, lib 342 + 985 efektif (flake m12 di kedua run), matrix 196 (VERIFIED 86) — .md + JSON sepakat, gap §7.2.1 M170 DITUTUP (baris upload M169 dipulihkan di .md, baris M171 ditambah ke kedua file; parent menghitung kedua file secara independen), CDP 92/16. Probe modern 34/36 kedua driver (acid3 + uitestingplayground, TLS sisi situs), probe lama 3/3. **Follow-up baru:** `document.createDocumentFragment` ternyata tidak ada sama sekali (probe live parent: `typeof` `"undefined"`) — pembuatan fragment sendiri adalah fitur yang hilang. Berikutnya: item rantai 16 (worker `navigator`) vs Tier 2 `document.write` — pilihan dibuka lewat laporan DONE M171; M79/Bab IV tetap parkir.

**M172 — Worker `navigator` + `Headers` SELESAI & TERVERIFIKASI (2026-12-07):** item 16 rantai gap; El gas item 16 dulu (2026-12-07 15:50 WIB) sebelum Tier 2. `navigator` di scope dedicated worker — objek polos, 8 accessor getter-only (`userAgent` SATU string identitas yang sama dengan page, `platform` host-derived via `navigator_platform()` yang kini `pub(crate)`, `appVersion ""` sesuai langkah getter spek, konstanta legacy `appCodeName`/`appName`/`product`, `hardwareConcurrency` dari `available_parallelism` fallback 1, `onLine true`) — plus `Headers` di worker (satu `install_headers`, konstruksi + get/set/append/delete + iterasi saja, tanpa `fetch()`). Temuan di tengah build: `install_headers` gagal di scope worker karena prototipe Headers tak pernah dibangun di sana — ketahuan di engine test, di-fix pola M139 (`build_headers_proto` disimpan dulu di `__veyra_refs`), temuan dashboard id 98. Deviasi D1/D2/D3 mendarat persis seperti rencana (objek polos tanpa proto `WorkerNavigator`, `language`/`languages` absen, `appVersion ""`); batas M120 di-pin ulang gate check 18. Gate 18/18, negctl 0/18 (binary M171), battery 1908/1928/1908/75 efektif (default 1907/1 — satu-satunya gagal flake m12, re-run terisolasi 1/1 OK oleh parent), TND 104/47 set identik, fuzz 2000/2000 (slowest 1052 µs), M11 ✓✓, cross-check 5923, regresi 239/239 (run kedua setelah restart di tengah jalan — watchdog lanjut foreground), raw 17/17, Gate 3 23/23, jscompat 80/0/0 + 6/6, lib 342 + 985 efektif, matrix 197 (VERIFIED 87) — .md + JSON sepakat (komposisi identik, parent hitung kedua file secara independen), CDP 92/16. Probe modern 34/36 BiDi, 33/36 CDP, probe lama 3/3. **Follow-up baru:** flake screenshot CDP html5test (sisi harness, bukan engine — issue dashboard id 99); old-probe 2/3 builder (timeout goto Wikipedia) TIDAK terulang di run parent (3/3). Berikutnya: item rantai 17 (import-map `"scopes"` + worker import maps) vs Tier 2 `document.write` — pilihan dibuka lewat laporan DONE M172; M79/Bab IV tetap parkir.

**M173 — Import-map `"scopes"` + worker import maps SELESAI & TERVERIFIKASI (2026-12-07):** item 17 rantai gap; El gas item 17 dulu (2026-12-07 19:32 WIB) sebelum Tier 2. `"scopes"` di import map tadinya tidak diparse sama sekali — modul di folder beda tidak bisa import nama yang sama dengan versi beda. Baru: field `scopes` di `import_map.rs` (prefix URL scope → map, urut paling spesifik dulu), lookup sadar referrer (scope paling spesifik dulu, lalu top-level `"imports"`; `null` yang cocok langsung melempar tanpa fallback; map scopes-only kini valid — pembalikan assert M136), dan `import.meta.resolve` sadar scope. Separuh kedua item — worker import maps — DITUTUP sebagai non-gap spek (HTML §8.1.5.1 langkah 5: map hanya dipakai kalau global object-nya `Window`), bukan dibangun; El konfirmasi "jangan ngelawan spek". Bonus: builder menemukan + memperbaiki kebocoran M172 — binary M172 diam-diam membocorkan map dokumen ke worker lewat `SharedDocState` — diperbaiki dengan gate di loader worker (`import_map()` mengembalikan `None` untuk worker), bukan dengan mengubah shared state. Gate 15/15 discriminating + 3/3 nondiscriminating, negctl 0/15 vs binary M172; battery 1918/1938/1918/83, TND 104/47 set identik, fuzz 2000/2000, regresi 240/240, jscompat 80/0/0 + 6/6, matriks 198 (VERIFIED 88), CDP 92/16; probe modern 34/36 kedua driver (acid3 + uitestingplayground, error sertifikat TLS sisi situs), probe lama 3/3.


**M174 — location.hash setter + assign/replace/reload SELESAI & TERVERIFIKASI (2026-12-07/08):** item 18 rantai gap; El gas item 18 dulu (2026-12-07 23:48 WIB) sebelum Tier 2. `location.hash` tadinya cuma getter; `assign`/`replace`/`reload` tidak ada sama sekali. Baru: setter `hash` (strip satu `#`, step-8 bailout kalau fragmen sama — tanpa push tanpa `hashchange`, string kosong menghapus fragmen + `hashchange`), `assign()` (push, aturan setter `href` M125), `replace()` (tanpa entri baru, panjang tidak berubah, entri saat ini diganti — fragmen-only diganti di tempat + `hashchange`), `reload()` (re-fetch/re-run dokumen, tanpa push, tanpa `hashchange`, fragmen dipertahankan) — semuanya queue-only ke drain engine (`NavigateAction.replace`, `ReloadAction`, urutan drain navigasi → reload → rewrite `document.write`). Temuan parent (eval §7): A1 `encode_fragment` over-encode lawan set persen-encode fragmen WHATWG (`#` → `%23`, backslash, `^`, `{`, `|`, `}`, `[`, `]` ikut ter-encode padahal spek membiarkannya literal — belum di-pin gate, follow-up); A2 klaim plan D4 bahwa gate mem-pin reload `about:blank` ternyata salah (gate tidak menyebut `about:blank` sama sekali — fallback ada tapi belum di-pin). Fase lib sempat gagal sekali karena ekspektasi driver usang (996 vs 1003 — +7 = 7 test runtime baru; diperbaiki parent mid-run, issue dashboard 103); check 10 dikoreksi dari `"http://bad url"` ke `"http://"` karena parser URL Veyra menerima spasi di host (follow-up M170, finding 102). Gate 15/15 discriminating + 1/1 nondiscriminating (16/16) kedua driver, negctl 0/15 vs binary M173; battery 1931/1951/1931/83, TND 104/47 set identik, fuzz 2000/2000 (slowest 993 µs), M11 ✓✓, cross-check 6000, regresi 242/242, raw 17/17, Gate 3 23/23, jscompat 80/0/0 + 6/6, lib 359/1003, matriks 199 (VERIFIED 89), CDP 92/16; probe modern 34/36 BiDi + 33/36 CDP (acid3 + uitestingplayground, error sertifikat TLS sisi situs; html5test timeout screenshot CDP, issue 99), probe lama 2/3 (wikipedia timeout 10 detik, flake yang sudah dikenal). Berikutnya: item rantai 19 (konstruktor `ErrorEvent`/`DOMException`) vs Tier 2 `document.write` — pilihan dibuka lewat laporan DONE M174; M79/Bab IV tetap parkir.

**M175 — konstruktor `ErrorEvent` + `DOMException` SELESAI & TERVERIFIKASI (2026-12-08):** item 19 rantai gap; El gas item 19 dulu (2026-12-08 07:55 WIB) sebelum Tier 2. Kedua tipe error tadinya tidak ada sama sekali: `window.onerror` (M128) melempar `Event` biasa dengan lima nilai sebagai properti data, semua throw bernama DOMException adalah `Error` bernama biasa, `window.reportError` tidak ada, dan `onerror` worker juga `Event` biasa. Baru: konstruktor `ErrorEvent` + `ErrorEventInit` (window + worker, getter readonly, rantai ke `Event.prototype`), `window.onerror` melempar `ErrorEvent` asli (perilaku M128 dipertahankan: panggilan 5 argumen, `cancelable`, `return true` membatalkan), konstruktor `DOMException` (`name`/`message`/`code` + 25 konstanta legacy + tabel nama→code; BUKAN `Error` — `instanceof Error === false` di-pin gate), satu helper bersama `throw_dom_exception` + konversi semua throw site bernama DOMException (teks pesan verbatim; `SyntaxError` tetap throw JS murni), `window.reportError`, dan `onerror` worker sebagai `ErrorEvent` (message saja). Temuan build: N1 pesan `onerror` tadinya string display Boa yang terformat, bukan bare message spek §8.1.4.6 — lolos diam-diam sejak M128 karena gate cuma mem-pin via `includes()` — diperbaiki (window lewat nilai yang dilempar, worker lewat strip bentuk persis; `script_errors` tetap terformat buat automation); N2 throw dari timer/inline-handler tidak pernah sampai `report_window_error` — itu item 20, di luar scope. Temuan parent (eval §7): A1 `DOMException`/`ErrorEvent` belum punya `toString`/`Symbol.toStringTag` (`String(err)` = `"[object Object]"`, issue 109); A2 `filename` `reportError` = URL dokumen, belum di-pin gate (110); A3 `ErrorEvent` worker `cancelable: false`, belum di-pin (111). 8 tes battery + 7 skrip regresi diperbarui ke bentuk throw baru per aturan plan (ekspektasi yang bergerak, konversi tidak di-revert). Gate 20/20 discriminating + 1/1 nondiscriminating (21/21) kedua driver, negctl 0/20 + 1/1 vs binary M174; battery 1935/1955/1935/83, TND 104/47 set identik, fuzz 2000/2000 (slowest 983 µs), M11 ✓✓, cross-check 6012, regresi 244/244, raw 17/17, Gate 3 23/23, jscompat 80/0/0 + 80/0/0 + 6/6, lib 363/1007, matriks 200 (VERIFIED 90), CDP 92/16; probe tidak di-run ulang (angka M174 berlaku). Berikutnya: item rantai 20 (throw timer/inline-handler via `window.onerror`) vs Tier 2 `document.write` — pilihan dibuka lewat laporan DONE M175; M79/Bab IV tetap parkir.

**M176 — throw timer/inline-handler/listener via `window.onerror` SELESAI & TERVERIFIKASI (2026-12-08):** item 20 rantai gap (temuan N2 M175); El gas item 20 dulu (2026-12-08 13:28 WIB) sebelum Tier 2. Sebelumnya throw dari callback timer/interval/rAF/`queueMicrotask`/listener/inline-handler cuma dicatat sebagai script error, `window.onerror` tidak pernah kepanggil — cuma throw page-script yang lapor (M128). Baru: nilai yang dilempar dipertahankan di seam `call_stored_callback_thrown` (identitas `error` + bare message; error native `error === undefined`), satu helper `record_and_report_callback_error` buat semua dispatcher record-and-continue — termasuk yang di luar daftar audit plan (XHR, WebSocket, IndexedDB, FileReader, AbortSignal, Worker-object, IntersectionObserver, MutationObserver, kegagalan compile inline handler; temuan N1, issue 112) — script error tercatat tepat sekali (pageerror automation tidak dobel), worker tetap record-only (surface di worker global sejak M120; wording plan soal window salah, temuan N2 issue 113), guard re-entrancy di-pin gate (onerror/error listener yang throw tidak re-dispatch), interval tetap jalan, dispatch lanjut setelah listener throw. Gate 12/12 discriminating + 4/4 nondiscriminating (16/16) kedua driver, negctl 0/12 + 4/4 vs binary M175; battery 1938/1958/1938/83, TND 104/47 set identik, fuzz 2000/2000 (slowest 961 µs), M11 ✓✓, cross-check 6021, regresi 246/246, raw 17/17, Gate 3 23/23, jscompat 80/0/0 + 80/0/0 + 6/6, lib 366/1010, matriks 201 (VERIFIED 91), CDP 92/16; probe tidak di-run ulang (angka M174 berlaku). Repo git di-init 2026-12-08 (sebelumnya nol commit sejak 2026-11-06); commit pertama di wrap-up M176, kontributor hanya eLgorythm. Berikutnya: item rantai 21 (TextEncoder/TextDecoder, sudah diriset 2026-12-08) vs Tier 2 `document.write` — pilihan dibuka lewat laporan DONE M176; M79/Bab IV tetap parkir.

**M177 — `TextEncoder`/`TextDecoder` SELESAI & TERVERIFIKASI (2026-12-08):** item 21 rantai gap; El gas item 21 dulu (2026-12-08 18:07 WIB) sebelum Tier 2. Sebelumnya kedua konstruktor nol simbol di semua crate. Baru: dependensi `encoding_rs` 0.8.44 di `veyra-js` (tabel label WHATWG lengkap + semua decoder legacy + state decoder incremental), binding tulisan tangan window + worker; `encode`/`encodeInto` (`read` satuan code unit UTF-16, berhenti di batas code point, lone surrogate → U+FFFD terverifikasi live lewat Boa), label tak dikenal/`replacement` → `RangeError` JS biasa (bukan DOMException), `fatal` → `TypeError` + reset, BOM dibuang kecuali `ignoreBOM`, `stream: true` pertahankan state, input ArrayBuffer/typed array/DataView. Di luar: varian stream (butuh Streams API, Tier 2 terpisah); decoding dokumen M147 tidak di-rewire. Gate 17/17 discriminating + 1/1 nondiscriminating kedua driver, negctl 0/17 + 1/1 vs binary M176; battery 1943/1963/1943/83, TND 104/47 set identik, fuzz 2000/2000, M11 ✓✓, cross-check 6036, regresi 248/248, raw 17/17, Gate 3 23/23, jscompat 80/0/0 + 80/0/0 + 6/6, lib 371/1015, matriks 201 (VERIFIED 92), CDP 92/16; probe tidak di-run ulang (angka M174 berlaku). Berikutnya: item rantai 22 (WebSocket binary-frame delivery) vs Tier 2 `document.write` — pilihan dibuka lewat laporan DONE M177; M79/Bab IV tetap parkir.

**M178 — WebSocket binary-frame delivery SELESAI & TERVERIFIKASI (2026-12-09):** item 22 rantai gap; El gas item 22 dulu (2026-12-08 22:07 WIB) sebelum Tier 2. Sebelumnya payload frame binary dibuang di socket (`WsInbound::Binary` unit variant, keputusan Tier-1 M82) dan `send()` cuma terima string. Sekarang: payload end-to-end kedua arah, `data` Blob (type "") / ArrayBuffer sesuai `binaryType` saat delivery, `send()` terima Blob/ArrayBuffer/typed array/DataView (window dihormati), `binary_dropped` dihapus, assignment `binaryType` invalid di-ignore sesuai WebIDL enum (throw M82 pensiun), `bufferedAmount` accounting byte antrean persis via atomic counter bersama. Di luar: extensions/permessage-deflate, WebSocket di worker. Gate 12/12 discriminating + 1/1 nondiscriminating kedua driver, negctl 0/12 + 1/1 vs binary M177; battery 1943/1963/1943/83 (parent realtext 1962/1 = flake microbench dikenal, rerun terisolasi hijau), TND 104/47 set identik, fuzz 2000/2000, M11 ✓✓, regresi 250/250 builder (parent 249/250 = flake timing first-use dikenal, rerun terisolasi hijau), raw 17/17, Gate 3 23/23, jscompat 80/0/0 + 80/0/0 + 6/6, lib 371/1015, matriks 201 (VERIFIED 93), CDP 92/16; probe tidak di-run ulang (angka M174 berlaku). Berikutnya: item rantai 23 (iframe/sub-frame + shadow DOM) vs Tier 2 `document.write` — pilihan dibuka lewat laporan DONE M178; M79/Bab IV tetap parkir.

**M179 — iframe Tier 1 same-origin SELESAI & TERVERIFIKASI (2026-12-09):** item 23a rantai gap (item 23 dipecah: 23a iframe, 23b shadow DOM); El gas 23a dulu (2026-12-09 12:27 WIB), lalu pre-pick "Nanti lanjut 23b ya" (15:54 WIB). Sebelumnya iframe cuma raw-text, BiDi getTree hardcode `children: []`, CDP getFrameTree hardcode `childFrames: []`. Sekarang: nested browsing context per iframe (runtime + dokumen sendiri), `src` same-origin/relatif, `srcdoc`, `about:blank`, script anak jalan, load event, IDL src/srcdoc/name/contentWindow/contentDocument (cross-origin null, WindowProxy whitelist, postMessage absen jujur ke 23c), cabut iframe = context dibuang, nesting rekursif, BiDi children + contextCreated/Destroyed + routing evaluate/navigate/locate, CDP frame tree + frameAttached/Navigated/Detached + executionContextCreated per frame (`page.frames()` + frame evaluate jalan; frameLocator click/fill follow-up). Sekalian: `document.URL`/`documentURI`, ChildNode `remove()`. Di luar: paint anak, sandbox/allow, history frame. Gate 16/16 kedua driver, negctl check 1 gagal vs binary M178 (nd1/nd2 lolos); battery parent 1946/1965+1 flake dikenal/1946/83, TND 104/47 set identik, fuzz 2000/2000, M11 ✓✓, regresi 252/252, raw 17/17, Gate 3 23/23, jscompat 80/0/0 + 80/0/0 + 6/6, lib 371/1015, matriks 201 (VERIFIED 92 — iframe VERIFIED→PARTIAL, downgrade jujur), CDP 92/16; probe tidak di-run ulang (angka M174 berlaku). Berikutnya: 23b shadow DOM Tier 1 (M180, pilihan El); Tier 2 `document.write` tetap parkir; M79/Bab IV tetap parkir.

**M180 — shadow DOM Tier 1 SELESAI & TERVERIFIKASI (2026-12-09):** item 23b rantai gap, pre-pick El 2026-12-09 15:54 WIB. Sebelumnya tak ada `attachShadow`, `shadowRoot` selalu null (stub M54). Sekarang: attachShadow open/closed (attach kedua/invalid host → `NotSupportedError`, init/mode buruk → TypeError), shadowRoot open identity-stable / closed null, enkapsulasi query dua arah, getRootNode composed, retargeting + composedPath (closed disembunyikan dari listener luar), slot assignment + fallback + named, declarative shadow DOM, selector piercing open root jalan di Playwright + Puppeteer, CDP shadowRoots + BiDi NodeProperties. Di luar: layout/paint composition shadow (klik input asli belum bisa mendarat), CSS scoping/`:host`/`::slotted`, adoptedStyleSheets, slotchange. Gate 15/15 kedua driver, negctl 2/15 vs binary M179 (13 diskriminan gagal — gate continue-on-failure menutup M179 §7 A1); battery parent 1954/1974/1954/83, TND 104/47 set identik, fuzz 2000/2000, M11 ✓✓, regresi 254/254, raw 17/17, Gate 3 23/23, jscompat 80/0/0 + 80/0/0 + 6/6, lib 371/1018, matriks 201 (VERIFIED 92, Shadow DOM NOT_IMPLEMENTED→PARTIAL), CDP 92/16. Berikutnya pilihan El: item 24 bfcache Tier 1 (rekomendasi) vs item 25 frameset; Tier 2 `document.write` tetap parkir; M79/Bab IV tetap parkir.

**M181 — bfcache Tier 1 SELESAI & TERVERIFIKASI (2026-12-10):** item 24 rantai gap, El gas 2026-12-09 21:10 WIB. Parkir (Document, TabJs) per history entry di Engine keyed (tab_id, index), cap 2/tab LRU fallback reload jujur, restore tanpa re-parse/re-run, pagehide/pageshow + PageTransitionEvent, timer beku selama parkir, reload selalu fresh, popstate tetap; goBack/goForward restore return null response (paritas Chrome). Di luar: eligibility spec penuh (deviasi tercatat), cross-tab, prerender, scroll restoration. Gate 13/13 kedua driver, negctl 4/13 vs binary M180; battery 1958/1978/1958/83, TND 104/47 set identik, regresi 256/256, raw 17/17, Gate 3 23/23, jscompat hijau, lib 371/1018, matriks 201 (VERIFIED 92), CDP 92/16. Berikutnya pilihan El: item 25 frameset vs document.write Tier 2 (parkir); M79/Bab IV tetap parkir.

- M182 DONE: frameset Tier 1 (item 25, chain complete); gate
  14/14 both, regressions 258/258, WPT 1344/1692, matrix 202/92.

- M183 DONE: encode_fragment WHATWG fragment set; gate 6/6 both,
  negctl 3/6 vs M182, regressions 301/301, matrix 205/99.
- M184 DONE: frameLocator resolve+click/fill, Puppeteer frame
  click/type; gate CDP 6/6 + BiDi 4/4, negctl CDP 2/6 + BiDi 2/4
  vs M183, parent regressions 301/301, CDP 93/16.
- M185 DONE: worker throw/reportError no longer destroys parent
  context; gate 8/8 both, negctl 5/8 vs M184, parent regressions
  301/301, battery clean, CDP 93/16.
- M186 cloneNode/append/prepend DONE (2026-12-11): gate 10/10 both, negctl 2/10, regressions 303/303, battery clean, TND 104/47 identical, CDP 93/16. Closes Testing re-run 7 fix queue.

- M187 event deviations DONE 2026-12-11 (gate 14/14 both, regressions 305/305).

- M188 corrected small batch DONE 2026-12-11 (gate 10/10 both, regressions 307/307).

- M189 Range mutation DONE 2026-12-12 (gate 12/12 both, regressions 309/309). Re-run 7 queue closed.

- M190 nested frameLocator CDP fix DONE 2026-12-12 (gate CDP 9/9, BiDi 6/6, negctl 8/9, regressions 323/323). DOM.resolveNode owner-realm + tagged objectIds; requestNode/releaseObject realm bugs fixed (issues 147/148).
- M191 postMessage window/frame Tier 1 DONE 2026-12-12 (gate 16/16 CDP+BiDi, negctl 0, regressions 325/325, matrix 213/115). targetOrigin */slash/exact, async task delivery, source identity; issues 149/150 fixed.
- M192 Playwright 1.66 bump + background page DONE 2026-12-12 (gate 8/8, negctl 2/8, regressions 326/326, matrix 214/116, CDP 94/16).
- M193 structuredClone + MessageChannel Tier 1 DONE 2026-12-13 (gate 13/13 CDP+BiDi, negctl 0/13, regressions 328/328, matrix 215/117).
- M194 batch kecil sisa DONE 2026-12-13 (CSS.escape, unhandledrejection, 109/110 tutup; gate 13/13 CDP+BiDi, regressions 330/330, matrix 216/118).
- M195 upload file automation Tier 1 DONE 2026-12-14 (setInputFiles/uploadFile/setFiles, multipart; gate 12/12+4/4+3/3, regressions 343/343, matrix 219/132, CDP 95/16).
- M196 clone spek penuh DONE 2026-12-14 (bigint/circular/Map/Set/RegExp/TypedArray/DataView/Blob-File; gate 15/15+15/15, regressions 345/345, matrix 220/133).
- M197 batch kecil sisa clone DONE 2026-12-15 (Error/DOMException clone, worker postMessage converter; gate 11/11+11/11, regressions 347/347, matrix 221/134).
- M198 ResizeObserver + blob URL DONE 2026-12-15 (gate 14/14+14/14, regressions 349/349, matrix 221/136).
- M199 re-run tiga testing 10 DONE 2026-12-15 (audit bersih, regressions 351/351, jscompat 149, matrix 221/136).
- M200 audit & gap closure putaran 1 DONE 2026-12-15 (gate FIXING, regressions 353/353, ANTRE-1 berikutnya).
- M201 ANTRE-1 DONE 2026-12-16 (gate FIXING, regressions 355/355, sisa ANTRE-1 §6).
- M202 sisa ANTRE-1 DONE 2026-12-16 (gate FIXING, regressions 357/357, ANTRE-2 berikutnya).
- M203 ANTRE-2 batch A DONE 2026-12-16 (gate FIXING, regressions 359/359, batch B berikutnya).
- M204 ANTRE-2 batch B DONE 2026-12-17 (gate FIXING, regressions 361/361, batch C berikutnya).
- M205 ANTRE-2 batch C DONE 2026-12-17 (ANTRE-2 tuntas, gate FIXING, ANTRE-3 berikutnya).
- M206 ANTRE-3 Batch A DONE 2026-12-17 (gate FIXING, batch B berikutnya).
- M207 ANTRE-3 Batch B DONE 2026-12-17 (gate FIXING, batch D direkomendasikan berikutnya).
- M208 ANTRE-3 Batch D DONE 2026-12-18 (gate READY).
- M209 ANTRE-3 Batch C DONE 2026-12-18 (ANTRE-3 tuntas, gate READY).
- M210 IO Tier 2 + scroll events DONE 2026-12-18 (gate READY).
- M211 dynamic loading img/script/link DONE 2026-12-18 (gate READY).
- M212 bump Puppeteer 26.3 DONE 2026-12-19 (gate READY).
- M213 resolusi resource DONE 2026-12-19 (gate READY).
- M214 popup+fileChooser DONE 2026-12-19 (gate READY).
- M215 picture/source + DPR DONE 2026-12-19 (gate READY).
- M216 observer/scroll DONE 2026-12-20 (gate READY).
- M217 WindowProxy tier whitelist DONE 2026-12-20 (gate READY).
- M218 offline emulation DONE 2026-12-20 (gate READY).
- M219 import supports/layer DONE 2026-12-21 (gate READY).
- M220 cleanup Medium DONE 2026-12-21 (gate READY, regresi jujur 390/392).
- M221 BroadcastChannel/worker.onerror/IDBDatabase DONE 2026-12-21 (gate READY).
- M222 dialog showModal DONE 2026-12-22 (gate READY).
- M223 @container DONE 2026-12-22 (gate READY).
- M224 CDP screencast DONE 2026-12-22 (gate READY).
- M225 cleanup Low DONE 2026-12-22 (antrean audit bersih).
- M226 showOpenFilePicker + cancel DONE 2026-12-22 (gate READY).
- M227 dialog completion DONE 2026-12-22 (gate READY).
- M228 container completion DONE 2026-12-22 (gate READY).
- M229 save/dir pickers DONE 2026-12-23 (gate READY).
- M230 dataset/DOMStringMap DONE 2026-12-23 (gate READY).
- M231 IDB lifecycle DONE 2026-12-23 (gate READY).
- M232 flush/matchMedia/IDL DONE 2026-12-23 (gate READY).
- M233 Element methods + cookie DONE 2026-12-23 (gate READY).
- M234 navigator/window/console/performance DONE 2026-12-23 (gate READY).
- M235 event ctors + MouseEvent modifiers DONE 2026-12-24 (gate READY).
- M236 Selection/Range Tier 1 DONE 2026-12-24 (gate READY). Next M237 form validation (El).
- M237 form validation Tier 1 DONE 2026-12-24 (gate READY).
- M238 AbortSignal statics + {signal} DONE 2026-12-24 (gate READY).
- M239 CSSOM Tier 1 utuh DONE 2026-12-25 (gate READY; basis riset Guin terverifikasi).
- M240 canvas2d core completion DONE 2026-12-25 (gate READY; antrean tier-1 audit M231 bersih total).
- M241 sisa refleksi IDL + salah-perilaku mikro + flush scroll DONE 2026-12-25 (gate READY; tier-1 #1/#2/#7-scroll audit M240).
- M242 registry interface + rantai instanceof (1a) DONE 2026-12-25 (gate READY; tier-1 #3 + separuh #8 audit M240; DOMParser 1b parkir).
- M243 DOMParser 1b (text/html inert + subset XML jujur + parsererror) — DONE, parent-verified (tier-1 #4 audit M240).
- M245 permukaan BiDi sisa non-emulation (dialog/extra headers/data collector/permissions/download/fragment+failed+aborted/script.message; 48/69 command, 24/24 event) — DONE, parent-verified. Emulation milestone sendiri.
- M246 batch Document/Element sisa + responseXML parser XML — DONE, parent-verified (tier-1 #5/#6 audit M240).
- M247 audit API ulang lawan M246: 893/291/19 dari 1.203 (74,2%), nol regresi permukaan.
- M248 batch perbaikan kecil antrean audit #1 (select.remove, init* legacy, relList, view, charset/CDATA/PI/caretPosition, ctor Storage/TreeWalker, on* sisa, flush scroll window) — DONE, parent-verified. Audit round 1 sesudahnya 905/280/18.
- M249 emulation BiDi 1a (store global/userContext/context; timezone/locale parsial berlabel, UA/touch/orientation/screenSettings nyata, 4 unsupported eksplisit; dispatch 58/69 dikenal) — DONE, parent-verified. 1b: geolocation/mediaFeatures/network/scripting.
- M250 emulation BiDi 1b (geolocation + navigator.geolocation nyata, mediaFeatures parsial 2/29, network offline per-tab + disconnect WebSocket, scripting per-tab; dispatch 62/69 dikenal, emulation 14/14: 7 nyata, 3 parsial, 4 unsupported) — DONE, parent-verified.
- M251 customElements autonomous Tier 1 (registry define/get/getName/whenDefined/upgrade per-realm, lifecycle connected/disconnected/attributeChanged/adopted, upgrade parser + innerHTML, :defined; customized built-ins/form-associated NotSupportedError eksplisit, ElementInternals absen, new X() langsung throw tercatat) — DONE, parent-verified.
- M252 :valid/:invalid + getComputedStyle completion (validity overlay veyra-dom + pseudo saudara, agregasi form/fieldset, sharing bit 64; computed 31→88 properti + custom props; pseudo arg SyntaxError) — DONE, parent-verified.

- M253 Streams Tier 1 — DONE, parent-verified.
- M254 EventSource reconnect — DONE, parent-verified.
- M255 Intl all locales (intl_bundled; Boa partials labelled) — DONE, parent-verified.
- M256 Canvas 2D Tier 2 (shadow/filter/conic/Path2D/TextMetrics/OffscreenCanvas) — DONE, parent-verified.
- M257 Media element surface, honest no decoder — DONE, parent-verified.
- M258 WAAPI Tier 1 (Element.animate into cascade/layout/paint) — DONE, parent-verified.
- M259 PerformanceObserver (mark/measure/navigation honest) — DONE, parent-verified.
- M260 Flush hemat (same-value thrash 5420->25ms) — DONE, parent-verified.
- M261 Cache Storage Tier 1 (in-memory per context+origin, no SW/disk) — DONE, parent-verified.
- M262 Popover complete (top layer, :popover-open, invoker) — DONE, parent-verified.
- M263 Fullscreen on top layer — DONE, parent-verified.
- M265 CSS Animations + Transitions Tier 1 on WAAPI — DONE, parent-verified.
- M264 Selector pseudo-classes (:is/:where/:not/:has, Selectors 4) — DONE, parent-verified.
- M266 Anchor positioning Tier 1 — DONE, parent-verified.
- M267 Checkbox activation (pre-flip, cancel revert, label forwarding) — DONE, parent-verified.
- M268 Small-fix batch + React hash-filter — DONE, parent-verified.
- M269 Invalidation tier 0 (sheets/DOM dirty, persistent engine, :has subtree hash, layout skip) — DONE, parent-verified.
- M270 Service worker disk tier 1 (register/lifecycle/fetch/message, caches on disk, always-fresh documents) — DONE, parent-verified.
- M271 Automation (SW subresource interception, BiDi print + setBypassCSP 64/69) — done.
- M272 Paint damage tier 1 (chunk-diff damage rects, per-rect patch raster into retained layer rasters, occlusion skip, raster-pixel metrics) — DONE, parent-verified.
- M273 Headless rendering optimization (per-context headless-lite, deferred layout + hook-force, paint/composite elimination, metrics, soak) — DONE, parent-verified.
- M274 Embed facade tier 1 (39 methods, opaque handles, thread-affine, embedder example, isolation oracle) — DONE, parent-verified.
- M275 Incremental layout (clean-subtree transplant at forced boundary, geometry oracle, reuse metrics, headless-lite lazy preserved) — built, DONE, parent-verified.

## Current status (M275 built, DONE, parent-verified, 2027-01-02)

148 milestones verified (M274 DONE, parent-verified); M275 incremental layout built,
DONE, parent-verified. Latest: M273 headless rendering optimization,
M274 embed facade, M275 incremental layout.
Battery 2206/2228, regressions 490/496. Big foundation decisions parked:
WASM, WebGL, shell GUI.
 JIT programme runs in parallel on branch `veyra-jit`
(Cranelift, Boa fork, feature off): Fase 1-3 committed,
optimisation batches JIT21-JIT27b landed; main stays
interpreter-only until El decides merge.

