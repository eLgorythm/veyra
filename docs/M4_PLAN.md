# Veyra Milestone 4 — Implementation Plan (Paint Engine)

Status: in progress (2026-11-06). Verified baseline before M4:
`cargo test` **140/140 green** (M1 63 + M2 43 + M3 34), `cargo build` zero warnings.
**Do not rewrite M1, M2, or M3. Do not implement compositor, GPU/wgpu surface,
damage tracking beyond a dirty flag, browser UI, networking, or JS.** Paint only:
Layout Tree + Computed Styles → Display List → Pixels (PNG).

Read first: `docs/M3_PLAN.md`, `docs/LAYOUT_EVALUATION.md`,
`docs/ARCHITECTURE.md`, `crates/veyra-layout/src/tree.rs` (`LayoutNode` fields —
`node`, `display`, `position`, `z_index`, `style: ComputedStyle`, `box_model`,
`overflow_size`, `clip: Option<LayoutRect>`, `children`, `lines: Vec<LineBox>`,
`text: Option<String>`, `baseline`), `crates/veyra-layout/src/geometry.rs`,
`crates/veyra-style/src/properties.rs` (M2+M3 property list + validation),
`crates/veyra-layout/src/text.rs` (`TextMeasurer`, `FixedMeasurer`,
`FallbackMeasurer`, `RealFontMeasurer` behind `real-text`).

## Audit findings (verified 2026-11-06, do not re-assume)

- Layout tree is an owned snapshot; `LayoutNode.style` is the cloned
  `ComputedStyle`; `lines[].fragments[]` carry text + rect + baseline, but
  **no glyph ids/positions** — paint must shape fragment text itself.
- M3 props present incl. position/offsets, overflow, box-sizing, min/max,
  flex-*, gap, z-index, vertical-align, opacity, visibility, white-space.
- **Missing for paint — ADD to `veyra-style` (extension, not rewrite):**
  `border-radius` (+ longhands `border-top-left-radius`,
  `border-top-right-radius`, `border-bottom-right-radius`,
  `border-bottom-left-radius`; shorthand expands 1–4 values, `/` elliptical
  radii are NOT parsed in M4 — document), `box-shadow`, `text-shadow`,
  `transform`, `transform-origin`. All `is_inherited()=false`. Initials:
  border-radius 0, box-shadow none, text-shadow none, transform none,
  transform-origin `50% 50%`. Validation: border-radius = length/% (each
  corner); box-shadow/text-shadow = `none` or a list whose components are
  lengths, a color, or the keyword `inset` (box-shadow only) — anything else
  invalid; transform = `none` or a list of functions named translate/
  translateX/translateY/scale/scaleX/scaleY/rotate/skewX/skewY/matrix
  (arguments: lengths for translate, numbers for scale, angles — `deg`/`rad`/
  `turn` dimensions — for rotate/skew, numbers for matrix).
  `border-width` is still a single value for all four sides (M2) — paint
  uses it on every side; document.
- `~/.cargo/registry` now contains fontdb 0.21 / rustybuzz 0.14 /
  ttf-parser 0.21 (fetched by the M3 spike). `tiny-skia`, `fontdue`, `png`
  are **NOT cached** — the raster spike (below) must fetch them first.
- No image decoder and no resource loading exist; `<img>`/`background-image`
  cannot be fetched (no networking). Images are placeholders in M4 (below).

## Architecture (no circular dependencies)

```
veyra-paint (depends: veyra-dom, veyra-css, veyra-style, veyra-layout)
  optional deps (feature `skia`, DEFAULT ON): tiny-skia, fontdue, png
  optional deps (feature `real-text`, default OFF, re-uses veyra-layout's):
      fontdb, rustybuzz, ttf-parser (via veyra-layout's real-text feature)
veyra-engine-api (adds paint re-exports + Engine paint methods)
veyra-cli (adds: `veyra paint <file.html> [--width N] [--height N]
           [--output out.png] [--dump]`, `veyra paint-fuzz`, paint benches)
```

Paint geometry is **NOT stored in layout nodes or DOM nodes**. The display
list is built fresh from the layout tree on every paint (cached by
`PaintEngine` behind a dirty flag; rebuild only when the layout is dirty).
Coordinate system: same as layout (origin top-left of the initial containing
block, x right, y down, `f32` CSS px). Rasterization rounds to device pixels
at the rasterizer boundary only (document the rounding rule: rect edges are
rounded to the nearest integer pixel; text glyph positions are rounded to
1/64 px by the shaper and then to whole pixels when blitting — record the
actual rule implemented).

## veyra-paint — public API contract (exact names; note deviations in docs)

```rust
// display.rs
#[derive(Debug, Clone, PartialEq)]
pub struct PaintColor { pub r: u8, pub g: u8, pub b: u8, pub a: u8 } // from veyra_css::Color (f32 alpha → u8)
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CornerRadii { pub top_left: f32, pub top_right: f32, pub bottom_right: f32, pub bottom_left: f32 }
#[derive(Debug, Clone, PartialEq)]
pub struct Shadow { pub offset_x: f32, pub offset_y: f32, pub blur: f32, pub spread: f32, pub color: PaintColor, pub inset: bool }
#[derive(Debug, Clone, PartialEq)]
pub struct ShapedGlyph { pub glyph_id: u32, pub x: f32, pub y: f32, pub advance: f32 } // x/y = glyph origin (baseline-left) in page coords
#[derive(Debug, Clone, PartialEq)]
pub struct TextRun { pub glyphs: Vec<ShapedGlyph>, pub font_size: f32, pub font_family: String, pub font_weight: u16, pub color: PaintColor, pub baseline: f32 }
#[derive(Debug, Clone, PartialEq)]
pub enum DisplayItem {
    Background { rect: LayoutRect, color: PaintColor, radii: CornerRadii },
    Border { rect: LayoutRect, widths: EdgeSizes, style: BorderStyle, color: PaintColor, radii: CornerRadii },
    BoxShadow { rect: LayoutRect, shadow: Shadow, radii: CornerRadii },
    Text { run: TextRun, shadow: Option<Shadow> },
    ImagePlaceholder { rect: LayoutRect, label: String }, // <img> or background-image: border + label text drawn by rasterizer (or recorded only when no font available)
    PushClip { rect: LayoutRect },
    PopClip,
    PushOpacity { opacity: f32 },
    PopOpacity,
    PushTransform { transform: Transform },
    PopTransform,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BorderStyle { None, Hidden, Dotted, Dashed, Solid, Double, Groove, Ridge, Inset, Outset }
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform { pub a: f32, pub b: f32, pub c: f32, pub d: f32, pub e: f32, pub f: f32 } // 2D matrix; identity = (1,0,0,1,0,0)
impl Transform {
    pub fn identity() -> Self;
    pub fn translate(tx: f32, ty: f32) -> Self;
    pub fn scale(sx: f32, sy: f32) -> Self;
    pub fn rotate(angle_deg: f32) -> Self;
    pub fn multiply(&self, other: &Transform) -> Transform; // self * other
    pub fn apply(&self, p: LayoutPoint) -> LayoutPoint;
    pub fn parse(value: &CssValue, font_size: f32) -> Option<Transform>; // translate/scale/rotate/skew/matrix lists; None for `none`/unparseable
}
#[derive(Debug, Default, Clone)]
pub struct DisplayList { pub items: Vec<DisplayItem>, pub size: LayoutSize }
impl DisplayList {
    pub fn is_empty(&self) -> bool;
    pub fn count_kind(&self, predicate: fn(&DisplayItem) -> bool) -> usize; // helper for tests
}
pub fn build_display_list(tree: &LayoutTree, measurer: &dyn TextMeasurer) -> DisplayList;
pub fn build_display_list_with_shaper(tree: &LayoutTree, shaper: &dyn TextShaper) -> DisplayList; // when real-text is on, the shaper shapes text; otherwise build_display_list uses the fallback shaper internally

// text.rs — shaping abstraction (mirrors the M3 TextMeasurer pattern)
pub trait TextShaper {
    /// Shape `text` into glyphs at `font_size`; x/y are page coords of the
    /// run's baseline origin. Never panics; unknown glyphs → .notdef (id 0).
    fn shape_text(&self, text: &str, font_size: f32, font_family: &str, font_weight: u16, origin_x: f32, baseline_y: f32) -> Vec<ShapedGlyph>;
    /// Advance of the whole string (for tests; default: sum of glyph advances).
    fn measure_text(&self, text: &str, font_size: f32, font_family: &str, font_weight: u16) -> f32;
}
/// Per-character shaping with the fallback estimator's advances; glyph ids
/// resolved through the rasterizer's font (see raster.rs) — when no font is
/// available the glyphs are still recorded (id = char code point) so the
/// display list stays testable without a rasterizer.
pub struct FallbackShaper;
/// rustybuzz shaping (real-text feature only): proper ligatures, Arabic
/// joining, combining marks. Glyph ids are rustybuzz glyph ids for the
/// resolved font.
#[cfg(feature = "real-text")]
pub struct ShapedTextShaper { /* fontdb + rustybuzz, mirrors RealFontMeasurer */ }

// raster.rs
#[derive(Debug, Clone, PartialEq)]
pub struct Pixmap { pub width: u32, pub height: u32, pub rgba: Vec<u8> } // row-major RGBA8, len = w*h*4
impl Pixmap {
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]>;
    pub fn is_blank(&self) -> bool;
}
pub trait Rasterizer {
    fn render(&mut self, list: &DisplayList) -> Pixmap;
}
/// Records items, renders nothing (always available, zero-dependency).
/// `render` returns a blank pixmap of the list size; `rendered_items` counts items seen.
pub struct NullRasterizer { pub rendered_items: usize }
/// tiny-skia software rasterizer (feature `skia`): fills rects/borders
/// (solid only in M4 — dotted/dashed approximated by solid, documented;
/// double/groove/ridge/inset/outset drawn as solid with the border color,
/// documented), rounded rects, box shadows (blur via tiny-skia MaskFilter
/// blur when available, else a solid offset rect — record which one is used),
/// text via fontdue glyph bitmaps blitted with the run color, clipping via
/// tiny-skia clip rects, opacity via layers, transforms via tiny-skia
/// Transform. Glyph font: resolved with fontdb when `real-text` is on,
/// else the first readable file among the well-known system paths
/// (/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf, DejaVuSans-Bold.ttf,
/// LiberationSans-Regular.ttf); when no font file is found, text items are
/// skipped and `missing_font_count` is incremented (never a panic, never a
/// fake glyph).
#[cfg(feature = "skia")]
pub struct TinySkiaRasterizer { pub missing_font_count: usize, /* fontdue cache */ }
#[cfg(feature = "skia")]
impl TinySkiaRasterizer { pub fn new() -> Self; }
#[cfg(feature = "skia")]
pub fn encode_png(pixmap: &Pixmap) -> Vec<u8>;

// paint.rs
pub struct PaintEngine { pub dirty: bool, pub paint_count: u64 }
impl PaintEngine {
    pub fn new() -> Self;
    pub fn mark_dirty(&mut self);
    pub fn is_dirty(&self) -> bool;
    /// Build (or return the cached) display list for `tree`. Rebuilds when
    /// dirty or when the tree pointer changed; never re-runs layout or style.
    pub fn paint(&mut self, tree: &LayoutTree, measurer: &dyn TextMeasurer) -> &DisplayList;
}
```

## Algorithms (implement per spec, document every simplification)

### Display-list construction (paint order, CSS 2.1 Appendix E simplified)
Walk the layout tree and emit items in this order:
1. Root element background (canvas background = `<html>`/`<body>` background
   propagated per CSS: if html has no background, body's background paints
   the whole viewport — implement this propagation, it is visible in every
   test page).
2. Stacking contexts with negative z-index (in z-index order, then tree order).
3. In-flow, non-positioned block-level descendants: backgrounds, then borders,
   then box shadows (outer shadows before the background? CSS order: box-shadow
   paints below the background — emit BoxShadow before Background for the same
   box; document).
4. Non-positioned floats — none in M3 (no floats), skip.
5. Inline-level descendants: text runs (with text-shadow emitted as a Text
   item offset by the shadow before the main run), inline backgrounds/borders.
6. Positioned descendants with z-index auto/0, in tree order.
7. Stacking contexts with positive z-index (in z-index order, then tree order).
A stacking context is created by: positioned element with z-index ≠ auto;
`opacity` < 1; non-`none` `transform`; `position: fixed` (M3 treats it as
absolute-to-viewport — it still creates a stacking context). Inside a stacking
context, children are painted by the same 2–7 order relative to the context.
`visibility:hidden` subtrees emit NOTHING (but they still occupy layout space
— layout already did that; paint skips them). `display:none` never reaches
paint (layout excluded it). `overflow:hidden/scroll/auto` → PushClip/PopClip
around the node's descendants using `node.clip`. Opacity groups and transforms
wrap the node's whole subtree (Push/Pop around it).
Backgrounds: only `background-color` is painted in M4 (from computed
`BackgroundColor`; `transparent` → no item). `background-image` (url in the
computed `background` value, if any) → `ImagePlaceholder` with the url as
label; the image itself is NOT decoded in M4. `<img>` elements → an
`ImagePlaceholder` with `alt` (or `src`) as label, sized by layout.
Borders: one `Border` item per box (all four sides, single width/style/color
from computed values; `none`/`hidden` → no item; `dotted`/`dashed` are
recorded with their real style but the skia rasterizer draws them solid in
M4 — the display list is honest, the rasterizer limitation is documented).
Border-radius: radii resolved from computed values (lengths in px, % of the
corresponding border-box dimension); radii are clamped so they do not overlap
(CSS rule: scale down proportionally when the sum exceeds the side length).
Text: for each line fragment, shape with the shaper; `text-shadow` (first
shadow only in M4 — document) emitted as a shadow Text item offset by
(offset_x, offset_y) in the shadow color, then the main run. `white-space` /
line breaking already happened in layout — paint trusts fragment rects.
Box-shadow: `inset` shadows are NOT painted in M4 (recorded in the display
list, rasterizer skips them — document); outer shadows: offset rect with blur
(blur > 0 uses a real blur when the backend supports it, else solid offset
rect — record which); `spread` expands the rect.

### Raster spike (do this FIRST, record the outcome)
1. `cargo fetch` (or a scratch manifest) for `tiny-skia 0.11`, `fontdue 0.9`,
   `png 0.17` — record exact versions resolved + whether the fetch worked.
2. Spike: render a 40×40 red rect + a "Hi" glyph run from DejaVuSans.ttf
   with fontdue into a tiny-skia pixmap, encode PNG, assert centre pixel is
   red and some text pixel is non-blank. Record the numbers.
3. If the fetch fails: `skia` feature and `TinySkiaRasterizer` MUST NOT
   exist; `NullRasterizer` is the only rasterizer; `veyra paint` still builds
   the display list and writes a `--dump` text output, but cannot write PNG
   (exit with a clear message, not a fake file). Record the failure verbatim
   in `docs/PAINT_EVALUATION.md`. Do NOT hand-roll a rasterizer in M4 scope.

## veyra-engine-api additions

Re-export `veyra_paint::{DisplayList, DisplayItem, PaintEngine, Pixmap,
Rasterizer, NullRasterizer, Transform, TextShaper, FallbackShaper}`
(and `TinySkiaRasterizer` + `encode_png` only when the `skia` feature is on —
gate the re-export with `#[cfg(feature = "skia")]` on the engine-api side too,
or re-export unconditionally from a paint-side `#[cfg]` — pick the form that
compiles and document it).
`Engine` additions:
```rust
pub fn paint(&mut self) -> &DisplayList; // builds display list from the cached layout tree (layout first if dirty; never re-runs style/layout when clean)
pub fn paint_png(&mut self, width: u32, height: u32) -> Option<Vec<u8>>; // None when the skia feature is off (documented) — renders via TinySkiaRasterizer and encodes PNG
pub fn mark_paint_dirty(&mut self);
pub fn display_list(&self) -> Option<&DisplayList>;
```
`load_html`/`navigate` mark style + layout + paint dirty.

## Tests (all must pass; do not weaken M1/M2/M3 tests)

- veyra-paint unit tests (deterministic, `FixedMeasurer(0.5)` + `FallbackShaper`
  unless noted): display-list order (root background first, negative z-index
  before content, positive after; positioned auto/0 between inline and
  positive), background propagation (body bg paints viewport when html has
  none), backgrounds/borders (rects from layout boxes, `transparent` → no
  item, `border:none` → no item, radius clamping), text items (fragment →
  glyph run, colour from computed style, text-shadow offset item before main
  run), clip push/pop for overflow:hidden, opacity group push/pop, transform
  push/pop + matrix parsing (translate/scale/rotate/matrix), box-shadow
  (outer before background, inset recorded-but-skipped by rasterizer),
  visibility:hidden emits nothing, ImagePlaceholder for `<img>` and
  background-image url, stacking-context grouping.
- Raster tests (skia feature only; skip gracefully otherwise with a clear
  `#[cfg]` gate, not a fake pass): 40×40 red div → centre pixel (255,0,0,255)
  and corner pixel = canvas colour; border rect pixel checks; text "Hi"
  renders ≥1 non-blank pixel inside the text rect; clip: text outside a
  hidden-overflow box is absent; opacity 0.5 red over white → blended pixel
  ≈ (255,127,127); PNG bytes start with the PNG signature and decode to the
  right dimensions (re-decode with the `png` crate in the test).
- `crates/veyra-engine-api/tests/paint.rs` integration: load HTML with
  `<style>` + inline styles, `Engine::paint()` returns a list whose
  Background/Text items match the expected rects/colours; `paint_png()`
  returns Some PNG bytes (skia) with correct dimensions; mutation +
  `mark_paint_dirty` → repaint reflects the change; a second `paint()` with
  no changes does not rebuild (assert via `paint_count`).
- Fuzz: `veyra paint-fuzz [--iterations N] [--seed S]` — mutate HTML+CSS,
  run parse → style → layout → display-list (+ rasterize when skia is on)
  under `catch_unwind`; ≥2,000 iterations, 0 panics target. Re-run
  `layout-fuzz` 1,000 + `css-fuzz` 1,000 + HTML `fuzz` 1,000.
- Benchmarks: extend `veyra bench` with paint sections on generated docs:
  display-list build + rasterize for 100 / 1,000 / 10,000 nodes, inline-heavy,
  block-heavy — median of 7, same format as the layout benches. Record real
  numbers only. Also record display-list item counts for the bench docs.

## Docs to update (in the same work)

- New `docs/PAINT_EVALUATION.md`: raster spike outcome (fetch result,
  versions, spike pixel numbers), coverage table, test/fuzz/bench numbers,
  known gaps.
- `docs/ARCHITECTURE.md`: paint layer, display-list model, raster backend
  trait, invalidation chain (style → layout → paint).
- `docs/ROADMAP.md`: Phase 2 paint items checked (M4 date + numbers);
  compositor remains open.
- `docs/COMPATIBILITY.md`: Paint → Partial with limits; Images → Not
  implemented (placeholders only).
- `docs/ENGINE_DECISIONS.md`: append M4 decisions (tiny-skia software
  rasterizer vs wgpu — wgpu stays a compositor item, not M4; fontdue for
  glyph bitmaps vs ttf-parser outlines; display-list flat list with
  push/pop markers vs a display tree; `skia` default-ON decision and why).
- `docs/BENCHMARKS.md`: paint bench numbers (real measurements only).
- `README.md`: M4 status line.

## Verification before reporting

`cargo build` (zero warnings), `cargo test` (all green, old 140 + new),
`cargo test --features real-text -p veyra-layout` (still green),
`cargo run --release -p veyra-cli -- bench`, `paint-fuzz` ≥2,000 iterations,
`veyra paint <sample.html> --output /tmp/out.png` smoke test + verify the
PNG opens and a known pixel is the expected colour (check with a tiny
`png`-crate read or `python3 -c` PNG decode — record how it was checked).
Report ONLY measured numbers. If something is not implemented, say so in the
docs and the final message — never claim it.
