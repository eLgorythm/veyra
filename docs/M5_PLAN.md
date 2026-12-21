# Veyra Milestone 5 — Implementation Plan (Compositor)

Status: DONE (2026-11-06/07). Verified: `cargo test` 207/207 green
(176 M1–M4 baseline + 31 new), `cargo build` zero warnings,
composite-fuzz 2,000 iterations 0 panics, release benches in
`docs/BENCHMARKS.md`, smoke test PNG verified by independent
decode. Evidence: `docs/COMPOSITOR_EVALUATION.md`.

Verified baseline before M5: `cargo test` **176/176 green** (M1 63 + M2 43 + M3 34 + M4 36), `cargo build`
zero warnings. **Do not rewrite M1–M4. Do not implement browser UI,
networking, image decoding, or JS.** Compositor only: layers + damage
tracking + frame scheduling + presentation (software first, wgpu spike).

Read first: `docs/M4_PLAN.md`, `docs/PAINT_EVALUATION.md`,
`docs/ARCHITECTURE.md`, `crates/veyra-paint/src/display.rs`
(`DisplayItem` — flat list with Push/PopClip, Push/PopOpacity,
Push/PopTransform; `DisplayList { items, size }`),
`crates/veyra-paint/src/raster.rs` (`Rasterizer` trait,
`TinySkiaRasterizer`, `Pixmap { width, height, rgba }`),
`crates/veyra-layout/src/tree.rs` (`LayoutNode.clip: Option<LayoutRect>`,
`overflow_size`, `box_model`), `crates/veyra-paint/src/paint.rs`
(`PaintEngine` cache keyed on (tree pointer, viewport) — see §10 fix).

## Audit findings (verified 2026-11-06, do not re-assume)

- **No GPU in this sandbox:** `/dev/dri` does not exist, no
  `vulkaninfo`/`glxinfo`, `wgpu` is NOT in the cargo registry cache.
  A wgpu surface cannot be proven working here — the spike (below)
  decides what ships.
- Display list is flat with Push/Pop markers; items carry NO node
  identity. Layer boundaries must therefore come from the markers
  (opacity/transform groups) and from clip rects matched against the
  layout tree's scroll containers (see layerization rules below).
- `TinySkiaRasterizer::rasterize(&DisplayList) -> Pixmap` renders a
  whole list at page coordinates into a pixmap of `list.size`. There
  is NO per-layer raster entry point and NO `DisplayItem::translate`
  — the compositor needs both (small extensions to `veyra-paint`,
  see below; do not rewrite the rasterizer).
- Layout already records scrollable overflow: a node is scrollable
  when `clip.is_some()` and `overflow_size` exceeds its content size
  (see `tree.rs:201`). Scroll offsets do NOT exist anywhere yet.
- `PaintEngine` cache: keyed on (tree pointer, viewport) after the
  M4 §10 fix — a viewport change rebuilds the display list. The
  compositor must apply the same discipline (see invalidation).

## Architecture (no circular dependencies)

```
veyra-compositor (depends: veyra-layout, veyra-paint, veyra-css for Color/Rect types only if needed)
  optional deps (feature `wgpu`, default OFF): wgpu (spike-gated, see below)
  uses tiny-skia directly for layer blits (feature `skia`, default ON — same feature as veyra-paint)
veyra-engine-api (adds compositor re-exports + Engine composite methods)
veyra-cli (adds: `veyra composite <file.html> [--width N] [--height N]
           [--scroll <node-desc>:<x>,<y>] [--output out.png] [--dump-layers]`,
           `veyra composite-fuzz`, compositor benches)
```

The compositor NEVER re-runs style, layout, or paint. It consumes the
cached `DisplayList` + `LayoutTree`. A scroll-offset change must NOT
re-rasterize anything (this is the core measurable claim of M5 — test
it with a raster counter, not with a comment).

Coordinate system: same as layout/paint (origin top-left of the
initial containing block, x right, y down, `f32` CSS px). Layer
rasters are stored in layer-local coordinates (origin = layer bounds
origin). Final output is a `Pixmap` of viewport size.

## veyra-compositor — public API contract (exact names; note deviations in docs)

```rust
// layer.rs
pub type LayerId = u64;
#[derive(Debug, Clone, PartialEq)]
pub struct ScrollState {
    pub offset: LayoutPoint,        // current scroll offset, clamped to [0, max]
    pub max_offset: LayoutPoint,    // scrollable_size - viewport_size, floored at 0
    pub viewport_size: LayoutSize,  // the clip (visible) size
    pub content_size: LayoutSize,   // overflow_size of the container
}
impl ScrollState {
    pub fn new(content_size: LayoutSize, viewport_size: LayoutSize) -> Self;
    pub fn set_offset(&mut self, x: f32, y: f32); // clamps
}
#[derive(Debug)]
pub struct Layer {
    pub id: LayerId,
    pub name: String,               // debug label, e.g. "root", "opacity:0.5", "scroll:div"
    pub node: Option<NodeRef>,      // Some(_) only for scroll layers (the container element)
    pub bounds: LayoutRect,         // in compositor (page) coords
    pub items: Vec<DisplayItem>,    // this layer's slice of the display list (page coords)
    pub transform: Transform,       // veyra_paint::Transform, identity unless a transform group
    pub opacity: f32,               // 1.0 unless an opacity group
    pub clip: Option<LayoutRect>,   // clip rect for this layer's content (page coords)
    pub scroll: Option<ScrollState>,
    pub children: Vec<Layer>,       // nested layers, in paint order
    pub raster: Option<Pixmap>,     // cached raster, layer-local coords
    pub raster_dirty: bool,
}
impl Layer {
    pub fn find(&self, id: LayerId) -> Option<&Layer>;
    pub fn find_scroll_by_node(&self, node: &NodeRef) -> Option<&Layer>;
    pub fn scrollable_layers(&self) -> Vec<&Layer>;
}
pub fn build_layers(list: &DisplayList, tree: &LayoutTree) -> Vec<Layer>;

// damage.rs
#[derive(Debug, Default, Clone)]
pub struct DamageTracker { pub rects: Vec<LayoutRect>, pub viewport: LayoutSize }
impl DamageTracker {
    pub fn new(viewport: LayoutSize) -> Self;
    pub fn add_rect(&mut self, rect: LayoutRect);          // intersects with viewport, drops empties
    pub fn add_full(&mut self);                             // damage the whole viewport
    pub fn take_damage(&mut self) -> Vec<LayoutRect>;       // coalesced: merge overlapping rects; if > 32 rects, merge all into one bounding rect; clears the tracker
    pub fn is_empty(&self) -> bool;
    pub fn clear(&mut self);
}

// scheduler.rs
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameReason { Requested, Damage, Vsync, Forced }
pub struct FrameScheduler {
    pub frame_budget: std::time::Duration, // default 16_666 µs (~60 Hz)
    pub frames_requested: u64,
    pub frames_presented: u64,
    pub pending: bool,
}
impl FrameScheduler {
    pub fn new() -> Self;
    pub fn request_frame(&mut self);
    /// True when a frame is due: pending AND (no frame presented yet OR
    /// now - last_presented >= budget). Pure function of the arguments —
    /// no sleeping, no threads; the caller drives time.
    pub fn begin_frame(&mut self, now: std::time::Instant) -> bool;
    pub fn present(&mut self, now: std::time::Instant);
    pub fn stats(&self) -> (u64, u64); // (requested, presented)
}

// backend.rs
pub trait CompositorBackend {
    fn name(&self) -> &'static str;
    /// Composite already-rasterized layers into a viewport-sized pixmap.
    /// `damage` is advisory in M5 (backends may composite the full frame;
    /// they MUST NOT re-rasterize — rasterization is the compositor's job).
    fn composite(&mut self, layers: &[Layer], damage: &[LayoutRect], viewport: LayoutSize) -> Pixmap;
}
/// Software backend (tiny-skia): blits each layer's cached `Pixmap` with
/// its transform/opacity/clip/scroll offset. Always available when the
/// `skia` feature is on.
#[cfg(feature = "skia")]
pub struct SoftwareBackend;
/// Records calls, returns a blank pixmap. Always available.
pub struct NullBackend { pub composite_calls: usize }
/// wgpu backend — ONLY if the spike succeeds (see below). Otherwise this
/// type MUST NOT exist and the failure is recorded in docs.
#[cfg(feature = "wgpu")]
pub struct WgpuBackend { /* ... */ }

// compositor.rs
#[derive(Debug)]
pub struct FrameOutput {
    pub pixmap: Pixmap,
    pub rasterized_layers: usize,   // layers re-rasterized for THIS frame
    pub damage: Vec<LayoutRect>,    // damage rects consumed by this frame
    pub frame_index: u64,
}
pub struct Compositor {
    pub viewport: LayoutSize,
    pub layers: Vec<Layer>,
    pub damage: DamageTracker,
    pub scheduler: FrameScheduler,
    pub rasterized_total: u64,
    pub presented_total: u64,
}
impl Compositor {
    pub fn new(viewport: LayoutSize, backend: Box<dyn CompositorBackend>) -> Self;
    pub fn backend_name(&self) -> &'static str;
    /// Install a fresh display list + layout tree. Rebuilds layers, marks
    /// every layer raster-dirty, damages the full viewport.
    pub fn set_content(&mut self, list: &DisplayList, tree: &LayoutTree);
    /// Scroll the scrollable layer containing `node` (or the layer with
    /// `layer_id`). Returns false when there is no such scrollable layer.
    /// Does NOT rebuild layers and does NOT re-rasterize: damages the
    /// layer's viewport bounds (old and new visible areas).
    pub fn set_scroll(&mut self, layer_id: LayerId, x: f32, y: f32) -> bool;
    pub fn set_scroll_by_node(&mut self, node: &NodeRef, x: f32, y: f32) -> bool;
    pub fn damage_rect(&mut self, rect: LayoutRect);
    pub fn request_frame(&mut self);
    /// Composite one frame if the scheduler says one is due; None otherwise.
    /// Rasterizes dirty layers first (counted), then asks the backend to blit.
    pub fn composite(&mut self, now: std::time::Instant) -> Option<FrameOutput>;
    /// Composite immediately, ignoring the scheduler.
    pub fn composite_now(&mut self) -> FrameOutput;
    pub fn stats(&self) -> (u64, u64, u64); // (rasterized_total, presented_total, layers)
}
```

## Layerization rules (documented simplification)

Walk the flat display list once, maintaining a group stack:
- `PushOpacity(o)` → open a new layer (opacity `o`, bounds = union of
  the items until the matching `PopOpacity`); `PopOpacity` closes it.
- `PushTransform(t)` → same, with transform `t` (non-identity only;
  identity transforms do NOT create a layer).
- `PushClip(rect)` → if `rect` matches a scroll container from the
  layout tree (same rect within 0.01 — scroll containers are collected
  by walking the tree for nodes with `clip.is_some()` and
  `overflow_size` exceeding content size), open a **scroll layer**
  (`node` = the container element, `clip` = rect, `scroll` =
  `ScrollState::new(overflow_size, clip size)`); otherwise open a
  plain clip layer (clip = rect, no scroll state).
- All other items go to the innermost open layer (root layer when the
  stack is empty). Layer bounds = union of item rects, clamped to the
  viewport, expanded by 1px (anti-aliasing bleed — document the rule).
- Nested layers keep tree order (paint order). A layer's `children`
  are the layers opened while it was innermost.
- An empty layer (no items, no children) is dropped — except a scroll
  layer, which is kept (its content may scroll into view... in M5 its
  items are what they are; if empty it is still dropped — document).

## Rasterization of layers (the part that must be real)

- `Layer` rasterization happens in the compositor, NOT in the backend:
  for each dirty layer, build a translated sub-`DisplayList` (items
  shifted by `-bounds.origin`, `size` = bounds size) and call
  `rasterizer.rasterize(&sublist)`. This needs `DisplayItem::translated(dx, dy)`
  + `DisplayList::translated(dx, dy, size)` — ADD these two methods to
  `veyra-paint` (a small, surgical extension; every variant must
  translate its rects, glyph x/y, shadow offsets stay relative to their
  rect — translate the shadow's rect too; `PushClip`/`PopClip` rects
  translate; `PushTransform` matrices are left unchanged and applied at
  composite time, documented).
- The rasterizer used is `TinySkiaRasterizer` (owned by the compositor,
  `skia` feature). When `skia` is off, layers have no raster and the
  `NullBackend` returns blank pixmaps — compositing still runs (layer
  tree, damage, scheduler all testable without pixels).
- Text in layers: glyph positions are already absolute (page coords) in
  the display list; translation shifts them into layer-local coords.
  No re-shaping happens at composite time.

## Damage model

- `set_content` → full-viewport damage.
- Layer raster invalidation (items changed — only detectable at
  `set_content` time in M5, since the display list is rebuilt as a
  whole) → full-viewport damage.
- Scroll change → damage = layer bounds (the visible area before and
  after the scroll is the same rect — the layer's clip rect — so one
  rect suffices; document why).
- `damage_rect` (external, e.g. a DOM mutation mapped to a rect by the
  shell) → that rect.
- Viewport resize → full damage + layer rebuild (bounds change).
- `take_damage` coalescing: merge rects that overlap or touch (within
  1px); cap 32 → single bounding rect. All rects are intersected with
  the viewport first.

## Frame scheduling

- No threads, no sleeping, no real vsync in M5: the scheduler is driven
  by explicit `Instant`s supplied by the caller (tests use fixed
  instants; the CLI uses `Instant::now()`).
- `begin_frame(now)` is due when `pending` and (never presented OR
  `now - last_presented >= frame_budget`). `present(now)` records the
  presentation time and clears `pending`.
- `Compositor::composite(now)` returns `None` when no frame is due
  (nothing rasterized, nothing presented — test this).
- Frame budget is 16_666 µs by default; expose a setter for tests.

## wgpu spike (do this FIRST, record the outcome)

1. `cargo fetch` for `wgpu` (latest 0.2x/1.x that resolves on rustc
   1.99.1 — record the exact version) in a scratch manifest.
2. Try to create a headless `wgpu::Instance` + `request_adapter`
   (no surface; `power_preference: LowPower`, `force_fallback_adapter:
   true` as one attempt, `false` as another). Record: adapter found?
   backend type? (Vulkan/Metal/DX12/GL/BrowserWebGpu?) — in this
   sandbox the expected outcome is NO adapter.
3. If an adapter IS found: implement `WgpuBackend` minimally — upload
   each layer pixmap as a texture, draw textured quads with the layer
   transform/opacity in a single render pass to an offscreen texture,
   read back to a `Pixmap` (no window, no surface in M5). Gate behind
   feature `wgpu` (default OFF). Test: composite a two-layer scene and
   assert the read-back pixels match the software backend's pixels
   (within ±1 per channel — record the actual delta).
4. If NO adapter: `WgpuBackend` MUST NOT exist; the `wgpu` feature
   MUST NOT exist; `docs/COMPOSITOR_EVALUATION.md` records the fetch /
   adapter attempt verbatim (commands + errors) and the consequence
   (software backend is the only backend in M5; a real GPU surface
   belongs to the shell milestone, where a window exists). Do NOT
   hand-roll a GPU abstraction in M5 scope, and do NOT claim wgpu
   support.

## veyra-engine-api additions

Re-export `veyra_compositor::{Compositor, Layer, LayerId, ScrollState,
DamageTracker, FrameScheduler, FrameOutput, CompositorBackend,
SoftwareBackend, NullBackend}` (and `WgpuBackend` only if the spike
succeeds).
`Engine` additions:
```rust
pub fn composite(&mut self) -> Option<FrameOutput>; // scheduler-driven; lays out/paints first if dirty
pub fn composite_now(&mut self) -> FrameOutput;     // forced frame
pub fn composite_png(&mut self, width: f32, height: f32) -> Option<Vec<u8>>; // None without skia; PNG of the composited frame
pub fn scroll_node(&mut self, node: &NodeRef, x: f32, y: f32) -> bool; // scroll a scrollable container by DOM node
pub fn request_frame(&mut self);
pub fn compositor_stats(&self) -> (u64, u64, u64); // (rasterized_total, presented_total, layers)
pub fn mark_compositor_dirty(&mut self);
```
`load_html`/`navigate` mark style + layout + paint + compositor dirty.
`Engine::composite()` must NOT re-rasterize layers whose content did
not change (assert via `rasterized_total` in tests).

## Tests (all must pass; do not weaken M1–M4 tests)

- veyra-compositor unit tests (deterministic, hand-built `DisplayList`s
  + real ones from `Engine::paint`): layer building (opacity group →
  layer with opacity; transform group → layer; nested groups; identity
  transform → no layer; empty groups dropped; scroll container from a
  real layout tree → scroll layer with the right node/clip/max_offset),
  damage (overlap merge, viewport clamp, empty dropped, >32 → single
  bounding rect, take clears), scheduler (no frame when not requested;
  frame due after budget; first frame due immediately when requested;
  present clears pending; stats), scroll (offset clamps to max; negative
  clamps to 0; set_scroll on a non-scroll layer returns false; scroll
  damages the layer bounds), software backend pixels (two overlapping
  layers: red under blue-with-opacity-0.5 → blended pixel; translated
  layer moves pixels; clipped layer does not paint outside its clip;
  scroll offset shifts content pixels without re-rasterizing — assert
  `rasterized_total` unchanged across the scroll recomposite AND the
  pixel at a probe point changes as expected).
- `crates/veyra-engine-api/tests/composite.rs` integration: load HTML
  with a scrollable div (`overflow:hidden`, tall content) + an
  opacity/transform element; `composite_now()` returns a pixmap with
  the expected dimensions and non-blank pixels; `scroll_node` moves
  content (probe pixel changes) with `rasterized_total` unchanged;
  a second `composite()` with no changes returns None (scheduler) or
  the same pixels with no extra rasterization; `composite_png`
  dimensions match the requested viewport; mutation + dirty → new
  pixels.
- Fuzz: `veyra composite-fuzz [--iterations N] [--seed S]` — mutate
  HTML+CSS, run parse → style → layout → paint → composite (incl.
  random scroll offsets) under `catch_unwind`; ≥2,000 iterations,
  0 panics target. Re-run `paint-fuzz` 1,000 + `layout-fuzz` 1,000.
- Benchmarks: extend `veyra bench` with compositor sections on
  generated docs: composite 100 / 1,000 / 10,000 nodes (full frame:
  raster + blit), scroll-only recomposite (same docs — must show no
  re-rasterization; report rasterized_layers = 0), damage coalescing
  micro-bench (1,000 rects). Median of 7, same format as the paint
  benches. Record real numbers only.

## Docs to update (in the same work)

- New `docs/COMPOSITOR_EVALUATION.md`: wgpu spike outcome (fetch
  result, adapter attempt verbatim), coverage table, test/fuzz/bench
  numbers, known gaps.
- `docs/ARCHITECTURE.md`: compositor layer, invalidation chain
  (style → layout → paint → composite).
- `docs/ROADMAP.md`: Phase 2 compositor items checked (M5 date +
  numbers); shell/GPU surface remains open.
- `docs/COMPATIBILITY.md`: Compositor → Partial with limits.
- `docs/ENGINE_DECISIONS.md`: append M5 decisions (layer model from
  display-list markers vs a display tree; software backend first;
  wgpu spike outcome; damage limits raster not blit).
- `docs/BENCHMARKS.md`: compositor bench numbers (real measurements only).
- `README.md`: M5 status line.

## Verification before reporting

`cargo build` (zero warnings), `cargo test` (all green, old 176 + new),
`cargo test --features real-text -p veyra-paint` (still green),
`cargo run --release -p veyra-cli -- bench`, `composite-fuzz` ≥2,000
iterations, `veyra composite <sample.html> --output /tmp/out.png`
smoke test + verify the PNG pixels by decoding it (same independent
Python decode as M4). Report ONLY measured numbers. If something is
not implemented, say so in the docs and the final message — never claim it.
