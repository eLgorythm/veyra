# Paint Evaluation — Milestone 4 (2026-11-06)

**Scope:** `veyra-paint` crate (display list + software rasterizer),
paint properties in `veyra-style`, `Engine::paint()/paint_png()` in
`veyra-engine-api`, `veyra paint` / `veyra paint-fuzz` / paint
benchmarks in `veyra-cli`.

**Verdict: implemented and verified.** The display list follows CSS
2.1 Appendix E paint order with stacking contexts; the tiny-skia
rasterizer renders real pixels (verified by pixel tests and an
independent PNG decode). All limitations below are recorded, not
hidden.

## 1. Raster spike (done FIRST, before any M4 code)

Scratch crate in `/tmp/raster-spike` (not part of the repo):

- `cargo fetch` resolved **tiny-skia 0.11.4, fontdue 0.9.5, png
  0.17.16** (the earlier raw-`curl` 403 was a proxy artifact, as in
  M3).
- The spike renders a 40×40 red rect + a `"Hi"` glyph run from
  `DejaVuSans.ttf` via fontdue into a tiny-skia pixmap and encodes PNG.
- Measured spike output: centre pixel **(255, 0, 0, 255)**, corner
  pixel **(255, 255, 255, 255)**, **104 non-blank text pixels** in the
  `"Hi"` run, **PNG 1,734 bytes** with a valid signature — "SPIKE OK".
- Two spike-code compile errors were fixed along the way
  (`PremultipliedColor` vs `PremultipliedColorU8`; `from_rgba`
  returning `Option`).

tiny-skia 0.11.4 API facts verified from the vendored sources (these
drive the limitations in §5):

- **No `MaskFilter`/blur exists** → box-shadow blur cannot be drawn;
  outer shadows are solid offset rects.
- `Mask::fill_path(path, FillRule, anti_alias, transform)` exists →
  clipping works.
- `PixmapPaint { opacity, blend_mode, quality }` exists → opacity
  groups via a layer pixmap + `draw_pixmap`.
- `PathBuilder` has `push_rect` but **no rounded-rect** → rounded
  rects are built manually with cubic beziers (kappa 0.55228475).
- `tiny-skia-path::Transform::from_row(sx, ky, kx, sy, tx, ty)`,
  `pre_concat`/`post_concat` exist.
- fontdue 0.9.5: `Font::from_bytes`, `rasterize(char, px)` and
  `rasterize_indexed(index: u16, px)`; `Metrics { xmin, ymin, width,
  height, advance_width, ... }`; bitmap top-left is
  `(origin_x + xmin, baseline_y - ymin - height)`. Note:
  `rasterize_indexed` indexes `self.glyphs[index]` directly — it
  **panics on an out-of-range index**, so the rasterizer must use the
  code-point path (see §5).

## 2. What was built

### `veyra-style` (paint properties only)

- New `PropertyId`s: `BackgroundImage`, `BorderRadius` (shorthand
  marker) + `BorderTopLeftRadius` / `BorderTopRightRadius` /
  `BorderBottomRightRadius` / `BorderBottomLeftRadius`, `BoxShadow`,
  `TextShadow`, `Transform`, `TransformOrigin`.
- Initials (all non-inherited): border-radius `0`, box-shadow `none`,
  text-shadow `none`, transform `none`, transform-origin `50% 50%`,
  background-image `none`.
- `border-radius` expands 1–4 values (TL TR BR BL); **elliptical
  radii (`10px / 20px`) are dropped** (not parsed in M4).
- Validation: radii are length/% (incl. unitless 0); shadows are
  lengths + colour + optional `inset`; transforms accept
  `translate/translateX/translateY/scale/scaleX/scaleY/rotate/skewX/
  skewY/matrix` with argument count/type checks (`rotate(45)` without
  a unit is rejected; `perspective()` is rejected).
- The new properties were added to the hardcoded `all_props` list in
  `compute_element` (the same extension point M3 used) — without that
  they validated fine in isolation but never reached `ComputedStyle`.
  This was found by probing, not by guessing (see §7).

### `veyra-paint`

- `display.rs`: `PaintColor`, `CornerRadii` (with CSS-spec
  single-factor clamping), `Shadow`, `ShapedGlyph`, `TextRun`,
  `BorderStyle`, `Transform` (matrix math + `parse()` +
  `with_origin()`), `DisplayItem` (Background, Border, BoxShadow,
  Text, ImagePlaceholder, Push/PopClip, Push/PopOpacity,
  Push/PopTransform), `DisplayList`, `build_display_list` /
  `build_display_list_with_shaper`.
- Paint order: canvas background (html/body propagation, else white)
  → negative-z stacking contexts → in-flow blocks (outer box-shadow
  **before** background, then border) → inline backgrounds/borders
  then text runs (text-shadow as a separate offset Text item before
  the main run) → positioned auto/0 + non-positioned stacking
  contexts → positive-z stacking contexts. `visibility:hidden`
  subtrees emit nothing. `display:none` never reaches paint.
- `text.rs`: `TextShaper` trait, `FallbackShaper` (glyph id = code
  point, advance 0.5em), `ShapedTextShaper` behind `real-text`
  (rustybuzz; falls back to code points when no font resolves).
- `raster.rs`: `Pixmap` (straight RGBA, `pixel()`, `is_blank()`),
  `Rasterizer` trait, `NullRasterizer` (counts items, blank pixmap),
  `TinySkiaRasterizer` (feature `skia`, default ON) + `encode_png`.
  Pixels are rounded to device pixels at the rasterizer boundary
  only. Opacity groups render into a transparent layer pixmap and
  composite with `PixmapPaint.opacity`. Clip masks are the
  intersection of pushed clip rects (transformed corners → bounding
  box when a transform is active). Borders are stroked on a path
  inset by half the width so the stroke stays inside the border box.
- `paint.rs`: `PaintEngine` — cached display list behind a dirty
  flag; rebuilds only when dirty or the tree pointer changed;
  `paint_count` for the no-rebuild test.

### `veyra-engine-api`

- Re-exports paint types (`DisplayList`, `DisplayItem`,
  `PaintEngine`, `Pixmap`, `Rasterizer`, `NullRasterizer`,
  `Transform`, `TextShaper`, `FallbackShaper`, …; `TinySkiaRasterizer`
  + `encode_png` only with the `skia` feature).
- `Engine::paint()` (builds from the cached layout tree; lays out
  first if dirty; never re-runs style/layout when clean),
  `Engine::paint_png(w, h) -> Option<Vec<u8>>` (`None` without the
  `skia` feature), `mark_paint_dirty()`, `display_list()`,
  `paint_count()`. `load_html`/`navigate` mark style + layout +
  paint dirty (via `mark_style_dirty`); `mark_layout_dirty()` also
  marks paint dirty.

### `veyra-cli`

- `veyra paint <file.html> [--width N] [--height N] [--output
  out.png] [--dump]` — prints item counts per kind, `--dump` prints
  every item with rects/colours/matrices. Without the `skia`
  feature it prints a clear message, exits 1, and writes **no
  file** (verified: no `/tmp/noskia.png` created).
- `veyra paint-fuzz` — mutates HTML+CSS (paint-relevant fragments)
  and runs parse → style → layout → display list (+ rasterize with
  `skia`) under `catch_unwind`.
- Paint benchmarks in `veyra bench` (display-list build + rasterize,
  median of 7; one rasterizer reused across iterations so the numbers
  measure rasterization, not font loading).

## 3. Verification (measured 2026-11-06)

| Check | Result |
|---|---|
| `cargo build` (workspace) | **0 warnings, 0 errors** |
| `cargo build -p veyra-paint --no-default-features` | 0 warnings |
| `cargo build -p veyra-cli --no-default-features` | 0 warnings |
| `cargo test` (workspace) | **174 passed, 0 failed** (baseline 140 + 34 new) |
| `cargo test --features real-text -p veyra-layout` | **30/30** (unchanged) |
| `cargo test --features real-text -p veyra-paint` | **34/34** (incl. real shaper test; +4 shaped-raster tests after the §9 fix) |
| `cargo test -p veyra-engine-api --test paint --no-default-features` | 4/4 (`paint_png` → `None` without skia) |
| `veyra paint` smoke test | `/tmp/smoke.png`, 12,463 bytes; independently decoded with a Python PNG decoder (with unfiltering): red div (255,0,0,255), canvas white, blue div (0,0,255,255), rounded corner white, 12 text pixels |
| `veyra bench` (release) | §4 |
| `paint-fuzz` | **2,000 iterations, 0 panics**, slowest 77,288 µs (#775) |
| `layout-fuzz` (re-run) | 1,000 iterations, 0 panics, slowest 2,591 µs (#356) |
| `css-fuzz` (re-run) | 1,000 iterations, 0 panics, slowest 767 µs (#0) |
| HTML `fuzz` (re-run) | 1,000 iterations, 0 panics, slowest 391 µs (#578) |

New tests: 1 style test (`paint_properties`), 2 paint-engine unit
tests, 17 display-list tests (`tests/display_list.rs`), 10 raster
tests (`tests/raster.rs`, 9 skia-gated pixel tests + `NullRasterizer`),
4 engine integration tests (`tests/paint.rs`).

Raster pixel tests prove: 40×40 red div centre red / corner white;
border pixels; "Hi" renders ≥1 non-blank pixel;
`overflow:hidden` hides overflowing text; opacity 0.5 red over white
≈ (255,127,127); rounded corner leaves the corner canvas; outer
box-shadow is a solid offset rect; PNG signature + IHDR dimensions;
`translate(100px, 0)` moves pixels.

## 4. Benchmarks (release, same sandbox VM as M1–M3)

`veyra bench`, median of 7, 3 warmups. Display-list build times
`build_display_list` from a pre-built layout tree; rasterize reuses
one `TinySkiaRasterizer` (fonts cached) on an 800×600 pixmap
(1,920,000 RGBA bytes).

| Bench | paint-list | Rasterize | Nodes | Items |
|---|---|---|---|---|
| paint-100 | 0.12 ms | 3.78 ms | 114 | 85 |
| paint-1000 | 1.38 ms | 9.81 ms | 1,122 | 841 |
| paint-10000 | 28.46 ms | 71.74 ms | 11,202 | 8,401 |
| paint-inline (5,000 words) | 3.26 ms | 80.59 ms | 4 | 5,001 |
| paint-block (1,000 divs) | 3.10 ms | 17.75 ms | 2,002 | 2,001 |

Reading the numbers:

- Display-list build is ~2.5 µs/node for block-heavy input
  (28.46 ms / 11,202 nodes); the inline case is fast per item
  (5,001 items in 3.26 ms) because fragments share the container
  style lookup.
- Rasterize is dominated by text: paint-inline (5,001 text items)
  takes 80.59 ms — every glyph is rasterized by fontdue and drawn
  with its own `draw_pixmap`; there is **no glyph bitmap cache**.
  Block-heavy rasterize is 17.75 ms for 2,001 items. The 800×600
  canvas fill itself is a small fixed cost (paint-100 rasterize is
  3.78 ms for 85 items).
- The first bench run created a fresh `TinySkiaRasterizer` per timed
  iteration (re-reading/parsing DejaVu from disk each time) and
  reported 40–116 ms; that measured font loading, not rasterization,
  so the bench was fixed to reuse one rasterizer. Both runs are
  recorded here honestly; the table above is the fixed run.

## 5. Known gaps and limitations (not implemented / partial)

- **Images are placeholders, never decoded.** `<img>` and
  `background-image: url(...)` produce `ImagePlaceholder` items
  (rect + label) and a solid `#30363D` rect in the rasterizer. No
  image decoding exists in M4.
- **Box-shadow blur is not drawn.** tiny-skia 0.11 has no blur
  filter; the blur value is recorded in the display list but the
  rasterizer draws a solid offset rect. **Inset shadows are
  recorded but skipped** by the rasterizer (no inner-shadow support).
- **Dotted/dashed/double/groove/ridge/inset/outset borders are
  drawn solid.** The display list records the real style; only the
  rasterizer simplifies.
- **No elliptical border radii.** `border-radius: 10px / 20px` is
  dropped by the style layer; one radius per corner, percentages
  resolve against the border-box **width** (vertical % should use
  height — an M4 approximation).
- **`border-width` is one value for all sides** (M2); paint draws it
  on every side.
- **Inline backgrounds use the innermost element only.** For
  `<span><span>text</span></span>`, only the inner span's background
  paints per fragment; an outer span's background is missed.
- **Text-shadow: first shadow only.** Additional shadows are dropped
  (the value parser flattens comma-separated lists; paint uses the
  first shadow). Same for box-shadow (first shadow only).
- The `Text` item's `shadow` field is always `None` in M4 (a text-shadow
  is emitted as a separate offset Text item instead); the field is
  kept for API stability.
- **Clip + transform is approximate.** The clip mask is built from
  the intersection of clip rects with transformed corners reduced to
  an axis-aligned bounding box.
- **No compositor, no GPU/wgpu surface, no scrolling, no
  incremental repaint** beyond the dirty-flag cache. The display list
  is rebuilt whole when dirty.
- **No grid/table layout, no RTL/bidi** (M3 gaps, unchanged).
- `opacity` on an element whose subtree contains a `PushTransform`
  nests correctly (layer render clones the state), but an opacity
  group inside a clip is composited with the clip mask applied at
  the outer level — edge-case behaviour, untested.

## 6. Decisions (see also `docs/ENGINE_DECISIONS.md`)

- **tiny-skia 0.11 software rasterizer, default ON** (`skia`
  feature), vs wgpu: wgpu stays a compositor item (Phase 2). The
  paint engine needs pixels now; tiny-skia is a pure-Rust software
  rasterizer with no GPU/system dependencies, and the spike proved
  it renders correctly in this sandbox. `NullRasterizer` is the
  always-available fallback; the no-`skia` build still builds and
  dumps display lists.
- **fontdue 0.9 for glyph bitmaps** vs ttf-parser outlines: fontdue
  gives rasterized coverage bitmaps directly (`rasterize(char, px)`),
  which is what a software rasterizer consumes; ttf-parser would
  need an outline-to-bitmap rasterizer written by hand. fontdue is
  used only for bitmaps; shaping stays rustybuzz (real-text) or the
  fallback.
- **Flat display list with push/pop markers** vs a display tree: the
  list is simpler to build from the layout tree, trivially
  serializable for `--dump` and DevTools later, and push/pop
  markers express clip/opacity/transform groups without tree
  bookkeeping. Cost: opacity groups need a sub-list render pass
  (implemented via matching-pop search).
- **`skia` default-ON**: the default build gains three small pure-
  Rust crates (tiny-skia, fontdue, png) and can write real PNGs out
  of the box; `--no-default-features` keeps a zero-dependency paint
  path for embedders that only need display lists.

## 7. Bugs found by the tests (fixed during M4)

1. **New style properties never reached `ComputedStyle`.**
   `validate_value`/`expand_shorthand`/`from_name` all worked in
   isolation, but `compute_element` iterates a hardcoded `all_props`
   list — the M4 properties weren't in it. Found by probing the
   computed style of a test div. Fixed by adding them (same
   extension point M3 used).
2. **`background-image` was `Unknown`.** `PropertyId::BackgroundImage`
   was never added to `from_name`; the declaration was dropped.
   Added with initial `none` and `none | url(...)` validation.
3. **Container background painted twice.** A fragment belonging to
   the container itself (e.g. a `<div>`'s own text) got its
   background from both `paint_box` and `paint_lines`. Fixed by
   skipping the fragment background when the fragment's element is
   the container (`Rc::ptr_eq`).
4. **Test-side mistakes, not engine bugs:** PNG IHDR offsets in the
   test (type at bytes 12..16, not 4..8); a clip test that used
   `margin-top` (margins collapse through the parent and moved the
   text back inside the clip) — switched to `padding-top`.
5. **Real-text feature didn't declare its deps.** `real-text`
   forwarded to `veyra-layout/real-text` but `fontdb`/`rustybuzz`
   weren't dependencies of `veyra-paint`; also `fontdb 0.21`
   `Database::face()` returns `&FaceInfo` (`info.source`,
   `info.index`), not a tuple. Fixed both.

## 8. Coverage vs `docs/M4_PLAN.md`

Every plan item is implemented except the documented limitations in
§5. Deviations from the plan's API contract (all minor, all noted
here):

- `build_display_list(tree, measurer)` takes the measurer for API
  compatibility but shapes with `FallbackShaper` (the measurer is
  unused — font size comes from computed styles).
- `DisplayItem::Text { run, shadow }`: `shadow` is always `None` in
  M4 (shadow emitted as a separate item, per the plan's construction
  text).
- `PaintEngine::paint_with_shaper` added (plan only required
  `paint`); needed for the real-text path.
- `background-image` support required a new `PropertyId`
  (`BackgroundImage`) the plan didn't list — it is a paint property
  in the same sense as the others.
- `BorderRadius` is a shorthand marker only and is **not** in the
  computed-style property list (the longhands carry the values);
  `get_str("border-radius")` returns `None` by design.

## 9. Post-M4 fix: shaped-glyph origin carried in the display list (2026-11-06)

**The bug (was §5, now fixed).** `TinySkiaRasterizer::draw_text`
rendered every glyph with `char::from_u32(g.glyph_id)` +
`font.rasterize(char, size)`. Correct only for `FallbackShaper`
runs, whose glyph id is a Unicode code point. `ShapedTextShaper`
(rustybuzz) glyph ids are font-specific *indices*: the old code
rendered wrong glyphs or nothing for shaped text (Arabic joining,
ligatures, combining marks).

**The fix (surgical, inside `veyra-paint` only; M1–M4 untouched).**

- `display::GlyphId` — `CodePoint(char)` vs `Index(u32)` — replaces
  the bare `u32` in `ShapedGlyph::glyph_id` (field name kept).
  `FallbackShaper` produces `CodePoint`; `ShapedTextShaper` produces
  `Index`.
- `TextRun::font_path: Option<String>` — the exact font file the
  shaper used, from a new `TextShaper::font_path()` trait method
  (default `None`; `ShapedTextShaper` fills it from fontdb
  `File`/`SharedFile` sources, `None` for in-memory `Binary` faces).
  `build_display_list_with_shaper` resolves it once per fragment.
- `TinySkiaRasterizer` loads that exact file for indexed runs
  (per-path font cache, `fonts_by_path`). If the recorded file cannot
  be loaded it falls back to the family/weight-resolved font and
  counts it (`font_path_fallback_count`, once per distinct bad path).
  `CodePoint` glyphs use `font.rasterize`; `Index` glyphs use
  `font.rasterize_indexed`. An index `> u16::MAX` or `>=
  font.glyph_count()` is skipped and counted (`skipped_glyph_count`)
  — `rasterize_indexed` indexes the glyph table directly and would
  panic otherwise (verified from the fontdue 0.9.5 source).
  Positioning/advances are unchanged (exactly as shaped).

**Correction to the original test premise.** Arabic joining changes
glyph *forms*, not the glyph *count*: "مرحبا" (5 chars) shapes to
5 glyphs. The test therefore asserts joining by comparing in-word
glyph ids against the same characters shaped in isolation (they
differ — positional forms), and asserts the count reduction where it
really happens: the lam-alef ligature "لا" (2 chars → 1 glyph).

**New tests** (`crates/veyra-paint/tests/raster.rs`,
`real_text_tests`, `skia` + `real-text` gated; fallback-path tests
unchanged and green):

- `real_shaped_arabic_renders_joined_glyphs` — مرحبا: 5 glyphs,
  positional forms differ from isolated forms, lam-alef ligature
  2→1, **166 non-blank pixels** in the text rect, 0 skipped, 0
  font-path fallbacks.
- `real_shaped_latin_renders` — "Hello": 5 glyphs,
  **254 non-blank pixels** in the text rect, 0 skipped, 0 fallbacks.
- `out_of_range_glyph_index_is_skipped_not_panicking` — index
  `u16::MAX` skipped + counted, pixmap stays blank.
- `unreadable_recorded_font_file_falls_back_and_counts` — recorded
  path `/nonexistent/font.ttf` → fallback counted once, run still
  renders ink via the family-resolved font.

**Verification (measured 2026-11-06):** `cargo build` 0 warnings;
`cargo test --offline` (workspace, default features) **174 passed,
0 failed** (unchanged — the new tests are `real-text` gated);
`cargo test --offline --features real-text -p veyra-paint`
**34/34** (was 30/30); `cargo test --offline --features real-text
-p veyra-layout` **30/30** (unchanged).

## 10. Post-M4 fix #2: paint cache ignored viewport changes (2026-11-06)

**The bug (found by independent verification, not by the M4 tests).**
`PaintEngine` keyed its display-list cache on the layout-tree root
pointer only. The layout engine rebuilds its tree in place, so the
root address is stable across rebuilds — a viewport change therefore
never invalidated paint. User-visible symptom: `veyra paint
--width 400 --height 300` printed `viewport: 400x300` but wrote an
800x600 PNG (the list cached from the earlier `paint()` at the
default viewport). The CLI's `--width`/`--height` flags were parsed
correctly; the cache was the liar.

**The fix (surgical, inside `veyra-paint` + 1 engine-api test).**
`PaintEngine` now keys its cache on (root pointer, `tree.viewport`)
in both `paint()` and `paint_with_shaper()` (`cached_viewport`
field). Regression tests: `paint.rs` unit test
`viewport_change_rebuilds_despite_stable_tree_address` (same tree
value, viewport mutated 800x600 → 400x300 → `paint_count` 1 → 2,
`list.size` 400x300) and engine-api test
`engine_paint_png_after_paint_uses_requested_viewport` (IHDR dims
400x300 after a prior `paint()` at 800x600).

**Verification (measured 2026-11-06):** `cargo test --offline`
**176 passed, 0 failed** (174 + 2 new); `cargo test --offline
--features real-text -p veyra-paint` **35/35**;
`--features real-text -p veyra-layout` **30/30**; `cargo build`
0 warnings. CLI end-to-end, PNG decoded independently (with
unfiltering): `veyra paint --width 400 --height 300` now writes a
400x300 PNG; div pixel (100,50) = (255,0,0,255), canvas (390,290) =
white, 42 non-red pixels inside the div = the white "Hello" glyphs.

## 11. Milestone 8 note: decoded images, no pixmap cache (2026-11-07)

M8 adds `DisplayItem::Image { rect, image: Rc<DecodedImage>,
repeat }` (`<img>` scaled to its layout box, `background-image`
tiled at natural size). The rasterizer (`draw_image`, skia only)
rebuilds the tiny-skia `Pixmap` from the decoded RGBA bytes on
**every** rasterization — there is no pixmap cache keyed by image
yet. Cost is one RGBA → pixmap copy per image per rasterized
frame; with the M5 compositor this happens once per layer
rasterization, not once per presented frame (scrolls re-blit the
cached layer raster, they do not re-rasterize). A pixmap cache
belongs to a future paint-hardening pass, measured against the
M8 bench numbers first (PNG 1000×1000 decode 3.49 ms is the
decode cost; the pixmap rebuild is a memcpy on top of it).
