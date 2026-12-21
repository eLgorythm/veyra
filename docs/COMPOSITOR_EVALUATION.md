# Compositor Evaluation — Milestone 5 (2026-11-06/07)

Status: done. `cargo test` **207/207 green** (176 M1–M4 baseline
+ 31 new), `cargo build` zero warnings. The compositor is
`crates/veyra-compositor` (layers, damage, scheduler, software
backend) + `Engine::composite*` in `veyra-engine-api` +
`veyra composite` / `veyra composite-fuzz` in the CLI.

## 1. wgpu spike (done FIRST, before any M5 code)

Scratch manifest `/home/hatch/wgpu-spike` (kept outside the repo),
`wgpu = "*"` + `pollster = "0.4"`, rustc 1.99.1:

```text
$ cargo fetch
  Downloaded wgpu v30.0.1 (naga 30.0.1, wgpu-core 30.0.1, wgpu-hal 30.0.1, ash 0.38.0, …)
$ cargo run --offline
force_fallback=false: NO ADAPTER: NotFound { active_backends: Backends(0x0),
  requested_backends: Backends(NOOP | VULKAN | GL | METAL | DX12 | BROWSER_WEBGPU),
  supported_backends: Backends(VULKAN | GL), no_fallback_backends: Backends(0x0),
  no_adapter_backends: Backends(0x0), incompatible_surface_backends: Backends(0x0) }
force_fallback=true: NO ADAPTER: NotFound { (same) }
```

- `wgpu` **30.0.1** resolves and compiles on rustc 1.99.1 (the
  30.x API needed two adjustments in the spike only:
  `Instance::new(InstanceDescriptor::new_without_display_handle())`
  and `RequestAdapterOptions { …, apply_limit_buckets: false }`).
- No adapter exists in this sandbox: `/dev/dri` does not exist, no
  Vulkan/GL driver (`active_backends: 0x0`), and even
  `force_fallback_adapter: true` finds nothing.
- Consequence (per `docs/M5_PLAN.md`): **`WgpuBackend` does NOT
  exist, the `wgpu` feature does NOT exist**, and no `wgpu`
  dependency was added to the workspace. The software backend
  (tiny-skia) is the only presentation backend in M5. A real GPU
  surface belongs to the shell milestone, where a window exists.
  The first spike attempt failed to build only because `/tmp` is a
  512 MB tmpfs and the wgpu build exceeded it (`No space left on
  device` on `libnaga`); the spike was moved to `~/wgpu-spike`
  (home disk) and then built and ran fine — that failure is an
  environment limit, not a wgpu result.

## 2. What was built

### `veyra-paint` (surgical extension only)

- `DisplayItem::translated(dx, dy)` — shifts rects, glyph
  positions and baselines; `PushTransform` matrices are left
  unchanged (applied at blit time); shadow offsets stay relative
  to their rect, which itself is translated.
- `DisplayList::translated(dx, dy, size)` — the same for a whole
  list (the compositor uses it to rasterize one layer in
  layer-local coordinates).
- `DisplayItem::paint_rect()` — smallest rect an item paints
  (text = glyph extents, box-shadow = rect outset by
  offset+spread); used for layer bounds. New tests in
  `display.rs` (2 tests).

### `veyra-compositor` (new crate)

- `layer.rs`: `ScrollState` (clamped offsets, `max_offset` =
  content − viewport floored at 0), `Layer` (id, name, node,
  bounds, items, transform, opacity, clip, scroll, children,
  cached `raster` + `raster_dirty`), `build_layers(list, tree)`.
  Layers come from the display list's Push/Pop markers:
  opacity → layer, non-identity transform → layer (identity
  transforms create NO layer), PushClip matching a scroll
  container (clip rect within 0.01 of a layout node with
  `clip.is_some()` and `overflow_size` exceeding content size)
  → scroll layer, other PushClip → plain clip layer. Empty
  layers (no items, no children) are dropped. Bounds = union of
  item paint rects, clamped to the viewport, expanded by 1 px
  (anti-aliasing bleed).
- `damage.rs`: `DamageTracker` — viewport-intersected rects;
  `take_damage` merges overlapping/touching (within 1 px) rects
  and collapses to one bounding rect past 32 rects.
- `scheduler.rs`: `FrameScheduler` — 16_666 µs budget, driven by
  caller-supplied `Instant`s, no threads/sleeping/vsync.
  `FrameReason` (`Requested`/`Damage`/`Vsync`/`Forced`) records
  why the pending frame was requested.
- `backend.rs`: `CompositorBackend` trait; `SoftwareBackend`
  (feature `skia`): tiny-skia blits of each layer's cached pixmap
  with effective transform (ancestors × own), effective opacity
  (product), clip mask, and scroll offset; `NullBackend` (always
  available): counts calls, returns a blank pixmap.
- `compositor.rs`: `Compositor` — owns layers, damage, scheduler,
  backend, and one `TinySkiaRasterizer`. `set_content` rebuilds
  layers + full damage; `set_scroll` updates the offset and
  damages the clip rect only (no rebuild, no re-rasterization);
  `composite(now)` returns `None` when no frame is due;
  `composite_now()` forces a frame. Rasterization happens in the
  compositor, never in the backend.

### `veyra-engine-api`

Re-exports the compositor types; `Engine` gains `composite()`,
`composite_now()`, `composite_png(w, h)`, `scroll_node(node, x,
y)`, `request_frame()`, `compositor_stats()`,
`mark_compositor_dirty()`, `compositor_backend_name()`,
`compositor_layers()`. `load_html`/`navigate` (via
`mark_style_dirty`) and `mark_layout_dirty`/`mark_paint_dirty`
also mark the compositor dirty — the invalidation chain is
style → layout → paint → composite. The compositor is created
lazily (software backend with `skia`, null backend without);
with no document it builds over an empty list/tree at the engine
viewport and yields a blank frame.

### `veyra-cli`

- `veyra composite <file.html> [--width N] [--height N]
  [--scroll <desc>:<x>,<y>] [--output out.png] [--dump-layers]` —
  `desc` is `tag`, `tag#id`, or `#id`. Prints backend, layer
  count, rasterized layers, damage rects; `--dump-layers` prints
  the layer tree (bounds, opacity, transform, clip, scroll
  offset/max). PNG output needs `skia` (same honest failure as
  `veyra paint` without it).
- `veyra composite-fuzz` — mutates HTML+CSS, runs parse → style
  → layout → paint → composite (+ random scrolls, scheduler
  frame, `composite_png`) under `catch_unwind`.
- `veyra bench` gains compositor sections (full frame, scroll-only,
  damage coalescing).

## 3. Verification (measured 2026-11-06/07)

| Check | Result |
|---|---|
| `cargo build` (workspace) | 0 warnings |
| `cargo test` (workspace, default features) | **207 passed, 0 failed** (176 baseline + 31 new: 2 paint `translated` tests, 24 compositor unit tests, 5 engine-api integration tests in `tests/composite.rs`) |
| `cargo test --features real-text -p veyra-paint` | **37 passed** (lib 6 + display_list 17 + raster 14) |
| `cargo test -p veyra-compositor --no-default-features` | **21 passed** |
| `cargo test -p veyra-engine-api --no-default-features --test composite` | **5 passed** (pixel assertions are `skia`-gated; without `skia` the tests assert blank frames of the right size) |
| `cargo build -p veyra-cli --no-default-features` | 0 errors, 0 warnings |
| `veyra composite-fuzz --iterations 2000` | **2,000 iterations, 0 panics**, slowest 2,363,053 µs (#1887) |
| `veyra paint-fuzz --iterations 1000` (re-run) | **1,000 iterations, 0 panics**, slowest 2,053,771 µs (#451) |
| `veyra layout-fuzz --iterations 1000` (re-run) | **1,000 iterations, 0 panics**, slowest 18,846 µs (#82) |
| `veyra composite` smoke test (see §5) | 400×300 PNG, pixels verified by independent decode |

Notes on the slow fuzz iterations: the composite-fuzz run took
~32 minutes wall time in debug mode. Each iteration runs two
full rasterizations (800×600 `composite_now` + 400×300
`composite_png`) with debug-mode tiny-skia, and the M4
rasterizer rebuilds a full-size clip mask per glyph, so
mutated docs with much text are slow (slowest iteration
2.36 s). That is debug-mode slowness in pre-existing M4 code,
not a hang: the process stayed at ~100% CPU on one thread with
flat memory (~27 MB RSS) the whole time. The paint-fuzz re-run
shows the same slowest-iteration scale (2.05 s), so the effect
is not compositor-specific.

## 4. Benchmarks (release, median of 7, same sandbox VM as M1–M4)

Full frame = `mark_compositor_dirty()` + `composite_now()`
(layer rebuild + re-raster + blit). Scroll-only = `scroll_node`
+ `composite_now()` on the same doc. Damage = `take_damage` on
1,000 deterministic rects.

| Bench | Median | Notes |
|---|---|---|
| composite-100 | 15.26 ms | 1 layer, 1 rasterized |
| composite-1000 | 20.81 ms | 1 layer, 1 rasterized |
| composite-10000 | 78.65 ms | 1 layer, 1 rasterized |
| scroll-100 | 20.14 ms | **0 rasterized** |
| scroll-1000 | 54.07 ms | **0 rasterized** |
| scroll-10000 | 526.90 ms | **0 rasterized** (see §6: full-raster blit cost) |
| damage-1000 | 1.05 ms | 1,000 rects → 1 rect after coalescing |

The article-markup docs produce a single root layer (no
opacity/transform/clip groups), so the composite benches measure
one big layer raster + blit. The scroll benches prove the core
M5 claim — `rasterized_layers = 0` at every size — while also
exposing the blit-cost gap in §6. (For comparison, M4 paint
rasterize on the same docs: 2.91 / 8.50 / 62.95 ms.)

## 5. Smoke test (`veyra composite`, independently decoded PNG)

```text
$ veyra composite /tmp/m5test.html --width 400 --height 300 \
    --scroll div#scroller:0,40 --output /tmp/m5test.png --dump-layers
scrolled `div#scroller` to (0,40)
viewport: 400x300
backend: software (tiny-skia)
layers: 4
rasterized layers this frame: 4
damage: 1 rect(s) (0.0,0.0 400.0x300.0)
#0 root bounds=(-1.0,-1.0 402.0x302.0) items=1 raster=402x302
  #1 scroll:div bounds=(-1.0,-1.0 202.0x162.0) items=2 raster=202x162
     clip=(0.0,0.0 200.0x100.0) scroll offset=(0.0,40.0) max=(0.0,60.0) viewport=200x100
  #2 opacity:0.5 bounds=(-1.0,109.0 62.0x62.0) items=1 raster=62x62
  #3 transform bounds=(-1.0,169.0 62.0x62.0) items=1 raster=62x62
wrote /tmp/m5test.png (5022 bytes)
```

PNG decoded with an independent Python decoder (full
unfiltering incl. Paeth), 400×300:

| Probe | Expected | Measured |
|---|---|---|
| (100,20) — scrolled content y=60 | red | (255,0,0,255) |
| (100,50) — scrolled content y=90 | blue | (0,0,255,255) |
| (30,140) — green 0.5 over white | ~(128,192,128) | (128,192,128,255) |
| (330,200) — purple translated +300x | (128,0,128) | (128,0,128,255) |
| (30,200) — purple's untransformed spot | white | (255,255,255,255) |
| (390,290) — canvas corner | white | (255,255,255,255) |

## 6. Known gaps and limitations (not implemented / partial)

- **No GPU backend.** The wgpu spike found no adapter (§1);
  `WgpuBackend` and the `wgpu` feature do not exist. A GPU
  surface needs a real window (shell milestone).
- **Scroll frames convert the whole layer raster every frame.**
  `SoftwareBackend` converts each layer's cached `Pixmap`
  (straight RGBA) to a tiny-skia pixmap on every blit, with no
  cropping to the visible region and no tiling. Scroll cost
  therefore scales with total scrollable content, not viewport
  size: scroll-10000 (200,000 px tall content, 400×200,000
  raster ≈ 320 MB) takes 526.90 ms per scroll frame despite
  `rasterized_layers = 0`. Tiling / crop-to-visible is future
  work; the numbers above are the honest baseline.
- **Damage is advisory only.** Backends composite the full frame
  in M5; `take_damage` coalescing is implemented and reported in
  `FrameOutput`, but no backend skips undamaged regions yet.
- **Opacity is applied per layer at blit time, not group-isolated.**
  Effective opacity is the product of ancestor opacities. When
  two children of an opacity layer overlap, each is blitted with
  the group opacity separately instead of being rendered into one
  group buffer first. Identical results for non-overlapping
  children; differs on overlap.
- **Clip masks under ancestor transforms are a bbox
  approximation.** Clips are intersected in page space and the
  mask is the bounding box of the transformed clip — exact with
  no ancestor transform active, approximate under rotation.
- **Scroll-layer bounds are NOT viewport-clamped** (deliberate
  deviation from the plan's flat rule — see §7).
- **No incremental repaint beyond dirty flags.** Any content
  change rebuilds all layers and re-rasterizes every layer with
  items; `set_content` always damages the full viewport.
- **No vsync, no threads.** The scheduler is driven by explicit
  instants; a shell must drive it (and own the window).

## 7. Deviations from `docs/M5_PLAN.md` (all deliberate, recorded)

1. **Scroll layers are not clamped to the viewport.** The plan
   states "Layer bounds = union of item rects, clamped to the
   viewport" flatly. Applied literally to a scroll layer, its
   raster would cover only the first viewport of content and
   scrolling further would show blank. Scroll layers keep their
   full content bounds (union of items + 1 px); all other layers
   are clamped as specified.
2. **`present()` records the time the backend finished, not the
   caller's instant.** `Compositor::composite(now)` still takes
   the caller's instant for `begin_frame`, but `present_frame`
   records `Instant::now()` after the backend returns, so the
   frame budget is measured between actual presentations. The
   plan's shape implied recording the passed instant; doing so
   made the first frame's budget elapse *during* its own
   rasterization (the engine-api scheduler test caught this: a
   frame requested right after `composite_now()` was wrongly due).
3. **Feature wiring: `default-features = false` on two path
   dependencies.** A plain path dependency enables the
   dependency's default features, so `veyra-engine-api` built
   with `--no-default-features` still got a `skia` compositor
   (and its tests rasterized). Fixed by
   `veyra-compositor = { …, default-features = false }` in
   `veyra-engine-api` and `veyra-paint = { …,
   default-features = false }` in `veyra-compositor`, with the
   `skia` features re-enabling them explicitly. Behaviour under
   default features is unchanged.
4. **Two small API additions beyond the plan contract** (no
   contract method changed): `Layer::find_mut` (needed by
   `Compositor::set_scroll`) and `FrameScheduler::
   request_frame_reason` / `pending_reason` (so the `FrameReason`
   enum in the contract is actually used; `set_scroll` requests
   with `FrameReason::Damage`).
5. **Bench scroll docs differ from the composite docs.** The plan
   says scroll benches use "the same docs" as the composite
   benches, but the article-markup docs contain no scroll
   container, so scroll benches use generated scrollable docs
   (`gen_scroll_blocks`, one 400×300 `overflow:hidden` div with
   N 20 px rows) at the same three sizes.

## 8. Decisions (see also `docs/ENGINE_DECISIONS.md`)

- **Layer model from display-list markers vs a display tree.**
  The flat list already carries group structure in its Push/Pop
  markers, so layerization is one walk with a stack — no second
  tree to keep in sync with paint. Cost: a layer's items carry no
  node identity, so scroll containers are matched by clip rect
  (within 0.01) against the layout tree, and nested opacity
  groups are per-layer blits rather than group-isolated (§6).
- **Software backend first; wgpu spike-gated.** The spike ran
  before any compositor code and decided the outcome: no adapter
  → no wgpu code at all, rather than a dead `WgpuBackend` stub.
- **Damage limits raster, not blit (M5).** Damage is tracked,
  coalesced, and reported, but the software backend still blits
  the full frame. Skipping undamaged blits needs per-layer dirty
  rects and is deferred, not faked.
- **Scroll offsets never re-rasterize.** The layer raster covers
  the full scrollable content and the backend applies
  `−scroll.offset` at blit time. Verified by
  `rasterized_layers = 0` in unit, integration, and bench tests.

## 9. Coverage vs `docs/M5_PLAN.md`

- wgpu spike first, outcome recorded verbatim: done (§1).
- `veyra-compositor` with the exact public-API contract
  (`layer` / `damage` / `scheduler` / `backend` /
  `compositor`): done, plus the two small additions in §7.4.
- `DisplayItem::translated` + `DisplayList::translated` in
  `veyra-paint`: done (+ `paint_rect`, needed for bounds).
- Engine additions (`composite`, `composite_now`,
  `composite_png`, `scroll_node`, `request_frame`,
  `compositor_stats`, `mark_compositor_dirty`): done.
- CLI `composite` + `composite-fuzz` + benches: done.
- Tests: compositor unit tests (layer/damage/scheduler/scroll/
  backend pixels), engine-api `tests/composite.rs` (5),
  fuzz ≥2,000, benches (median of 7): done.
- Docs (`ARCHITECTURE.md`, `ROADMAP.md`, `COMPATIBILITY.md`,
  `ENGINE_DECISIONS.md`, `BENCHMARKS.md`, `README.md`): done.
