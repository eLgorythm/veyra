# M85 Evaluation — Canvas 2d Tier 1 (`HTMLCanvasElement` + `CanvasRenderingContext2D`)

## §1. What shipped

Tier 1 `HTMLCanvasElement` + `CanvasRenderingContext2D` —
`docs/M85_PLAN.md`. `fillRect`/`clearRect`,
`fillStyle`/`strokeStyle`, `beginPath`/`moveTo`/`lineTo`/
`closePath`/`stroke`/`fill`, `save`/`restore`,
`scale`/`translate`/`rotate`, `width`/`height` (IDL, reflect
attrs, reset on set), `getImageData`, `toDataURL`, + real
compositing into the page via the existing
`DisplayItem::Image`. No new crates: the drawing surface is
`CanvasSurface` in `veyra-paint` over `tiny_skia::Pixmap`
(tiny-skia 0.11, already a `veyra-paint` dep); `veyra-js`
gains a workspace-local optional `veyra-paint` dep behind
the `js` feature, plus a direct `veyra-resource` dep (for
`Rc<DecodedImage>` in the snapshot).

### §0 decisions, in order

- **§0.1 Compositing seam — per-tab bitmap map, NO new
  `DisplayItem` variant.** The fallback was NOT needed: a
  stable element key exists. `HostState` gains
  `canvas_surfaces: HashMap<usize, CanvasSurface>` (node-ptr
  key — the same precedent as `input_state` and
  `set_intrinsic_sizes`) + `canvas_bitmaps_dirty: bool`.
  `BoaRuntime::take_canvas_bitmaps()` returns
  `Some(HashMap<usize, Rc<DecodedImage>>)` only when dirty,
  clearing the flag; `canvas_bitmaps_snapshot()` returns the
  live map regardless of dirtiness, flag untouched. The
  engine installs the map into the paint engine
  (`set_canvas_bitmaps`, whole-map replace, paint-dirty
  only) from two sites: `after_js_for` (active tab only —
  a background tab's drawings stay in its own runtime until
  it becomes active) and `Engine::paint()` (tab-change
  re-sync, because bare tab switches go through NO engine
  hook — CDP actors call `browser_mut().switch_to_tab`
  directly). `BuilderCtx` gains `canvas_bitmaps`, threaded
  through `build_display_list_with_shaper_and_images` +
  `build_display_list_with_images`; `paint_box` emits
  `DisplayItem::Image { rect: bb, image, repeat: false }`
  for a canvas with an entry, NOTHING for one without (an
  undrawn canvas is transparent, never a placeholder).
  Navigation clears the map (`setup_js_for`, active tab
  only — a lazy background-tab setup must not wipe the
  active tab's map) and `clear_data` does too.
- **§0.2 Surface sizing — no fixed size at creation, no
  `setAttribute` deviation.** Every op calls
  `ensure_size(w, h)` from the CURRENT width/height attrs
  (default 300×150); mismatch → `resize()` (blank pixmap +
  cleared state). Observationally identical to the spec
  reset, including `setAttribute('width'/'height')` after
  context creation. The snapshot ALSO re-reads live attrs
  per surface (`snapshot_canvas_bitmaps_locked` →
  `canvas_attr_size`, `pub(crate)`), so a resize lands
  even with no draw since; generic `setAttribute`/
  `removeAttribute` in `bindings.rs` set
  `canvas_bitmaps_dirty = true` when the node is a canvas
  and the attr is width/height (same for the IDL setters).
- **§0.3 Layout — minimal canvas branches mirroring
  `<img>`.** `is_canvas_element()` added in `veyra-dom`
  next to `is_image_element()`. Attr width/height win,
  else spec defaults 300/150; height preserves the bitmap
  ratio under CSS-constrained width like `<img>`; the
  height ATTRIBUTE beats the ratio (a presentational hint =
  specified height, same order as `<img>`). One REAL fix
  found while sizing: the UA stylesheet said `img {
  display: inline-block; }` only, so a bare canvas was a
  plain inline and `shrink_to_fit` stayed false → it
  filled the available width (800px in the probe). The UA
  sheet now says `img, canvas { display: inline-block; }`.
- **§0.4 `getImageData` IS Tier 1** (read-only; the gate
  harness has NO PNG decoder — screenshot gates check magic
  + length only — so `getImageData` is the only honest pixel
  read). `toDataURL` via the existing `encode_png` +
  hand-rolled `base64_encode` (`file_reader_bindings.rs:95`,
  made `pub(crate)`).
- **§0.5 `getContext('2d')` returns the SAME object**
  (stored in refs as `__canvas_ctx_<ptr>`); `webgl`/
  `webgl2`/unknown → `null`; options object accepted and
  ignored.
- **§0.6 Colors via the engine's existing CSS color
  parser** (`parse_color`); invalid string ignored
  (previous kept), non-string (gradients/patterns) ignored;
  `save`/`restore` stack transform + fill/stroke style,
  NOT the path.
- **§0.7 One genuine engine bug found by the gate, fixed
  in-tree (see §5).** The first Gate 1 run was 24/25: the
  compositing length signal failed — both screenshots
  byte-identical, all white, while `getImageData` proved
  the surface held red pixels. Root cause:
  `ensure_compositor` rebuilds layers only when
  `compositor_dirty` is set, and the canvas path marked
  paint-dirty only. Fix: both map-install sites
  (`after_js_for`, `Engine::paint()` re-sync) now also call
  `mark_paint_dirty()` — the canvas semantic (style/layout
  untouched, display list + layers stale). After the fix,
  Gate 1 is 25/25 on both drivers.

### Files

- **New:** `crates/veyra-paint/src/canvas.rs` (536 lines
  incl. 13 unit tests), `crates/veyra-js/src/
  canvas_bindings.rs` (603 lines),
  `crates/veyra-js/tests/canvas.rs` (371 lines, 12 tests),
  `crates/veyra-devtools/tests/client/cdp-canvas.mjs` (277
  lines, 25 assertions),
  `crates/veyra-bidi/tests/client/
  puppeteer-canvas-bidi.mjs` (264 lines, 25 assertions —
  bodies diff-identical to the CDP gate, generated by
  `~/workspace/m85-logs/make-bidi-gate-canvas.py`).
- **Edited:** `crates/veyra-paint/src/lib.rs` (export
  `CanvasSurface`, `DEFAULT_WIDTH/HEIGHT`, `MAX_PIXELS`,
  `#[cfg(feature = "skia")]`), `crates/veyra-paint/src/
  display.rs` (`canvas_bitmaps` threaded through both
  builders + `BuilderCtx`, canvas branch in `paint_box`, 2
  new tests), `crates/veyra-paint/src/paint.rs`
  (`canvas_bitmaps` field + `set_canvas_bitmaps`),
  `crates/veyra-dom/src/node.rs` (`is_canvas_element`),
  `crates/veyra-layout/src/lengths.rs` + `layout.rs`
  (canvas attr branches, 5 new tests),
  `crates/veyra-style/src/computed.rs` (UA sheet `img,
  canvas { display: inline-block; }`),
  `crates/veyra-js/Cargo.toml` (optional `veyra-paint` in
  the `js` feature + direct `veyra-resource`),
  `crates/veyra-js/src/lib.rs` (`mod canvas_bindings`),
  `crates/veyra-js/src/runtime.rs` (`HostState` fields +
  `take_canvas_bitmaps` / `canvas_bitmaps_snapshot` /
  `snapshot_canvas_bitmaps_locked`),
  `crates/veyra-js/src/file_reader_bindings.rs`
  (`base64_encode` → `pub(crate)`),
  `crates/veyra-js/src/bindings.rs` (table entry +
  `build_html_tag_proto` arm + `setAttribute`/
  `removeAttribute` dirty hooks),
  `crates/veyra-engine-api/src/lib.rs` (`canvas_tab`
  field, `after_js_for` install, `paint()` re-sync,
  `setup_js_for` + `clear_data` clears, §0.7
  `mark_paint_dirty` calls).

## §2. Design and deviations

- **Surface (`veyra-paint/src/canvas.rs`,
  `#[cfg(feature = "skia")]`).** Fields: `pixmap:
  Option<SkPixmap>` (None at 0-size), CTM `SkTransform`,
  fill/stroke `PaintColor`, path as `Vec<PathSeg>`
  (MoveTo/LineTo/Close — rebuilt into a tiny-skia `Path` on
  each fill/stroke, so the same path can be filled then
  stroked), saved-state stack (transform + fill + stroke,
  NOT path). Methods: `new`/`resize`/`ensure_size`,
  `fill_rect` (negative w/h normalised by flipping;
  non-finite → no-op), `clear_rect` (fill_rect with
  `BlendMode::Clear`), `begin_path`/`move_to`/`line_to`/
  `close_path`, `fill_path`/`stroke_path` (1px `Stroke`,
  no-op on empty path), `save`/`restore`, `scale`/
  `translate`/`rotate` (CTM post-multiplied:
  `ctm.pre_concat(m)` — tiny-skia `concat(a, b)` = a∘b, so
  `pre_concat` is the canvas post-multiply; `from_rotate`
  takes DEGREES, canvas `rotate(radians)` converts via
  `to_degrees()`), `pixel` (demultiply),
  `image_data(x, y, w, h)` (straight RGBA, clamped,
  transparent outside), `to_decoded_image()`,
  `to_png_bytes()` (via `encode_png` on a veyra-paint
  `Pixmap`). Pixel cap: total pixels > 2^24 → `RangeError`
  (documented). 0-size canvas: ops no-op, `toDataURL`
  returns `"data:,"`.
- **Binding (`canvas_bindings.rs`).** `install_canvas_members`
  on the canvas proto; `canvas.width`/`height` IDL
  accessors (parse f64, finite + 0..=2_147_483_647 →
  floor → set attribute + reset surface via ensure_size
  on next op; else ignore — documented);
  `getContext('2d')` creates the context object once
  (native data `CanvasCtxData { node: NodeRef }` via
  `ObjectInitializer::with_native_data_and_proto`). Context
  methods downcast `this` to `CanvasCtxData`, look up the
  surface by node ptr. `fillStyle`/`strokeStyle` via
  `parse_color` + `PaintColor::from_css`, getter via
  `CssColor::rgba(...).to_css()` (`#rrggbb` opaque, else
  `rgba(...)`). `getImageData(x, y, w, h)`: zero OR negative
  w/h → `IndexSizeError` (HTML Standard step 1; named
  `Error`, M84 `throw_named` convention — module-local copy
  of crypto's `named_error`). This was a post-Gate-1 fix
  from the parent's spec audit: the first build threw only
  for negative sizes and returned an empty 0×0 `ImageData`
  for zero sizes; the unit test carried the same stale
  expectation ("Zero-size reads are empty, not an error")
  and was corrected with it — both zero-width and
  zero-height now assert the throw. Returns plain object
  `{width, height, data: Uint8ClampedArray}` via
  `AlignedVec` + `JsArrayBuffer::from_byte_block` +
  `JsUint8ClampedArray::from_array_buffer` (crypto
  pattern). `toDataURL()`: `data:image/png;base64,…`,
  other type args → PNG (type ignored, documented).
  **Correction found while writing: `toDataURL` is a
  CANVAS method (`HTMLCanvasElement`), NOT a context
  method — it lives only on the canvas proto.** Numeric
  args: missing/undefined → NaN (no-op for drawing);
  getImageData args via ToNumber→`as i32` (NaN→0, huge
  values saturate instead of wrapping — documented
  approximation).
- **The `get_from_refs` trap (M83 §5) is handled:**
  `getContext` identity checks `!existing.is_undefined()`
  explicitly, because `get_from_refs` returns
  `Some(undefined)` for missing keys.
- **Documented deviations from the plan / spec:**
  `toDataURL` always PNG (type arg ignored); 2^24-pixel cap
  → `RangeError`; getImageData int args saturate instead of
  wrapping mod 2^32; no `DOMException` yet (named `Error`
  objects, M84 convention); `digest`-style algorithm
  coercion N/A here. NOT in M85 (unchanged): `fillText`/
  `strokeText`/`measureText`, gradients, patterns, shadows,
  `drawImage`, `putImageData`, clipping, compositing modes,
  `lineWidth` (stroke is 1px), `ImageData` constructor,
  `createPattern`/`createLinearGradient`/
  `createRadialGradient`, `isPointInPath`, `webgl` (null).
- **No OnceLock, no statics holding JS values.** All
  per-tab state lives in `HostState` / the paint engine;
  the one process-wide constant is `MAX_PIXELS` (a plain
  `u32`).

## §3. Gates

- **Gate 1 CDP (`cdp-canvas.mjs`): 25/25 + ALL OK**
  (first run 24/25 — the compositing signal failed on the
  §0.7 compositor bug; fixed in-tree, re-ran green).
  Re-run AFTER the §2 getImageData zero-size fix (one
  throw branch + one unit-test expectation): still 25/25,
  unit canvas still 12/12.
  Groups: (1) presence/shape 8, (2) drawing 8
  (fill/clear/diagonal-stroke/invalid-style/save-restore),
  (3) reset 4, (4) `toDataURL` 2 (PNG-magic prefix
  `data:image/png;base64,iVBORw0KGgo` + length), (5)
  compositing 2 (screenshot PNG magic + drawn screenshot
  strictly larger than the same page undrawn), (6) M71
  payoff 1. Local fixtures only.
- **Gate 1 BiDi (`puppeteer-canvas-bidi.mjs`): 25/25 +
  ALL OK.** Same assertion bodies as the CDP gate
  (verified diff-identical after de-indent), generated by
  `~/workspace/m85-logs/make-bidi-gate-canvas.py` (adapted
  from the M84 generator: canvas paths, markers, header,
  fixture HTML carrying the `#c` canvas).
- **Compositing pixel-exactness is NOT faked:** proven by
  (a) `getImageData`/`toDataURL` pixels (groups 2–4), (b)
  the Rust unit test `canvas_with_bitmap_emits_image_item`
  (display builder emits the `Image` item) +
  `canvas_without_bitmap_paints_nothing`, (c) the
  screenshot length signal (group 5). A pixel-exact
  screenshot read is a Tier 2 harness job.
- **Unit tests:** `veyra-js --test canvas` **12/12**;
  `veyra-js --lib` **139/139** (M84 baseline unchanged);
  `veyra-paint` **51/51** across its targets (canvas
  surface 13 incl. transform direction verified
  empirically — translate-then-fillRect lands at the
  translated pixel — + both display tests); `veyra-layout`
  canvas tests **5/5** (bare 300×150, attr 200×50,
  CSS-width ratio, height-attr-beats-ratio,
  CSS-size-beats-attrs); `veyra-style` **64/64** (UA sheet
  change did not move M11 hashes).
- **Four unit-test failures during the build were all test
  bugs, fixed in the tests, engine untouched (except the
  §0.7 gate find):** (1) `[null].join('|')` renders null
  as `""` — webgl-null checks now use separate `===
  null` asserts; (2) pixel (8,8) lies ON the diagonal
  stroke — the transparent check moved to (9,5); (3) a
  leftover `scale(2,2)` leaked into the rotate part —
  wrapped in save/restore; (4) the y=0 stroke half-covers
  row-0 pixels over the earlier blue rect (correct AA —
  `(128,0,127,255)` is exactly 50% red over blue) — the
  stroke line moved to y=0.5 so it fully covers row 0. A
  10×10 grid probe confirmed save/restore + translate
  paint exactly `RR...BB...` (probe file deleted after
  use).

## §4. Results

Battery (02:20:36–02:34:47 UTC, full re-run from scratch
after a VM restart killed the first attempt mid
true-no-default — the first attempt's completed phases
agreed: default 1338/0; realtext 1357/1, the one failure
the known `m18_microbenchmark_split_sane` flake, which
passes in isolation):

- default **1338/0** (M84 1308 + 30 new: 12 JS canvas +
  13 paint canvas + 5 layout);
- realtext **1358/0** (M84 1328 + 30);
- no-default **1338/0**;
- stub **45/0**;
- true-no-default **70/47** (failure set byte-identical
  to M84 — diff empty);
- M11 style ✓ + geometry ✓;
- fuzz **2000/2000**, 0 panics, slowest 15,149 µs.
- Cross-check: 1338+1358+1338+45+70 = **4149/47** =
  M84 4059/47 + 90 (30 new tests × 3 phases).
- The first battery attempt (01:53:35 UTC) died on a
  **disk-quota link failure** (`ld: Disk quota exceeded`)
  in the nodefault/stub phases: `target/` had grown to
  ~300G apparent (`deps` 283G + `incremental` 15G). Fix
  was deleting `target/debug/incremental` (pure cache);
  63G free afterwards. The re-run above is clean.
  NOTE for the parent: this battery ran on the tree
  BEFORE the §5 getImageData zero-size fix (one throw
  branch + one unit-test expectation); unit + gates were
  re-run after the fix (§3).

### Regressions / raw / Gate 3 (final tree, fix included)

- Regressions **84/85** — only failure
  `playwright-wikipedia.mjs` (the known environmental
  flake: DEBUG binary, 10 s timeout, live Wikipedia).
  Isolated proof (release binary, 30 s timeout, same
  script otherwise): `{"ok":true,"ms":11101,"title":
  "Internet - Wikipedia","bodyChars":146700}` — passes
  in 11.1 s, just over the gate's 10 s. Both canvas gates
  pass inside the suite (`reg-cdp-canvas.mjs.log` and
  `reg-bidi-puppeteer-canvas-bidi.mjs.log` both ALL OK).
- Raw **9/9**.
- Gate 3 **23/23** (6 CDP + 17 BiDi).

## §5. Findings and follow-ups

- **The compositor invalidation gap (§0.7) is the one
  real finding.** The paint engine and the compositor have
  SEPARATE dirty flags; anything that changes only the
  display-list contents (no style/layout change) must set
  BOTH, or the compositor keeps rasterizing the old list.
  `mark_paint_dirty()` is the correct call — it sets both.
  Future Tier 2 canvas work (`putImageData`, `drawImage`,
  animations) rides the same two install sites, so it
  inherits the fix; any NEW display-list-only mutation
  path must remember the compositor half.
- **The UA-sheet `img`-only rule was a latent sizing
  trap** for any future replaced element: a bare canvas
  rendered 800px wide before the fix. If another replaced
  tag is added, check the UA sheet first.
- **Tiny-skia transform notes (verified from source +
  empirically):** `concat(a, b)` = a∘b (b applied first);
  `pre_concat(other)` = self∘other = canvas post-multiply;
  `from_rotate` takes DEGREES.
- **Tier 2 primitives already exist (verified, not M85
  work).** `parse_color` in `veyra-css` already handles
  `hsl()`/`hsla()` (`value.rs:296`, `parse_hsl_args`), so
  Tier 2 gradient/pattern colour stops need no new colour
  parsing. In tiny-skia 0.11.4 (vendored source):
  `PixmapMut::draw_pixmap` (`painter.rs:469`, via
  `Pixmap::draw_pixmap` at :150) is the `drawImage`
  primitive, and `Mask::fill_path` (`mask.rs:253`) is the
  clip primitive — both exist, neither is wired yet.
  `putImageData` (needs the write path into the surface + dirty flag),
  `drawImage`, `fillText`/`measureText` (needs the text
  shaper in the paint crate), gradients/patterns, clipping,
  `globalAlpha`/`globalCompositeOperation`, `lineWidth`,
  `ImageData` constructor, `createObjectURL` for canvas
  blobs (needs the M83 blob-registry milestone),
  pixel-exact screenshot comparison (harness PNG decoder),
  `DOMException` constructor (re-point canvas errors +
  crypto errors + abort reason when built).

## §6. Next

M86 (SVG `createElementNS`) is next in the queue. M85's
canvas surface + compositing seam are the foundation for
Tier 2 canvas (text, images, patterns) — none of it is
authorised yet. The Puppeteer 25.16.0 → 25.17.0 upgrade +
gate re-runs (M62/M38/M67/M42/M60/M61) remain separate work
after the chain, as does the blocked storage-login re-test
(self-signed cert).

## §7. Parent verification (independent, own runs, `~/workspace/m85-logs-v/`)

Parent's own runs on the FINAL tree (post-fix; unlike the builder's
battery, which ran pre-fix). Builds: debug + release, both exit 0
(`cargo build --offline`).

- **Unit:** `veyra-js --test canvas` **12/12**; `veyra-js --lib`
  **139/139**; `veyra-paint` **51/51** across its targets (24+17+10);
  `veyra-layout` **124**; `veyra-style` **64**. All match the builder.
- **Gate 1:** CDP **25/25 + ALL OK**, BiDi **25/25 + ALL OK** (26
  ` OK` lines each, the 26th being the `ALL OK` line itself; zero
  failures). Assertion bodies verified identical modulo indentation:
  24 `eq(` calls each, same text, and the 4 page-side `evaluate`
  payloads byte-identical after whitespace normalisation. The
  "diff-identical" claim holds for the ASSERTION bodies — the driver
  scaffolding differs as it must (CDP connect vs BiDi spawn).
- **Battery** (02:57:09–03:22:16 UTC, ~25 min — slower than the
  builder's ~14 min under different VM load; tallies are what
  matter): default **1338/0**, realtext **1358/0**, no-default
  **1338/0**, stub **45/0**, true-no-default **70/47** (failure set
  byte-identical to M84 — diff empty), M11 style ✓ + geometry ✓,
  fuzz **2000/2000**, 0 panics, slowest 13,229 µs. Cross-check:
  1338+1358+1338+45+70 = **4149/47** = M84 4059/47 + 90 (30 new
  tests × 3 phases) — closes exactly. No flake this run (the
  builder's first attempt hit the known `m18_microbenchmark_split_sane`
  flake; it did not recur in either of our final runs).
- **Regressions 85/85, fail=0** — BETTER than the builder's 84/85:
  the Wikipedia flake passed this run, and the suite grew 83 → 85
  exactly as expected (two new canvas gates, both ALL OK in-suite).
- **Raw 9/9. Gate 3 23/23** (6 CDP + 17 BiDi).
- **Probes 11/11 `firstFailure: null` on both drivers** (inside the
  regression run). API checklist now reads `"canvas 2d":"context"`
  on both drivers (M71: "not a callable function"). `"svg element"`
  still throws — that is M86.

### §7.1 Adjudications

- **§0.7 compositor bug — REAL, fix verified in code.** The two
  map-install sites (`after_js_for`, `Engine::paint()` re-sync) call
  both `set_canvas_bitmaps` AND `mark_paint_dirty()` (engine-api
  `lib.rs:1554/1563` and `:5085/5090`); the dirty-flag split (paint
  vs compositor) is exactly as the builder describes. The gate's
  compositing signal (drawn screenshot strictly larger than
  undrawn) passes on both drivers in my own runs. §5's lesson
  stands: any future display-list-only mutation path must set
  BOTH halves.
- **getImageData zero-size fix — verified in code and in the
  final-tree runs.** `canvas_bindings.rs:418` now reads
  `sw <= 0 || sh <= 0` with the `IndexSizeError` throw at :421.
  My battery, regressions, raw and Gate 3 all ran on the final
  tree; the builder's battery did not, but the fix is one throw
  branch + one test expectation, and unit (12/12) + both gates
  (25/25) were re-run post-fix by both of us. Accepted.
- **The "13 canvas tests" count, clarified.** `canvas.rs` holds
  11 `#[test]`s; the 13th canvas-named pair is the two
  `canvas_background_*` tests in another veyra-paint module, and
  the 2 display tests are separate again. Totals reconcile
  (51 = 24+17+10); eval §3's wording is loose, the numbers close.
- **§5 truncated sentence, repaired by the parent.** The
  `putImageData` lead-in had been cut ("needs the write path
  into the surface + dirty flag)" with no subject); fixed in
  place above.
- **Disk-quota incident (builder, §4) — standing note.** `target/`
  had grown to ~300G apparent (`deps` 283G + `incremental` 15G)
  and killed a link with `Disk quota exceeded`. Deleting
  `target/debug/incremental` (pure cache) freed the run; disk now
  59G free. If a future link dies on quota, check `target/`
  size first — incremental is always safe to delete.
- **VM restart #13** killed the builder's first battery attempt
  mid true-no-default; the re-run from scratch is the tally that
  counts, per standing rule.
- **No new external crates.** `veyra-paint` is an optional dep
  behind the `js` feature (`veyra-js/Cargo.toml:14,35`),
  `veyra-resource` direct (:37); tiny-skia 0.11 was already a
  `veyra-paint` dep. Install order comment and no-statics rule
  intact (`bindings.rs:7060-7072`); zero `OnceLock` in
  `veyra-js` (only the rule's own comment mentions it).

### §7.2 What is NOT proven

- Compositing pixel-exactness at the screenshot level is still
  unproven by design (no PNG decoder in the harness) — proven
  instead by `getImageData`/`toDataURL` pixels + the display
  unit test + the length signal, per §3. A pixel-exact
  screenshot read remains a Tier 2 harness job.
- `toDataURL` always-PNG, the 2^24-pixel cap, and the
  saturating getImageData int conversion are documented
  deviations, not verified against any external oracle — they
  are the plan's stated simplifications and the gates assert
  only the documented behaviour.
- No live-site canvas test exists (all fixtures local); the
  probes' 11/11 only shows the M71 sites still load.

### §7.3 Verdict

**M85 DONE.** Tier 1 Canvas 2d ships: a real context, real
drawing, real compositing, and the M71 "not a callable
function" is gone on both drivers. The one genuine engine bug
the milestone found (compositor invalidation) is fixed in-tree
with the lesson recorded. Nothing in the parent verification
contradicts the builder's §§1–6.
