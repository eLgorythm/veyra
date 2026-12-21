# Parser Benchmarks

Measured 2026-11-06 with `veyra bench` (release build, `cargo build
--release -p veyra-cli`).

- Machine: Linux x86_64, 4 CPU cores, ~7.7 GiB RAM (sandbox VM).
- Toolchain: rustc 1.99.1.
- Method: `parse_document` (tokenize + tree build, no serialization),
  3 warmup runs, median of 7 runs.
- Inputs: deterministic generated article markup (`<article>` with
  heading, paragraph, bold/link, list); small is the `basic.html`
  fixture.

| Size | Input bytes | Median | Throughput | Nodes |
|---|---|---|---|---|
| small | 402 | 0.06 ms | 7.24 MB/s | 40 |
| medium | 67,014 | 9.11 ms | 7.36 MB/s | 7,207 |
| large | 2,027,464 | 320.89 ms | 6.32 MB/s | 216,007 |

## Reading the numbers

- Throughput is roughly flat at **6–7 MB/s** across sizes. This is a
  first baseline, not a performance claim: the parser allocates an
  `Rc<RefCell<Node>>` per node, scans the open-elements stack per
  token for scope checks, and walks parent chains for the depth cap.
  A production HTML parser is typically 10–20× faster.
- The slight drop from small to large (7.24 → 6.32 MB/s) is
  consistent with allocator/cache pressure on large trees, not with
  algorithmic blowup: parsing time scales linearly with input size
  (2 MB in ~0.32 s).
- Adversarial inputs (see `veyra fuzz` and the unit test
  `adversarial_inputs_complete`): 100k nested `<div>` completes in
  ~6.6 s release (~48 s debug — unoptimized builds pay for the
  per-token stack scans); 1 MB attribute, 100k bare `&`, and 10k
  unclosed tags all complete without panic or hang.
- Fuzzing: 25,000 mutation-fuzz iterations (two seeds) with
  **0 panics**; slowest single iteration 51 ms.

## What would make it faster (future work, not M2)

- Avoid `tag_name_lower()` allocations in stack scans (done for the
  hot paths: `tag_eq_ignore_case`); the remaining cost is
  `RefCell` borrows + `Rc` reference counting per node.
- Intern tag names / use a node arena instead of `Rc<RefCell<Node>>`.
- Only after profiling: the 6–7 MB/s baseline is fast enough for the
  M2 CSS/layout work, where correctness dominates.

## CSS benchmarks (Milestone 2, 2026-11-06)

Measured with `veyra bench` (release build), same machine as above.
Method: median of 7 runs, 3 warmups. CSS input: 200 repetitions of
`div.itemN { color: #xxxxxx; margin: 1px 2px; font-size: 14px; }
p:nth-child(2n+1) { font-weight: bold; } a[href^="https"] { color: blue; }
@media screen { .wrap { display: block; } }` (36,890 bytes, 800 rules).
Style-compute input: that sheet + a document with 204 elements.

| Bench | Input bytes | Median | Throughput | Units |
|---|---|---|---|---|
| css-tokenize | 36,890 | 0.96 ms | 38.47 MB/s | 16,801 tokens |
| css-parse | 36,890 | 3.61 ms | 10.21 MB/s | 800 rules |
| selector-parse | 78 | <0.01 ms | — | 3 selectors |
| style-compute | 42,933 | 107.53 ms | 0.40 MB/s | 204 elements |

Style computation is the slowest part and is **not** optimised in M2:
every `compute()` re-matches every rule against every element with no
rule indexing and no incremental recomputation. That is the recorded
baseline; rule indexing and dirty-subtree recomputation are Phase 2
follow-ups after profiling.

HTML parser re-measured in the same run (same inputs as M1):

| Size | Input bytes | Median | Throughput | Nodes |
|---|---|---|---|---|
| small | 402 | 0.03 ms | 13.30 MB/s | 40 |
| medium | 67,014 | 4.60 ms | 14.56 MB/s | 7,207 |
| large | 2,027,464 | 185.83 ms | 10.91 MB/s | 216,007 |

This is faster than the M1 run (6–7 MB/s). The HTML parser code did
not change; the difference is run-to-run variance on the shared
sandbox VM and is recorded as measured, not as an improvement claim.

## Layout benchmarks (Milestone 3, 2026-11-06)

Measured with `veyra bench` (release build), same machine as above.
Method: median of 7 runs, 3 warmups. Times `layout_document` (tree
build + layout passes) with `FallbackMeasurer`; parse + style are done
once beforehand and not timed.

| Bench | Input bytes | Median | Layout nodes |
|---|---|---|---|
| layout-100 | 1,103 | 0.93 ms | 114 |
| layout-1000 | 10,424 | 9.49 ms | 1,122 |
| layout-10000 | 104,264 | 105.81 ms | 11,202 |
| layout-deep (200 nested divs) | 6,262 | 2.76 ms | 203 |
| layout-wide (1,000 siblings) | 62,946 | 17.06 ms | 2,002 |
| layout-inline (5,000 words) | 43,977 | 3.89 ms | 4 |
| layout-block (article markup) | 67,014 | 69.18 ms | 7,202 |

Reading the numbers:

- Roughly linear in node count (~9–10 µs/node for block-heavy
  documents). The remaining per-node cost is dominated by
  `ComputedStyle` hashing/cloning: one `ComputedStyle` clone costs
  ~12 µs in a microbenchmark (52 properties, `HashMap` + `String`
  clones), and the tree build clones a style per element.
- **Inline layout was 13× faster after one fix:** the first
  measurement had layout-inline at **50.04 ms** because every inline
  atom cloned a whole `ComputedStyle`. Atoms now store only the font
  family string (the only style datum the inline pass reads);
  layout-inline is **3.89 ms** for the same 5,000 words. The
  10,000-node case improved 171.24 → 105.81 ms from the same change.
- `layout-deep` did **not** improve (2.76 ms, ~14 µs/node — the worst
  per-node in the suite): margin-collapse effective-margin walks and
  `compute_overflow`'s subtree unions are O(depth²) in the worst
  case for deeply nested trees. Known scaling note, not optimised in
  M3 (the plan says: design for incremental reflow, no premature
  optimisation).
- Style computation (M2, unchanged) is still the slowest pipeline
  stage at 94.31 ms / 204 elements / 800 rules in this run; layout
  never recomputes styles — `LayoutEngine` consumes the `StyleMap`
  once per pass and caches on doc pointer + style version + viewport.
  (Style-compute was 107.53 ms in the M2 run; the difference is
  run-to-run variance on the shared sandbox VM.)

## Fuzzing (M3)

- Layout: `veyra layout-fuzz --iterations 2000` — 2,000 iterations,
  **0 panics**, slowest iteration 17,017 µs (#1548).
- CSS (re-run for M3): `veyra css-fuzz --iterations 1000` — 1,000
  iterations, 0 panics, slowest 12,866 µs (#203).
- HTML (re-run for M3): `veyra fuzz --iterations 1000` — 1,000
  iterations, 0 panics, slowest 1,977 µs (#578).

## Paint benchmarks (Milestone 4, 2026-11-06)

Measured with `veyra bench` (release build), same machine as above.
Method: median of 7 runs, 3 warmups. Display-list build times
`build_display_list` from a pre-built layout tree (parse + style +
layout done once beforehand, not timed). Rasterize reuses one
`TinySkiaRasterizer` across iterations (fonts resolved once and
cached), so it measures rasterization, not font loading; output is an
800×600 RGBA pixmap (1,920,000 bytes).

| Bench | paint-list | Rasterize | Nodes | Items |
|---|---|---|---|---|
| paint-100 | 0.12 ms | 3.78 ms | 114 | 85 |
| paint-1000 | 1.38 ms | 9.81 ms | 1,122 | 841 |
| paint-10000 | 28.46 ms | 71.74 ms | 11,202 | 8,401 |
| paint-inline (5,000 words) | 3.26 ms | 80.59 ms | 4 | 5,001 |
| paint-block (1,000 divs) | 3.10 ms | 17.75 ms | 2,002 | 2,001 |

Reading the numbers:

- Display-list build is ~2.5 µs/node for block-heavy input. The
  inline case is fast per item (5,001 items in 3.26 ms) because
  fragments share the container style lookup.
- Rasterize is dominated by text: paint-inline (5,001 text items)
  takes 80.59 ms — every glyph is rasterized by fontdue and drawn
  with its own `draw_pixmap`; there is **no glyph bitmap cache**.
  Block-heavy rasterize is 17.75 ms for 2,001 items.
- The first bench run created a fresh `TinySkiaRasterizer` per timed
  iteration (re-reading/parsing DejaVu from disk each time) and
  reported 40–116 ms; that measured font loading, not rasterization,
  so the bench was fixed to reuse one rasterizer. Both runs are
  recorded in `docs/PAINT_EVALUATION.md` §4; the table above is the
  fixed run.

## Fuzzing (M4)

- Paint: `veyra paint-fuzz --iterations 2000` — 2,000 iterations,
  **0 panics**, slowest iteration 77,288 µs (#775, a duplicated-input
  case with heavy rasterization).
- Layout (re-run for M4): `veyra layout-fuzz --iterations 1000` —
  1,000 iterations, 0 panics, slowest 2,591 µs (#356).
- CSS (re-run for M4): `veyra css-fuzz --iterations 1000` — 1,000
  iterations, 0 panics, slowest 767 µs (#0).
- HTML (re-run for M4): `veyra fuzz --iterations 1000` — 1,000
  iterations, 0 panics, slowest 391 µs (#578).

## Compositor benchmarks (Milestone 5, 2026-11-06/07)

Measured with `veyra bench` (release build), same machine as above.
Method: median of 7 runs, 3 warmups. Composite = `mark_compositor_dirty()`
+ `composite_now()` on the article-markup docs (parse + style + layout
done once beforehand; the frame includes layer rebuild, re-rasterize,
and blit — one root layer, no opacity/transform/clip groups, so these
measure one big layer raster + blit). Scroll = `scroll_node` +
`composite_now()` on generated scrollable docs (one 400×300
`overflow:hidden` div with N 20 px alternating rows, same three sizes);
`rasterized_layers` is reported alongside to prove scrolls never
re-rasterize. Damage = `take_damage` on 1,000 deterministic rects.

| Bench | Median | Layers | Rasterized |
|---|---|---|---|
| composite-100 | 15.26 ms | 1 | 1 |
| composite-1000 | 20.81 ms | 1 | 1 |
| composite-10000 | 78.65 ms | 1 | 1 |
| scroll-100 | 20.14 ms | 1 | **0** |
| scroll-1000 | 54.07 ms | 1 | **0** |
| scroll-10000 | 526.90 ms | 1 | **0** |
| damage-1000 | 1.05 ms | — | 1,000 rects → 1 rect |

Reading the numbers:

- The core M5 claim holds at every size: scroll frames re-rasterize
  nothing (`rasterized_layers = 0`). But scroll cost scales with
  total scrollable content, not viewport size: the software backend
  converts each layer's whole cached raster to a tiny-skia pixmap
  on every blit (no cropping/tiling). scroll-10000's content is
  200,000 px tall (a 400×200,000 raster, ~320 MB), hence 526.90 ms
  per scroll frame. Tiling / crop-to-visible is future work.
- Damage coalescing is cheap: 1,000 rects → 1 rect in 1.05 ms.
  Damage is advisory in M5, though — backends composite the full
  frame; the coalesced rect is reported, not used to skip blits.

## Fuzzing (M5)

- Compositor: `veyra composite-fuzz --iterations 2000` — 2,000
  iterations, **0 panics**, slowest iteration 2,363,053 µs (#1887).
  The run took ~32 minutes wall time in debug mode: each iteration
  runs two full rasterizations (800×600 `composite_now` + 400×300
  `composite_png`) with debug-mode tiny-skia, and the M4 rasterizer
  rebuilds a full-size clip mask per glyph, so mutated docs with
  much text are slow. That is debug-mode slowness in pre-existing
  M4 code, not a hang (process stayed at ~100% CPU on one thread,
  ~27 MB RSS, flat memory the whole time).
- Paint (re-run for M5): `veyra paint-fuzz --iterations 1000` —
  1,000 iterations, 0 panics, slowest 2,053,771 µs (#451) — same
  slowest-iteration scale as composite-fuzz, so the effect is not
  compositor-specific. (M4's 2,000-iteration run reported slowest
  77,288 µs; different slowest case, same seed, honest current
  measurement.)
- Layout (re-run for M5): `veyra layout-fuzz --iterations 1000` —
  1,000 iterations, 0 panics, slowest 18,846 µs (#82).

## Networking benchmarks (Milestone 6, 2026-11-07)

Measured with `veyra bench` (release build), same machine as above.
Method: median of 7 runs, 3 warmups, against a local HTTP server on
`127.0.0.1` (a tiny `std::net` server in the bench process). Local
numbers are a floor, not internet performance. Cold fetch uses a
fresh `HyperClient` per iteration (includes runtime creation);
cached fetch reuses one client (cache hit after warmup);
redirect-3 follows `/r3 → /r2 → /r1 → /ok-nocache` (all
`no-store`, so the chain is re-followed every iteration); body-1mib
fetches a 1 MiB `no-store` body.

| Bench | Median | Notes |
|---|---|---|
| net-cold | 0.08 ms | fresh client + runtime per iteration |
| net-cached | 0.00 ms | `from_cache=true` |
| net-redirect | 0.11 ms | 3 redirects + final fetch |
| net-1mib | 0.37 ms | 2,825.22 MB/s, 1,048,602 bytes |

Reading the numbers:

- Loopback fetch cost is dominated by nothing measurable at this
  scale: even a cold fetch (new runtime, new connection) is
  ~0.1 ms. The numbers say the client is not the bottleneck for
  local content; real pages will be dominated by DNS/TLS/transfer
  and by style computation (M2 baseline 107.53 ms / 204 elements /
  800 rules, paid once per page load).
- The 1 MiB throughput varies run to run on the shared sandbox VM
  (0.37–0.75 ms across three runs, 1,403–2,825 MB/s); the table
  shows the final run. It is a loopback number either way.
- The first bench run reported `net-redirect` at **41.03 ms**
  while cold fetch was 0.14 ms. That was the bench's own server,
  not the client: two small writes + Nagle/delayed-ACK on loopback.
  A Python redirect server proved the client fast (3-redirect
  fetch ~5 ms wall including process startup), so the bench server
  was fixed to one combined write + `TCP_NODELAY` and the redirect
  bench now reads 0.11–0.16 ms. The wrong number was never reported
  as a result; see `docs/NETWORKING_EVALUATION.md` §7.9.

## Fuzzing (M6)

- Networking: `veyra net-fuzz --iterations 2000` — 2,000
  iterations, **0 panics**, 2.19 s wall, slowest iteration
  2,378 µs (#1045). A re-run after the final build: 2,000
  iterations, 0 panics, slowest 5,235 µs (#648).
- Compositor (re-run for M6, release binary, 100 iterations):
  0 panics, slowest 64,608 µs (#13).
- Paint (re-run for M6, release binary, 100 iterations):
  0 panics, slowest 40,555 µs (#87).

## JavaScript benchmarks (Milestone 7, 2026-11-07)

Release build, median of 7, `veyra bench` JS section. Boa has no
JIT, so the 1e6-iteration loop is slow — reported honestly, not
tuned.

| Bench | Median |
| --- | --- |
| `js` context-create (includes `install_globals` + prototypes) | 0.80 ms |
| `js` trivial-eval (`1+2`, fresh runtime per run, through `BoaRuntime::eval`) | 30.59 µs |
| `js` loop-1e6 (`let s=0; for(let i=0;i<1000000;i++){s+=i;} s`) | 245.28 ms |
| `js` scripts-10 (load + run, 10 inline scripts) | 1.96 ms |
| `js` mutate-100 (100 `appendChild` + `composite_now`) | 81.28 ms |

Spike reference (warmed context, `Context::eval` directly):
Context creation 799 µs, trivial eval 8 µs (release, median of 7).
The bench's trivial-eval is higher because it creates a fresh
runtime per timed run and goes through the `BoaRuntime` wrapper
(`boa_to_host` + staging drain) plus first-eval costs in a fresh
context. Both numbers are real; the methodology differs.

Non-JS sections were re-run in the same session and differ from
the M6 table (e.g. style-compute 208.13 ms vs 107.53 ms,
layout-10000 175.55 ms vs 105.81 ms, composite-10000 167.76 ms vs
78.65 ms, scroll-10000 1,023.78 ms vs 526.90 ms). Numbers vary run
to run on the shared sandbox VM (already recorded for M6); the M6
table above was left untouched and only this JS section was added.

## Resource benchmarks (Milestone 8, 2026-11-07)

Measured with `veyra bench` (release build), same machine as
above. Method: median of 7 runs, 3 warmups, against a local HTTP
server on `127.0.0.1` (a tiny `std::net` server in the bench
process). Local numbers are a floor, not internet performance.
Page: 1 stylesheet + 1 script + 8 images (100×100 PNG, 789 B
each). Cold page load uses a fresh `Engine` (fresh client +
caches) per iteration; warm reuses one engine (HTTP cache +
image cache warm). Image decode uses embedded gradient fixtures
(PNG 100×100 / 1000×1000, JPEG same sizes).

| Bench | Median | Notes |
| --- | --- | --- |
| res page-cold | 4.62 ms | fresh engine, 10 subresources |
| res page-warm | 2.89 ms | same engine, caches warm |
| res png-decode-100 | 0.11 ms | 100×100 PNG |
| res png-decode-1000 | 3.49 ms | 1000×1000 PNG |
| res jpeg-decode-100 | 0.11 ms | 100×100 JPEG |
| res jpeg-decode-1000 | 5.32 ms | 1000×1000 JPEG |
| res fetch-roundtrip | 1.92 ms | fresh engine, async IIFE fetches `/data.json`, `tick_js` drains |
| res page-external-js | 4.36 ms | cold, 10 subresources |
| res page-inline-js | 1.46 ms | cold, same page, inline script, no subresources |

Reading the numbers: the external-js vs inline-js gap (~2.9 ms)
is the whole subresource pipeline (cold fetch + parse + decode
for 1 stylesheet + 8 images), not the script fetch alone. The
honest comparison is page-cold (4.62 ms) vs page-inline-js
(1.46 ms): subresources cost ~3.2 ms cold on loopback for this
page.

## Fuzzing (M7)

- JavaScript: `veyra js-fuzz --iterations 2000` (release binary)
  — 2,000 random JS expressions into `eval` + 2,000 random
  DOM-operation scripts on a harness document, **0 panics**,
  12.97 s wall. Slowest iteration 1,120,230 µs (#1703, part b) —
  a `boa_gc` full-collection sweep, not the script (mechanism
  verified in `boa_gc` 0.22 source: thread-local heap shared by
  all `Context`s; see `docs/JS_EVALUATION.md` §7). Slow
  iterations (>100 ms) are printed with their source by the
  fuzzer. Two earlier runs on the same seed: 0 panics, slowest
  1,523,757 µs and 1,075,664 µs.
- Networking (re-run for M7, release binary, 100 iterations):
  0 panics, slowest 2,614 µs (#23).
- Compositor (re-run for M7, release binary, 100 iterations):
  0 panics, slowest 262,708 µs (#51).

## Fuzzing (M8)

- Resource loader: `veyra resource-fuzz --iterations 2000`
  (release binary) — 2,000 random HTML documents into
  `collect_resources` + 2,000 random status/content-type/body
  triples via a stub client into `ResourceLoader::fetch`,
  **0 panics**, slowest 7,785 µs (#318).
- Image decoder: `veyra image-fuzz --iterations 2000` (release
  binary) — 2,000 random byte strings into `decode_image` +
  2,000 random `data:` URLs into `decode_data_image`, **0
  panics**, slowest 13,008 µs (#92).
- Regression re-runs (release binary, 100 iterations each):
  js-fuzz 0 panics (slowest 32,095 µs, #57), net-fuzz 0 panics
  (slowest 1,461 µs, #0), composite-fuzz 0 panics (slowest
  116,335 µs, #13).

## Layout benchmarks (Milestone 9, 2026-11-07)

Measured with `veyra bench` (release build), same machine as
above. Method: median of 7 runs. Times `layout_document` (tree
build + layout passes) with `FallbackMeasurer`; parse + style
are done once beforehand and not timed.

| Bench | Input bytes | Median | Layout nodes |
|---|---|---|---|
| layout-100 | 1,103 | 1.39 ms | 114 |
| layout-1000 | 10,424 | 14.72 ms | 1,122 |
| layout-10000 | 104,264 | 143.87 ms | 11,202 |
| layout-deep (200 nested divs) | 6,262 | 3.59 ms | 203 |
| layout-wide (1,000 siblings) | 62,946 | 22.23 ms | 2,002 |
| layout-inline (5,000 words) | 43,977 | 4.27 ms | 4 |
| layout-block (article markup) | 67,014 | 91.77 ms | 7,202 |
| layout-flex100 (100 items, wrap) | 6,987 | 2.11 ms | 203 |
| layout-grid10x10 | 3,944 | 3.95 ms | 203 |
| layout-flex-in-grid | 1,991 | 1.81 ms | 84 |

Reading the numbers:

- **Honest slowdown vs M3:** every shared bench is ~1.3–1.5×
  slower than the M3 numbers on the same inputs (layout-1000
  9.49 → 14.72 ms, layout-10000 105.81 → 143.87 ms,
  layout-block 69.18 → 91.77 ms). The medians are of 7 runs
  each and the gap is consistent across all seven shared
  benches, so this is not run-to-run VM variance. Likely cause
  (inference, not profiled): baseline probes clone a subtree
  and run a probe layout per flex item (`clone_for_measure` in
  `flex.rs`), plus the extra grid/flex passes in tree build.
  M9 is a correctness milestone; the slowdown is recorded here
  rather than hidden. Profiling and any fix belong to a later
  performance pass.
- The three new M9 benches (flex-100, grid-10x10,
  flex-in-grid) are all under 4 ms for ~200 nodes.

## Fuzzing (M9)

- Layout: `veyra layout-fuzz --iterations 2000` (release
  binary) — 2,000 mutated HTML documents into parse → style →
  layout with invariant checks (finite geometry, flex
  containment, determinism), **0 panics**, slowest 21,081 µs
  (#1509). During M9 verification the fuzzer found a real §9.4
  bug (baseline line cross size 38.4px instead of 51.2px,
  4 cases, same root cause); fixed in `flex.rs`, crash repros
  removed, same seed now passes all 2,000 iterations.
- Regression re-runs (release binary, 100 iterations each):
  js-fuzz 0 panics (200 iters, slowest 35,512 µs, #57),
  composite-fuzz 0 panics (slowest 100,956 µs, #13),
  resource-fuzz 0 panics (200 iters, slowest 7,490 µs, #41),
  image-fuzz 0 panics (200 iters, slowest 136 µs, #0),
  net-fuzz 0 panics (slowest 2,579 µs, #94).

## Module benchmarks (Milestone 10, 2026-11-07)

Measured with `veyra bench` (release build), same machine as
above. Method: median of 7 runs, fresh `Engine` (fresh client
+ caches) per run, local HTTP server on 127.0.0.1 — a floor,
not internet performance. The 10-module graph is a chain
(m0 imports m1 … m9) navigated to via `Engine::navigate`; the
module-page-vs-classic-page pair does the same DOM work (10
scripts incrementing a counter and writing `#t`) once as
inline modules and once as inline classic scripts.

| Bench | Median |
|---|---|
| mod graph-10 (10-module import chain, navigate) | 4.14 ms |
| mod module-tla (module with top-level await) | 1.54 ms |
| mod page-module (10 inline modules) | 2.89 ms |
| mod page-classic (10 inline classic scripts) | 2.65 ms |

Reading the numbers:

- The module page is ~9% slower than the equivalent classic
  page (2.89 vs 2.65 ms) — the parse+link cost of 10 module
  records vs 10 scripts. Small and expected; not a regression
  to chase.
- For comparison, the M8 resource benches on the same run:
  page-cold 4.57 ms, page-warm 2.82 ms, page-external-js
  4.41 ms, page-inline-js 1.54 ms — the 10-module graph
  (4.14 ms) sits in the same range as a cold page with
  external JS.
- JS benches on the same run (median of 7, release):
  context-create 0.68 ms, trivial-eval 20.96 µs, loop-1e6
  167.58 ms, scripts-10 2.06 ms, mutate-100 55.55 ms. These
  differ from the M7 table (e.g. loop-1e6 245.28 ms) — run to
  run variance on the shared sandbox VM, as the doc already
  records; the M7 table is left untouched.

## Fuzzing (M10)

- JS: `veyra js-fuzz --iterations 2000` (release binary) —
  **0 panics / 6,000 iterations** (parts (a) random JS
  expressions, (b) random DOM-operation scripts, (c) random
  module sources into `eval_module` with a canned hook).
  Slowest iteration 1,317,634 µs (#1128, part c) — the known
  `boa_gc` full-collection sweep, not the module (see
  `docs/JS_EVALUATION.md` §7).
- Regression re-runs (release binary, 100 iterations each):
  resource-fuzz 0 panics (200 iters, slowest 21,795 µs, #0),
  image-fuzz 0 panics (200 iters, slowest 140 µs, #28),
  net-fuzz 0 panics (slowest 1,626 µs, #56), composite-fuzz
  0 panics (slowest 97,004 µs, #13).

## Performance benchmarks (Milestone 11, 2026-11-07)

Measured with `veyra bench` (release build, median of 7).
Before: one run at the start of M11; after: median of three
post-fix runs. Fixtures frozen — no fixture changed in M11.
Full analysis, hotspot ranking, and per-fix numbers:
`docs/PERFORMANCE_EVALUATION.md`. VM variance between runs
is large (up to ~1.5× on identical code); the internal
control is that untouched paths (paint rasterize, scroll,
net) show ~1.0× between the same two sessions while every
touched path shows 3–10×.

| Bench | Before | After | Ratio |
|---|---|---|---|
| style-compute (204 el / 800 rules) | 190.53 ms | 19.52 ms | 9.76× |
| layout-100 / 1000 / 10000 | 1.81 / 18.60 / 198.52 ms | 0.52 / 5.05 / 66.24 ms | 3.5× / 3.7× / 3.0× |
| layout-deep / wide / inline / block | 5.61 / 32.72 / 6.79 / 126.10 ms | 2.22 / 9.28 / 6.50 / 40.00 ms | 2.5× / 3.5× / 1.0× / 3.2× |
| layout-flex100 / grid10x10 / flex-in-grid | 3.20 / 5.98 / 2.72 ms | 1.11 / 1.73 / 0.80 ms | 2.9× / 3.5× / 3.4× |
| paint-10000 list / rasterize | 40.13 / 136.15 ms | 32.72 / 136.44 ms | 1.2× / 1.0× |
| composite-10000 | 175.25 ms | 167.64 ms | 1.05× |
| scroll-10000 | 1013.57 ms | 1021.14 ms | 0.99× |
| page-cold / page-warm | 10.23 / 5.19 ms | 6.63 / 3.90 ms | 1.5× / 1.3× |
| mod graph-10 / module-tla | 6.88 / 2.54 ms | 6.20 / 2.29 ms | 1.1× / 1.1× |
| mod page-module / page-classic | 4.52 / 4.04 ms | 3.79 / 3.23 ms | 1.2× / 1.3× |

What changed (all in `docs/PERFORMANCE_EVALUATION.md` §3):
allocation-free structural pseudos (`sibling_position` /
`type_position`), per-pass sibling cache (`MatchContext`),
compiled sheets + rule index (`veyra-style/src/compiled.rs`,
pre-filter only — candidates still tested with the full
matcher in rule order), and shared styles with
`Rc<ComputedStyle>` (tree build moves the `Rc`; the only
mutation, margin collapsing, is copy-on-write via
`Rc::make_mut`). All four M11 plan targets met: style
≥3× (9.76×), layout-1000 ≤ ~10 ms (5.05), layout-10000
≤ ~120 ms (66.24), layout-block ≤ ~75 ms (40.00).
layout-inline did not move (1.04×) — its cost was always
the layout pass (tree 0.01 ms), which M11 never touched;
the layout pass is now the dominant cost and the next
target (§6 of the evaluation doc).

## Fuzzing (M11)

- Layout: `veyra layout-fuzz --iterations 2000` (release
  binary) — **0 panics / 2000 iterations**, slowest
  iteration 9,950 µs (#1509).
- Regression re-runs (release binary): js-fuzz 0 panics /
  300 iterations, resource-fuzz 0 panics / 200, image-fuzz
  0 panics / 200, net-fuzz 0 panics / 100, composite-fuzz
  0 panics / 100.

## Layout benchmarks (Milestone 12 Fase A, 2026-11-07)

Fase A added per-phase exclusive timers to the layout pass
(`probe_stats.rs`: tree-build / layout / block / inline /
margin / flex / grid; `veyra bench --profile` prints the
table) and changed no logic. The bench table is unchanged
within VM variance (see `docs/PERFORMANCE_EVALUATION.md` §7
for the full before/after + the noise analysis — identical
code measured 71.84 / 111.53 / 72.26 ms on layout-10000 across
three runs, so single-run medians vary ±30–65% on this
shared VM).

Per-phase table (release, median of 7, ms/run, exclusive).
Correction (Fase C): probe wall time sits INSIDE the
enclosing flex/grid phase — a suppressed `PhaseTimer`
never pushes, so it never subtracts from its parent; only
the probe COUNTERS are separate. On grid10x10 the grid
phase (1.09 ms/run) includes 0.47 ms/run of probes
(43%); on flex-in-grid the grid phase (0.41) includes
0.29 ms/run (71%). See `PERFORMANCE_EVALUATION.md` §7
for the proof.

| Bench (median) | tree-build | layout | block | inline | margin | flex | grid |
|---|---|---|---|---|---|---|---|
| layout-1000 (5.79 ms) | 1.15 (19%) | 0.01 | 1.02 (17%) | 2.78 (47%) | 0.96 (16%) | 0 | 0 |
| layout-10000 (75.38 ms) | 17.35 (22%) | 0.27 | 14.41 (18%) | 32.94 (42%) | 14.16 (18%) | 0 | 0 |
| layout-block (41.98 ms) | 8.42 (20%) | 0.11 | 7.31 (18%) | 18.38 (44%) | 7.32 (18%) | 0 | 0 |
| layout-inline (6.47 ms) | 0.13 (2%) | 0.00 | 0.15 (2%) | 6.38 (96%) | 0.01 | 0 | 0 |
| layout-wide (10.06 ms) | 1.62 (17%) | 0.02 | 1.94 (20%) | 5.48 (56%) | 0.77 (8%) | 0 | 0 |
| layout-deep (2.32 ms) | 0.36 (16%) | 0.01 | 1.67 (76%) | 0.01 | 0.16 (7%) | 0 | 0 |
| layout-flex100 (1.12 ms) | 0.13 (12%) | 0.00 | 0.04 (3%) | 0.46 (43%) | 0.01 (1%) | 0.44 (41%) | 0 |
| layout-grid10x10 (1.74 ms) | 0.13 (8%) | 0.00 | 0.03 (2%) | 0.45 (27%) | 0.01 | 0 | 1.09 (64%) |
| layout-flex-in-grid (0.82 ms) | 0.06 (8%) | 0.00 | 0.01 (2%) | 0.14 (17%) | 0.01 (1%) | 0.16 (21%) | 0.41 (52%) |

Headline: inline line breaking is the dominant phase
(42–47% of block fixtures, 96% of the inline fixture);
margin collapsing is the surprise #2 (~18% at ~9,100
calls/run on layout-10000, each call re-resolving edges and
recursing down the first/last-child chain). Both are Fase C
candidates; tree build (~20%) and document-level overhead
(~0%) are not.

## Resize + Fase C benchmarks (Milestone 12 Fase C, 2026-11-07)

`veyra bench` (release, median of 7; A/B medians of 3 runs
each) now ends with two Engine-based resize rows: sweep
800→400→800→1200→800 (4 resizes, each `resize` + `layout`)
over a 120-card grid + 12-item flex row + 5 `@media`
breakpoints (1200/800/600/400 px + portrait). `resize-media`
recomputes styles at every breakpoint (4 recomputes/sweep);
`resize-plain` is the same page without `@media`
(layout-only control). Full analysis in
`docs/PERFORMANCE_EVALUATION.md` §8.

| Bench | Before Fase C | After opt 1 (pre-size) | After opt 2 (FxHash) | After opt 3 (probe skip) |
|---|---|---|---|---|
| style-compute | 19.38 ms | 18.52 ms | 17.14 ms | 17.36 ms |
| resize-media (per resize) | 7.56 ms | 6.36 ms | 5.64 ms | **4.56 ms** |
| resize-plain (per resize) | 3.36 ms | 3.16 ms | 2.66 ms | **1.82 ms** |
| layout-grid10x10 | 1.78 ms | — | — | **0.96 ms** |

Combined: media per-resize 7.56 → 4.56 ms (−40%),
style-compute 19.38 → 17.36 ms (−11% in the final runs;
19.57 pre-Fase-A → 17.36), grid10x10 1.78 → 0.96 ms
(−46%). Style recompute per resize ~4.20 → ~2.7 ms.
layout-10000 read 51.84 ms in the final runs vs 67.77 ms
before — reported as VM variance, NOT claimed as a win
(untouched block fixture; documented identical-code
spread ±30–65%).

## Inline allocation benchmarks (Milestone 13, 2026-11-07)

M13 removed per-atom / per-fragment heap allocations in the
inline layout pass (`Rc<str>` text chain + flat frag Vec),
zero logic change. Before = baseline at 443/443 tests,
after = 447/447 (4 new tests). Both runs by the
implementer in one session, median of 7, release, frozen
fixtures. Full analysis in
`docs/INLINE_ALLOC_EVALUATION.md` and
`docs/PERFORMANCE_EVALUATION.md` §9.

| Bench | Before | After | Δ |
|---|---|---|---|
| style-compute | 17.34 ms | 17.45 ms | +0.6% (noise — layout-only change) |
| layout-1000 | 5.08 ms | 4.73 ms | −6.9% |
| layout-10000 | 61.84 ms | 59.20 ms | −4.3% |
| layout-block | 44.94 ms | 37.62 ms | −16.3% |
| resize-media (per resize) | 5.10 ms | 4.63 ms | −9.2% |
| resize-plain (per resize) | 2.26 ms | 1.95 ms | −13.7% |

The `--profile` run is a second independent measurement of
the same fixtures (also median of 7): layout-10000 median
65.02 → 56.48 ms (−13.1%), layout-block 41.33 → 34.23 ms
(−17.1%). The layout-10000 magnitude differs between the
two runs (−4.3% vs −13.1%) — that fixture is documented to
vary ±30–65% between runs on an identical binary, so the
honest reading is "faster, direction consistent across four
measurements", not a precise percentage. layout-block agrees
on magnitude in both runs (−16.3% / −17.1%).

Per-phase (layout-10000, ms/run): inline total 35.28 →
**29.20 (−17.2%)** — segmentation 13.41 → 10.36 (−22.7%),
alignment 8.27 → 6.33 (−23.5%), measurement 5.75 → 5.45
(−5.2%, noise), line-breaking 1.03 → 0.95 (−7.8%,
noise), remainder 6.82 → 6.11 (−10.4%). layout-block:
inline total 21.76 → 18.66 (−14.2%); segmentation 8.20 →
6.49 (−20.9%), alignment 5.13 → 4.23 (−17.5%).

## Fuzzing (M13)

- `veyra layout-fuzz --iterations 2000` (release):
  0 panics.
- Regression fuzz (release): js-fuzz 0/300,
  resource-fuzz 0/200, image-fuzz 0/200, net-fuzz 0/100,
  composite-fuzz 0/100.

## Real-text benchmarks (Milestone 14, 2026-11-07)

M14 adds `veyra bench --real-text` (feature `real-text`):
the layout benches shape with real fonts (`RealFontMeasurer`,
fontdb + rustybuzz, 1,875 faces loaded) instead of the
fallback estimator. **This is a DIFFERENT WORKLOAD — the
absolute ms below are NOT comparable to the Fallback
numbers as before/after.** Only shares are comparable.
Paint / composite / resize benches stay on the fallback
measurer (verified: their numbers match the Fallback run
within noise). Full analysis in
`docs/REALTEXT_EVALUATION.md` and
`docs/PERFORMANCE_EVALUATION.md` §10.

| Bench (real-text) | Median | Measurement phase | Share of phases | Share of inline |
|---|---|---|---|---|
| layout-100 | 8.93 ms | — | — | — |
| layout-1000 | 89.70 ms | — | — | — |
| layout-10000 | 863.23 ms | 783.30 ms/run | **91.4%** | **95.3%** |
| layout-block | 561.55 ms | 511.34 ms/run | **91.4%** | ~95% |
| layout-inline | 316.04 ms | 331.52 ms/run | **97.8%** | ~98% |
| layout-wide | 174.20 ms | — | — | — |
| layout-flex100 | 33.72 ms | — | — | — |
| layout-grid10x10 | 32.82 ms | — | — | — |

Measurer counters, layout-10000 (7 runs): resolve 254,800
calls, 58.30 ms (1.2%, 0.23 µs/call); **face-parse 98,000
calls, 3,560.08 ms (72.6%, 36.3 µs/call)**; shape 98,000
calls, 1,110.80 ms (22.6%, 11.3 µs/call); metrics 156,800
calls, 177.40 ms (3.6%, 1.13 µs/call). Cumulative over all
layout fixtures: face-parse 8,894.92 ms (71.8%),
shape 2,863.19 ms (23.1%), resolve 160.10 ms (1.3%),
metrics 467.11 ms (3.8%). The per-word cost in real-text
mode is ~48 µs (resolve + face re-parse + shape), of which
the `rustybuzz::Face::from_slice` re-parse is three
quarters — it re-parses the font on every word. That is the
M15 target (face cache first, word cache decided by
measurement), NOT the `leaf_path` Path Arena.

Fallback bench before/after the sensor change (B4 proof,
median of 7, release, frozen fixtures): layout-10000
59.69 → 64.39 / 64.73 ms (+7.9% / +8.4% over two repeat
runs); layout-block 36.75 → 40.31 / 43.06 ms. The untouched
parser control moved +19% (medium) and +18% (large) in
one of those runs, so the layout moves sit inside the VM
noise band. The per-phase proof is stronger: old phases
reproduce within ±2% (segmentation 10.75 → 10.71/10.97,
measurement 5.64 → 5.56/5.54, alignment 6.44 → 6.43/6.57).
One run (#1: 71.43 ms, segmentation/measurement ~2×) did
not reproduce and is a slow-VM outlier.

Sub-sensors (Fallback, release, layout-10000, run #3):
margin resolve+walk = 7.30 of 10.14 ms/run margin-attributed
(72.0%); inline remainder 6.15 of 31.78 ms/run inline total
(19.3%) — setup+atomic are only 1.57 ms/run, so the
remainder is nested-timer overhead (~2.2 µs per
`layout_inline` call), not unmeasured work.

## Real-text benchmarks after the face cache (Milestone 15, 2026-11-07)

M15 caches the parsed face (`Box::leak` once per distinct
font file → `Face<'static>`, dedupe by `fontdb::ID`,
metrics off the cached face). Before/after in ONE session
(release, median of 7, frozen fixtures, face_count 1,875);
**real-text is a DIFFERENT WORKLOAD — the absolute ms
below are NOT comparable to the Fallback numbers.** Only
shares are comparable. Full analysis in
`docs/REALTEXT_EVALUATION.md` §10 and
`docs/PERFORMANCE_EVALUATION.md` §11.

| Bench (real-text) | Before | After |
|---|---|---|
| layout-10000 median | 946.63 ms/run | **235.20 ms/run (−75.2%)** |
| layout-10000 measurement | 859.23 ms/run (90.9%) | **168.52 ms/run (71.3%)** |

Measurer counters, layout-10000 (7 runs): face-parse
3,886.90 ms / 98,000 calls (72.2%) → **0 calls / 0.00 ms
in the timed runs** — the parse happens once per font at
first resolve, which is during warmup (counters reset
after warmup); the parse cost is ~36 µs × 2 fonts, paid
once per process, not zero in absolute terms. Shape
1,238.12 ms (23.0%, 12.63 µs/call) → **1,027.72 ms
(93.5%, 10.49 µs/call)** — shape got faster too (hot
tables, −15.4% cumulative). Metrics 191.82 ms (3.6%) →
**15.43 ms (1.4%, −92.0%)** — Part B reads metrics off
the cached face. Leaked font bytes printed by the bench:
**1,468,640 bytes** (DejaVu Sans 759,720 + DejaVu Sans
Bold 708,920, byte-exact). Cumulative over all layout
fixtures: face-parse 9,483.19 ms → **0**; shape
3,111.65 ms → **2,634.06 ms**; metrics 499.70 ms →
**37.65 ms**.

The plan's arithmetic expectation (~230–250 ms/run) LANDED
at 235.20 ms/run. Shape is now 93.5% of the measurer
counters — that FORCES the next milestone: **Word Cache
(M16)**, decided by these numbers exactly as M14 planned.

Fallback bench after M15 (same session): layout-10000
71.35 → 65.19 ms (−8.6%); layout-1000 6.09 → 5.41 ms;
layout-block 40.22 → 41.25 ms. M15 touches only the
real-text path, so these moves are VM noise (same band
as the M14 control run).

## Real-text benchmarks after the word cache (Milestone 16, 2026-11-07)

M16 caches shaped widths per word (`WordKey = (word:
Rc<str>, font_size_bits, face_id: fontdb::ID)`, CAP
16,384 entries, clear-on-full, hit/miss/clear counters
in `MeasurerStats`). Before/after in ONE session
(release, median of 7, frozen fixtures, face_count 1,875);
**real-text is a DIFFERENT WORKLOAD — the absolute ms
below are NOT comparable to the Fallback numbers.** Only
shares are comparable. Full analysis in
`docs/REALTEXT_EVALUATION.md` §11 and
`docs/PERFORMANCE_EVALUATION.md` §12.

| Bench (real-text) | Before | After |
|---|---|---|
| layout-100 median | 2.21 ms/run | **0.70 ms/run (−68%)** |
| layout-1000 median | 21.82 ms/run | **7.02 ms/run (−68%)** |
| layout-10000 median | 239.44 ms/run | **82.91 ms/run (−65.4%)** |
| layout-deep median | 2.09 ms/run | 2.14 ms/run (+2%) |
| layout-wide median | 42.85 ms/run | **14.67 ms/run (−66%)** |
| layout-inline median | 84.85 ms/run | **16.19 ms/run (−81%)** |
| layout-block median | 148.08 ms/run | **50.89 ms/run (−66%)** |
| layout-flex100 median | 7.69 ms/run | **1.61 ms/run (−79%)** |
| layout-grid10x10 median | 7.54 ms/run | **2.17 ms/run (−71%)** |
| layout-flex-in-grid median | 4.85 ms/run | **0.91 ms/run (−81%)** |
| layout-10000 measurement | 170.33 ms/run (71.8%) | **21.88 ms/run (27.0%)** |

Measurer counters, layout-10000 (7 runs): shape 98,000
calls / 1,041.67 ms (93.7%) → **0 calls / 0.00 ms**;
resolve 56.09 ms → 51.96 ms (now 79.2% of the counter
sum); metrics 13.42 ms → 13.67 ms (20.8%). Word-cache:
**98,000 hits / 0 misses, hit rate 100.0%, clears 0**.
Cumulative over all layout fixtures: shape 238,721 calls
/ 2,593.70 ms → **0 calls / 0.00 ms**; word-cache
**238,721 hits / 0 misses, 100.0%, clears 0**; counter
sum 2,770.65 → 171.40 ms. Leaked font bytes unchanged:
1,468,640.

Why the hit rate reads 100.0%: the bench resets counters
AFTER warmup per fixture and the map persists, so warmup
shapes every distinct word once and the timed runs hit
100% — same design as M15's face-parse = 0. The misses
are paid in warmup, not zero in absolute terms. Cold
arithmetic from the fixture vocabularies: layout-10000
≈710 distinct words of 14,000 lookups per run → a single
cold run ≈94.9% (the plan's ~95%); layout-inline 5,000
distinct words of 35,007 lookups over 7 runs → 7 cold
runs ≈85.7% (the plan's ~86%). The plan's arithmetic
expectation (~95–100 ms/run for layout-10000) was BEATEN
at 82.91 ms/run, because the residual shape is 0, not
~7 ms/run. Lookup overhead, inferred from the
measurement-phase gap: ≈65 ns per lookup.

Fallback bench after M16 (same session): layout-10000
66.40 → 70.77 ms (+6.6%); layout-1000 5.28 → 5.29 ms;
layout-inline 7.50 → 7.77 ms; layout-block 40.08 →
59.18 ms — but a re-run in the same session gives
layout-block 38.78 ms (layout-10000 63.06 ms), so the
59.18 is VM noise in that one run: M16 touches only the
real-text path and the default binary does not even
contain the word-cache code.

What is next, forced by these numbers: measurement is
still the largest phase (27.0%), and resolve is now
79.2% of the measurer counters (36,400 calls/run; the
prime suspect is the `to_ascii_lowercase()` String alloc
per `resolve_inner` call, even on hits — unproven until
measured). Next tier: tree-build (14.6%) and
segmentation (13.8%). Real-text layout-10000 (82.91
ms/run) is now only ~1.2–1.3× the Fallback median
(63–71 ms/run), down from ~3.6× at M15.

## Real-text benchmarks after the resolve memo (Milestone 17, 2026-11-07)

M17 profiles `resolve()` first (Fase 1 sub-counters +
scratch micro-benchmark), applies a numeric decision
gate, and only then builds the fix the split chooses:
a 1-entry last-resolve memo (candidate 2 — lookup 63 ns
> key-build 49 ns, and the memo removes both). Before/
after in ONE session where stated (release, median of 7,
frozen fixtures, face_count 1,875); **real-text is a
DIFFERENT WORKLOAD — the absolute ms below are NOT
comparable to the Fallback numbers.** Only shares are
comparable. Full analysis in
`docs/REALTEXT_EVALUATION.md` §12 and
`docs/PERFORMANCE_EVALUATION.md` §13.

Fase 1 split, layout-10000 (7 runs, instrumented):
resolve 156.87 ms total = 22.41 ms/run at 616 ns/call
(pre-F1: 51.96 ms = 7.4 ms/run at 204 ns/call — the two
extra `Instant` pairs add ~412 ns/call, ~8× the plan's
~50 ns estimate; one pair costs ~120–140 ns on this
VM). Key-build 30.81 ms (121 ns/call, 19.6%), lookup
54.30 ms (213 ns/call, 34.6%), residual 71.76 ms
(282 ns/call, 45.7%, MEASURED — outer pair + records +
borrow + `Rc` clone). Gate PASSED under both coherent
readings: true work key+lookup = 112 ns/call = 4.08
ms/run = 54.9% of the real 204 ns/call (≥ 40% ✓,
≥ 2.5 ms/run ✓); sub-counter reading 54.2%, 12.16
ms/run ✓. Micro-benchmark (release, 200,000 iters):
lowercase 48–50 ns, lookup 63–74 ns, instant-pair
122–141 ns, map-hit resolve 530–609 ns, memo-hit
resolve 142.7 ns; components + 2 probe pairs = 478–490
ns vs map-hit 552–609 ns → 0.81–0.87 (the plan's raw
[0.5, 1.5] window on the components sum alone is
unachievable with the F1 timers compiled in — see
`REALTEXT_EVALUATION.md` §12.4.1).

| Bench (real-text) | Before (M16) | After (M17, run 1 / run 2) |
|---|---|---|
| layout-100 median | 0.70 ms/run | **0.68 ms/run** |
| layout-1000 median | 7.02 ms/run | **6.65 ms/run** |
| layout-10000 median | 82.91 / 87.58 ms/run | **77.73 / 76.25 ms/run** |
| layout-deep median | 2.14 ms/run | **2.09 ms/run** |
| layout-wide median | 14.67 ms/run | **12.62 ms/run** |
| layout-inline median | 16.19 ms/run | **13.43 ms/run** |
| layout-block median | 50.89 ms/run | **51.69 ms/run** |
| layout-flex100 median | 1.61 ms/run | **1.46 ms/run** |
| layout-grid10x10 median | 2.17 ms/run | **1.53 ms/run** |
| layout-flex-in-grid median | 0.91 ms/run | **0.85 ms/run** |
| layout-10000 resolve | 7.4 ms/run (204 ns/call) | **3.34 / 3.78 ms/run (91.7 / 104 ns/call)** |
| layout-10000 measurement phase | 21.88 ms/run (27.0%) | **17.59 ms/run (23.3%)** |

Measurer counters, layout-10000 (7 runs): resolve
51.96 ms → **23.36 / 26.49 ms**; resolve-key calls
254,800 → **9,800 (1,400/run, −96.2%)**; resolve-lookup
calls 254,800 → **9,800**; key 0.99 / 0.89 ms, lookup
1.75 / 2.72 ms, residual 20.62 / 22.89 ms (86–88% of
resolve — the residual is now the outer `Instant` pair
+ `record()` + memo check on 254,800 calls, i.e. the
instrumentation itself). **Memo-hit rate 96.2%**
(35,000 of 36,400 calls/run). The 1,400 misses/run are
exactly 2 per paragraph — the fixture's `<b>bold</b>`
weight switch (400 ↔ 700); a 1-entry memo misses on
every switch (a 2-entry memo is a candidate for later,
not built here). Word-cache unchanged: 98,000 hits /
0 misses, 100.0%, clears 0; face-parse 0; shape 0;
leaked font bytes unchanged: 1,468,640. Honesty note on
the measurement phase: it reads 17.59 ms/run but the
measurer counters sum to only 5.45 ms/run (resolve 3.34
+ metrics 2.11) — ~12 ms/run of the phase reading is
`PhaseTimer` overhead on 323,400 call sites + the
word-cache lookup + `measure_text` wrapper, not
measurer work (same lesson as M14's inline remainder).

Fallback bench after M17 (same session): layout-10000
**64.50 ms** (M16 my run: 64.15), layout-1000 5.61,
layout-block 38.40 (M16: 40.20), style-compute 17.89,
resize-media 4.76 ms/resize, resize-plain 2.06
ms/resize — ~unchanged, as required (M17 touches only
the real-text path).

What is next, forced by these numbers: resolve is now
3.34–3.78 ms/run and no longer the story — the measurer
counters sum to 5.45 ms/run. The next tier is the one
M16 already named and M17 did not touch: **tree-build
(11.23 ms/run, 14.9%) and segmentation (11.22 ms/run,
14.8%)**, essentially tied at the top after
measurement's true cost is accounted. Real-text
layout-10000 (76–78 ms/run) is now ~1.2× the Fallback
median (64.50 ms/run).

## Tree-build + segmentation split (Milestone 18, 2026-11-07)

M18 profiles BOTH top phases in one milestone (Fase 1
sub-counters + scratch micro-benchmark), applies a
numeric decision gate PER suspect, and builds NOTHING —
no suspect passes. Before/after in ONE session where
stated (release, median of 7, frozen fixtures,
face_count 1,875); **real-text is a DIFFERENT WORKLOAD
— the absolute ms below are NOT comparable to the
Fallback numbers.** Only shares are comparable. Full
analysis in `docs/PERFORMANCE_EVALUATION.md` §14 and
`docs/REALTEXT_EVALUATION.md` §13.

Baseline BEFORE Fase 1 (this session): Fallback
layout-10000 median **65.95 ms**, tree-build 12.67
ms/run, segmentation 11.62 ms/run; real-text median
**76.92 ms**, tree-build 11.76 ms/run, segmentation
10.98 ms/run. The Fase 1 instrumentation itself inflates
tree-build by ~1.33 ms/run and segmentation by ~1.83
ms/run (78,428 / 68,600 timer sites per 7 runs × ~122
ns/pair) — the tax is measured and reported, not hidden.

Fase 1 split, layout-10000 (7 runs):

| Bucket | Fallback ms/run | Share | Real-text ms/run | Share |
|---|---|---|---|---|
| tree-style-index | 0.88 | 6.3% | 0.93 | 6.4% |
| tree-text-convert | 2.12 | 15.1% | 2.24 | 15.6% |
| tree-children-clone | 0.88 | 6.3% | 0.92 | 6.4% |
| **tree-resid (node assembly)** | **10.12** | **72.3%** | **10.33** | **71.7%** |
| seg-tokenize | 6.54 | 48.6% | 6.93 | 50.8% |
| seg-recursion | 7.63 | 56.7% | 7.61 | 55.7% |
| **seg-resid** | **−0.72** | **−5.4%** | **−0.88** | **−6.5%** |

Counts/run (identical in both modes): text nodes 5,600,
containers 5,602, tag-lowercase 5,602, atoms 14,000,
is-replaced 1,400, placeholder-replace 7,000. The two
modes agree on the split — tree-build is
mode-independent, as expected.

Micro-benchmark unit costs (release, 200,000 iters;
rebuild 100 iters): instant-pair 121.9 ns, lowercase
47.5 ns, string-clone 37.4 ns, `Rc::<str>::from` 49.8
ns, children-`Vec` clone 45.9 ns, path-`Vec` clone 40.6
ns, placeholder 59.5 ns, `style_index` rebuild 0.715 ms.
Cross-check ratios (timer-corrected estimate/bucket):
children-clone **1.14**, style-index **0.83** — both in
[0.5, 1.5], PASSES in release.

Gate decisions (fixable cost, per suspect): text
double-copy 0.21 ms/run (1.7%) FAIL; tag lowercase 0.27
(2.1%) FAIL; style-index 0.88 (6.3%) FAIL; children-clone
0.88 (6.3%) FAIL; un-sized Vecs unmeasured, cannot pass.
**Fase 2 did not run. No fix was built.** The finding:
tree-build's cost is diffuse node assembly (72%
residual), not the named allocs; segmentation shows the
same pattern (M19 candidates priced: atom-path 0.57,
is-replaced 0.07, placeholder 0.42 ms/run — ~8% of
segmentation combined). M19 must profile INSIDE
tokenize/recursion before fixing anything.

After M18 (Fase 1 only, no logic change): Fallback
layout-10000 median 68.99 ms, real-text 82.66 ms — the
increase vs baseline is the instrumentation tax, not a
regression. M11 hashes byte-identical. `cargo test`
453/453; real-text workspace 473/473; no-default 166/166;
real-text paint 40/40; builds 0 warnings.

What is next, forced by these numbers: **M19 = profile the
tree-build residual, fix what the numbers prove** — this
OVERTURNS the line above (the segmentation candidates
total ~1.06 ms/run fixable, below the verifiable bar,
while the tree residual is 10× bigger and unprofiled;
see `PERFORMANCE_EVALUATION.md` §15). The M18 counters
stay as M19's basis.

## Fuzzing (M14)

- `veyra layout-fuzz --iterations 2000` (release,
  Fallback mode): **0 panics** (seed 0x4c41594f20261106,
  slowest iteration 6,974 µs, #1509 — M14; re-run at M18:
  0 panics, slowest 7,170 µs, #1509).

## Tree-build residual split (Milestone 19, 2026-11-07)

M19 profiles the tree-build residual (M18's 72%) with five
new sub-buckets and fixes nothing — every bucket failed its
gate (fixable cost ≥ 10% of tree-build AND ≥ 1.0 ms/run,
both modes). Full analysis in
`PERFORMANCE_EVALUATION.md` §15; real-text tables in
`REALTEXT_EVALUATION.md` §14.

Baseline BEFORE Fase 1, this session (release, median 7,
frozen fixtures): Fallback layout-10000 median 78.66 ms,
tree-build 16.53 ms/run (residual 11.92); real-text median
86.48 ms, tree-build 15.90 ms/run (residual 11.35). This
session runs hotter than M18's — VM variance; before/after
stays within this session.

After Fase 1 (Fallback median 77.89 ms, tree-build 20.06
ms/run; real-text median 91.76 ms, tree-build 21.64
ms/run) — layout-10000:

| Bucket | FB ms/run | FB share | RT ms/run | RT share |
|---|---|---|---|---|
| tree-style-index | 1.02 | 5.1% | 1.00 | 4.6% |
| tree-text-convert | 2.27 | 11.3% | 2.47 | 11.4% |
| tree-children-clone | 0.88 | 4.4% | 0.93 | 4.3% |
| **tree-resid** | **15.89** | **79.2%** | **17.24** | **79.6%** |
| resid-style-lookup-collect | 1.63 | 8.1% | 1.72 | 7.9% |
| resid-style-lookup-build | 0.73 | 3.7% | 0.76 | 3.5% |
| resid-style-resolves | 3.22 | 16.0% | 3.57 | 16.5% |
| resid-node-build | 0.46 | 2.3% | 0.48 | 2.2% |
| resid-wrap | 0.81 | 4.0% | 0.91 | 4.2% |
| **resid-of-resid** | **9.05** | **45.1%** | **9.79** | **45.2%** |

Counts/run: resid-borrow 16,804; resid-node-push 5,601.
Per-call (FB): collect 290 ns, build 130 ns, resolves
575 ns, node-build 82 ns, wrap 145 ns.

Gate decisions (fixable cost): collect FAIL (no fix
removes the collect-site get; the duplicate get is warm
and cheap — dedup saves only ~0.35 ms/run); build FAIL
(~0.35 ms/run, 3.7%); resolves FAIL on fixability
(size passes at 16%, but all four values are used —
no fix exists); node-build FAIL (~0.13 ms/run, 2.3%);
wrap FAIL (fraction of 0.81); resid-of-resid FAIL (no
named fix: ~4.14 ms probe bookkeeping + ~4.9 ms diffuse
untimed work). **Fase 2 did not run. No fix was built.**

Micro-benchmark (release, 200k iters): instant-pair
123.8 ns, subtimer-cycle 177.4 ns, subtimer-in-interval
71.9 ns, fx-get 16.6 ns, map-get 41.1 ns, borrow 7.5 ns,
construct 23.6 ns, font-size 30.5 ns, grow-push 87.1 ns,
sized-push 61.2 ns. Cross-check ratios (estimate/bucket):
collect 0.25, build 0.81, resolves 0.19, node-build 1.17
(five-run ranges: 0.25–0.92, 0.32–0.91, 0.16–0.38,
0.78–1.25). The probe puzzle resolved: the full SubTimer
cycle (177.4 ns) splits into in-interval (71.9 ns, what
lands in a bucket) and bookkeeping outside the interval
(~105.5 ns/timer → ~4.14 ms/run in resid-of-resid).
Tight-loop unit costs are hot-key lower bounds — real
lookups cost 3–6× more (cold keys/styles).

Instrumentation tax (separated from regression):
tree-build FB +3.53 ms/run, RT +5.74 (predicted ~4.97
from 28,012 new timers × ~177 ns; both bracket it).
Medians: FB 78.66 → 77.89, RT 86.48 → 91.76 (other
phases moved within noise). M11 hashes byte-identical.

After M19 (Fase 1 only, no logic change): `cargo test`
455/455; real-text workspace 475/475; no-default 168/168;
real-text paint 40/40; builds 0 warnings. `veyra
layout-fuzz --iterations 2000` (release, Fallback):
**0 panics**, slowest iteration 7,157 µs (#1509).

What is next, forced by these numbers (§15.6): the
layout pass is proven diffuse at the bottom in every
phase — further gains need restructuring, not named
fixes. Named options: (1) segmentation sub-profiling
(the §14 plan, still undone — the only remaining named,
unprofiled chunk); (2) counter restructuring (removes
the ~4.1 ms/run measurement tax from every bench
reading); (3) stop optimizing layout, build DevTools /
shells. Segmentation cleanup (~1.06 ms/run) stays a
fallback, not a milestone.

## Segmentation sub-split (Milestone 20, 2026-11-08)

M20 is the last layout-profiling milestone by design.
It decomposes the segmentation phase from the inside
with two new timed sub-buckets (`seg-char-scan`,
`seg-frames`) and derived estimates for atom-build /
prologue / replace / recur-mech, and fixes nothing —
every bucket failed its gate on FIXABLE cost (≥ 10%
of segmentation AND ≥ 1.0 ms/run, both modes). Full
analysis in `PERFORMANCE_EVALUATION.md` §16;
real-text tables in `REALTEXT_EVALUATION.md` §15.

Baseline BEFORE Fase 1, this session (release, median
7, frozen fixtures): Fallback layout-10000 median
74.09 ms, segmentation 13.30 ms/run (tokenize 6.69,
recursion 7.34, seg-resid −0.73); real-text median
89.82 ms, segmentation 14.23 ms/run (tokenize 6.97,
recursion 8.05, seg-resid −0.79). The before-run
buckets carry the §16.2 probe bug in the split only —
the phase TOTALS are valid; the before tokenize /
recursion split is not (no char-scan timer existed).

After Fase 1 (Fallback median 86.83 ms, real-text
median 89.76 ms) — layout-10000:

| Bucket | FB ms/run | FB share | RT ms/run | RT share |
|---|---|---|---|---|
| **segmentation (phase)** | **16.29** | **100%** | **14.82** | **100%** |
| seg-tokenize (excl. char-scan) | 4.65 | 28.5% | 4.28 | 28.9% |
| seg-recursion | 6.67 | 40.9% | 5.98 | 40.4% |
| seg-char-scan | 3.76 | 23.1% | 3.43 | 23.2% |
| seg-frames | 0.67 | 4.1% | 0.63 | 4.2% |
| **seg-of-seg** | **0.54** | **3.3%** | **0.49** | **3.3%** |

Counts/run: seg-prologue 7,000; seg-atomic-push 0;
placeholder-replace 7,000; atom-path 14,000;
is-replaced 1,400; tag-lower 5,602. Derived
(test-binary session): atom-build-est 0.71,
char-scan-excl 2.98, prologue-est 0.24,
replace-est 0.85, atomic-est 0.06, recur-mech 4.51
ms/run. Shares stable across fixtures (tokenize
26–39%, recursion 30–41%, char-scan 17–34%,
frames 0–4.2%, seg-of-seg 3–11%); layout-inline is
99.8% char-scan (1.78 ms/run, tokenize/recursion
0.01) — the cleanest proof the §16.2 fix works.

Gate decisions (fixable cost): char-scan FAIL
(bucket 23.1% but real scan ~0.09 ms/run —
~39,900 chars × 2.3 ns/char; the 2.98 derived
exclusive is measurement-timer bookkeeping, not
scan work); atom-build FAIL (Path Arena removes
only path.clone, 0.59 ms/run, 4.0% — confirms the
M18 pricing of 0.57); prologue FAIL (0.24, even
100% removal); frames FAIL (0.67, no named fix);
replace FAIL (placeholder part 0.41); recur-mech
FAIL (real loop mechanics ~0.3–0.5 of 4.51, the
rest is bookkeeping); seg-of-seg FAIL (0.54, probe
bookkeeping + gaps); tokenize FAIL (prologue 0.37
of 4.65, the rest is child-timer bookkeeping).
**Fase 2 did not run. No fix was built.**

A real bug in the probe machinery was found and
fixed in Fase 1 (instrumentation only, zero
production-logic change): `SubTimer` nested 3
levels deep double-counted — its drop added the
child's EXCLUSIVE time to the parent, which is
correct at 2 levels but leaks the grandchild at 3+
(`SegCharScan` ⊂ `SegTokenize` ⊂ `SegRecursion`).
The fix propagates children's TOTAL elapsed +
measurement delta (`child_total_nanos` /
`child_meas_nanos`); identical at 1–2 levels, so
all M18/M19 bucket values are unchanged. This
CORRECTS M18's segmentation split (recursion 7.63
was inflated by leaked descendant tokenize) and
supersedes M18 §14.4's explanation of the negative
seg-resid — the leak is (at least part of) the
mechanism. M18's gate decisions are unaffected.

Micro-benchmark (release, 200k iters): instant-pair
128.3 ns, subtimer-cycle 185.2 ns,
subtimer-in-interval 71.8 ns, subtimer-outside
113.4 ns, phasetimer-cycle 183.8 ns,
phasetimer-in-interval 70.4 ns, phasetimer-outside
113.3 ns, font-size 11.9 ns, font-weight 10.1 ns,
va 10.4 ns, family 57.5 ns, tok-prologue 65.8 ns,
mk 50.7 ns, path-clone 42.0 ns, placeholder 58.2 ns,
swap 21.2 ns, frames-unit 40.3 ns, br-check 6.2 ns,
is-replaced 43.2 ns, scan-char 2.3 ns/char. Probe
bookkeeping, whole phase: SubTimer outside 1.91
ms/run (16,800 sites × 113.4 ns) + PhaseTimer
outside [1.43, 5.23] ms/run. Derived real work
sums to ~1.96 ms/run of a ~14.8 ms/run phase —
the buckets are dominated by probe bookkeeping at
the current timer density.

Instrumentation tax (separated from regression):
7,000 new timers/run → predicted ~1.30 ms/run;
observed segmentation FB +2.99, RT +0.59 ms/run;
medians FB +12.74 ms (+17%), RT −0.06 — the two
modes moved differently while shares stayed
identical: pure VM variance across sessions. No
regression (no production logic changed), M11
hashes byte-identical.

After M20 (Fase 1 only, no logic change): `cargo
test` 458/458; real-text workspace 478/478;
no-default 171/171; real-text paint 40/40; builds
0 warnings. `veyra layout-fuzz --iterations 2000`
(release, Fallback): **0 panics**, slowest
iteration 7,538 µs (#1493).

What is next, forced by these numbers (§16.7):
**the layout-profiling arc is CLOSED.** Every
named chunk of the layout pass has been profiled
from the inside and came back diffuse at the
bottom; further gains need RESTRUCTURING, not
named fixes. The next milestone is DevTools /
shells (Phase 6) unless El picks otherwise. Side
candidates recorded, not decided: counter
restructuring, 2-entry memo, Path Arena (~0.57
ms/run), segmentation cleanup floor (~1.06
ms/run total).

## DevTools latency (M21, 2026-11-08)

Measured with `tests/client/latency-bench.mjs` against the
RELEASE binary (`target/release/veyra`), on the same
sandbox VM (Linux x86_64, 4 CPU cores, ~7.7 GiB RAM).
7 server starts; evaluate and screenshot = 49 round-trips
each across the 7 starts. Median of 7 for startup, median
of 49 for the round-trips. Full method + raw data in
`docs/DEVTOOLS_EVALUATION.md` §5.

| Measurement | Median | Notes |
|---|---|---|
| Server startup (spawn → first `/json/version` 200) | **14.29 ms** | 7 starts: 185.36, 16.73, 12.91, 14.29, 15.76, 12.90, 13.05 — the first is a cold-start outlier |
| Evaluate round-trip (`page.evaluate('1+1')` via Playwright) | **2.30 ms** | 49 samples, range 1.79–31.03 ms — the 13–31 ms samples are first-evaluate-per-page outliers; steady state ≈ 2.0–2.6 ms |
| Screenshot round-trip (raw `Page.captureScreenshot`, PNG 800×600) | **28.64 ms** | 49 samples, range 25.84–79.72 ms — dominated by PNG rasterization of the 800×600 fixture |

After M21: `cargo test` 478/478; real-text workspace
498/498; no-default 171/171; real-text paint 40/40;
builds 0 warnings. `veyra layout-fuzz --iterations 2000`
(release, Fallback): **0 panics**, slowest iteration
77,856 µs (#1890).

## BiDi latency (M22, 2026-11-08)

Measured with `crates/veyra-bidi/tests/client/latency-bench.mjs`
against the RELEASE binary (`target/release/veyra`), on the
same sandbox VM (Linux x86_64, 4 CPU cores, ~7.7 GiB RAM).
7 server starts; evaluate and screenshot = 49 round-trips
each across the 7 starts (raw WS, no client library).
Median of 7 for startup, median of 49 for the round-trips.
Full method + raw data in `docs/BIDI_EVALUATION.md` §5.

| Measurement | Median | Notes |
|---|---|---|
| Server startup (spawn → first `session.status` reply) | **23.11 ms** | 7 starts: 60.91, 46.03, 19.28, 43.15, 13.83, 23.11, 13.08 — first starts slower; includes WS handshake + one BiDi round-trip (CDP M21 measured to an HTTP GET instead) |
| Evaluate round-trip (raw `script.evaluate('1+1')`) | **0.89 ms** | 49 samples, range 0.58–5.18 ms |
| Screenshot round-trip (raw `browsingContext.captureScreenshot`, PNG 800×600) | **26.89 ms** | 49 samples, range 23.05–86.58 ms — dominated by PNG rasterization of the 800×600 fixture, same as M21's 28.64 ms |

After M22: `cargo test` **506/506**; real-text workspace
**526/526**; no-default workspace 506/506; real-text paint
40/40; builds 0 warnings. `veyra fuzz --iterations 2000`
(release): **0 panics**, slowest iteration 1,065 µs (#578).

## MutationObserver delivery overhead (M23, 2026-11-08)

Measured with a temporary Rust test (`mo_bench_tmp.rs`,
deleted after measuring) against the RELEASE binary:
10,000× `appendChild` of a new `<div>` on `document.body`,
median of 7 fresh `BoaRuntime`s each, callback a trivial
counter increment (so the number is the ENGINE overhead,
not callback work). Full method + results in
`docs/MUTATION_EVALUATION.md` §5.3.

| Measurement | Median | Notes |
|---|---|---|
| 10,000 appends, NO observer | **2071.59 ms** | runs 2054–2167 ms — dominated by the JS loop + DOM ops themselves |
| 10,000 appends, observer active (`childList: true` on body) + `drain_jobs()` | **2101.57 ms** | runs 2069–2156 ms; exactly ONE delivery (merging works at scale) |
| Ratio | **1.01×** | observer marginal cost ~1.4% (~3 µs/append), far under the 2× note threshold |

After M23: `cargo test` **546/546**; real-text workspace
**566/566**; no-default workspace 546/546; real-text paint
40/40; builds 0 warnings. Layout-fuzz release
(`layout-fuzz --iterations 2000`): **0 panics**, slowest
iteration 8,116 µs (#985).
