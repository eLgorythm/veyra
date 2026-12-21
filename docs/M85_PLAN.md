# M85 Plan — Canvas 2d (`HTMLCanvasElement` + `CanvasRenderingContext2D`, Tier 1)

Milestone 6 of the finish-everything chain (El 2026-11-13 05:00; M79 PARKED, Bab IV EXCLUDED).
Parent audit: fresh, 2026-11-16, from the repo — NOT from the 2026-11-13 audit
note alone (its `bindings.rs` line numbers are stale; the findings below are
re-verified).

## §0. Decisions, in order — resolve FIRST, report in eval §1

### §0.1 Tier 1 DOES composite into the page (no half-milestone)

A canvas that draws but never shows is a half-milestone and is named as such
in the audit note. Tier 1 composites: the canvas element owns an offscreen
bitmap, and the display builder emits the EXISTING `DisplayItem::Image`
variant (`display.rs:490`: `rect` + `Rc<DecodedImage>`) for canvas nodes —
no new display variant, no new raster path (the `Image` item already scales
the bitmap to the layout box, which is exactly how CSS-sized canvas works).

How the bitmap reaches the display builder (the one genuinely open seam):
the `Image` items for `<img>` are looked up by URL (`display.rs:949`,
`self.images.get(&url.to_display())`). A canvas has no URL, so the builder
plumbs a second, per-tab map keyed by element identity alongside
`set_images` (`paint.rs:76` pattern): `HostState` holds the per-tab canvas
bitmaps (JS-callable side, same place `document_url` lives), snapshotted to
`DecodedImage` at composite time. The exact key type is the builder's call
(the display walk identifies nodes — use whatever stable identity it already
carries; if none exists, fall back to a new `DisplayItem` variant holding the
pixmap and record the choice in eval §1 — do NOT silently pick).

### §0.2 Where the 2d drawing lives

`veyra-js` has NO `veyra-paint` / tiny-skia dependency (verified in its
`Cargo.toml`). The drawing surface lives in `veyra-paint`: a `CanvasSurface`
(name is the builder's) wrapping `tiny_skia::Pixmap` + path / paint /
transform state, exposing `fill_rect` / `clear_rect` / `begin_path` /
`move_to` / `line_to` / `close_path` / `stroke` / `fill` / `save` / `restore` /
`scale` / `translate` / `rotate` + `to_decoded_image()` (RGBA bytes →
`DecodedImage { width, height, rgba }`, `veyra-resource/src/image.rs:12`) +
`to_png_bytes()` (via the existing `encode_png`, `raster.rs:103`, `png`
0.17 already an optional dep of `veyra-paint`). `veyra-js` gains a
workspace-local `veyra-paint` dependency (offline-safe, NO new crates).
The JS binding (`canvas_bindings.rs`) is a THIN wrapper over the surface —
one module, own `install_*`, M81/M82/M83/M84 pattern. The surface's state
machine lives in Rust, per element, never in JS objects (M41/M42 isolation:
no statics, no `OnceLock`).

### §0.3 Sizing + reset

Layout ALREADY treats `canvas` as a replaced element (`inline.rs:715`:
`"img" | "input" | "video" | "canvas" | "iframe"`). Bitmap size =
`width`/`height` attributes, default **300×150** per spec; CSS width/height
scale the displayed box (the `Image` item does this). Setting `width` or
`height` (attribute or IDL) RESETS the bitmap to transparent black AND
clears the context state (spec) — the gate asserts the reset.

### §0.4 Observation: `getImageData` IS Tier 1, `putImageData` is NOT

The audit note listed `getImageData` as Tier 2 with a screenshot-pixel
probe as the alternative. The fresh audit kills that alternative: the gate
harness has NO PNG decoder (screenshot gates check PNG magic + length only,
`playwright-screenshot-mo.mjs:96-101`). `getImageData` is the only honest
pixel read, and it is cheap once the bitmap exists (~30 lines over
`DecodedImage::pixel`). So Tier 1 includes `getImageData` (read-only) +
`toDataURL` (via `encode_png` + the hand-rolled `base64_encode` already in
`file_reader_bindings.rs:95` — reuse it, do NOT write a second encoder).
`putImageData` stays Tier 2 (the reverse write path).

### §0.5 Context identity + unsupported contexts

`getContext('2d')` returns the SAME context object on repeated calls (spec).
`getContext('webgl')` / `'webgl2'` / any unknown id → `null` (documented,
not a throw). `getContext('2d', options)` — the options object is accepted
and IGNORED in Tier 1 (documented).

### §0.6 Colors + state

`fillStyle` / `strokeStyle` accept CSS color strings, resolved through the
engine's existing CSS color parser (named colors, `#rgb`/`#rrggbb`,
`rgb()`/`rgba()` — the parser `veyra-css` already has; do NOT write a
second one). Invalid string → assignment IGNORED, previous value kept
(spec). Non-string values (gradients, patterns) → IGNORED in Tier 1 (no
`CanvasGradient`/`CanvasPattern` objects yet — documented, gate asserts
string colors only). `save`/`restore` stack transform + fill/stroke style
(NOT the current path — spec; `beginPath` clears the path). Transform:
`scale`/`translate`/`rotate` compose onto the current transform matrix,
applied to subsequent drawing.

## §1. Scope: Tier 1 floor (hard)

- `document.createElement('canvas')` → `HTMLCanvasElement` (table entry
  `("HTMLCanvasElement", &["canvas"])` next to `HTMLImageElement` at
  `bindings.rs:1904-1905`, arm in `build_html_tag_proto` at ~1965 calling
  `install_canvas_members` — the `input`/`img`/`a` shape).
- `canvas.width` / `canvas.height` (IDL, reflect attributes, reset on set,
  §0.3). `canvas.getContext('2d')` (§0.5).
- Context: `fillRect` / `clearRect`, `fillStyle` / `strokeStyle` (§0.6),
  `beginPath` / `moveTo` / `lineTo` / `closePath` / `stroke` / `fill`,
  `save` / `restore`, `scale` / `translate` / `rotate`,
  `getImageData(x, y, w, h)` (returns an `ImageData`-shaped plain object:
  `{ width, height, data: Uint8ClampedArray }` — an honest plain object,
  NOT a fake `ImageData` constructor), `toDataURL()` / `toDataURL('image/png')`
  (any other type arg → PNG, documented simplification).
- Compositing per §0.1 (canvas draws show in the page screenshot).

NOT in M85 (Tier 2, listed explicitly, not hand-waved): `fillText` /
`strokeText` / `measureText` (need the text stack), gradients, patterns,
shadows, `drawImage`, `putImageData`, clipping (`clip()`), compositing
modes (`globalCompositeOperation`, `globalAlpha` — `globalAlpha` is a
cheap Tier 2, do NOT smuggle it in), line styles (`lineWidth` etc. —
`stroke` uses a 1px default in Tier 1, documented), `ImageData`
constructor, `createPattern` / `createLinearGradient` / `createRadialGradient`,
`isPointInPath`, `getContext('webgl')` (returns `null`).

## §2. Gates

`cdp-canvas.mjs` (`crates/veyra-devtools/tests/client/`) +
`puppeteer-canvas-bidi.mjs` (`crates/veyra-bidi/tests/client/`), local
fixtures only (no network).

| Group | What |
| --- | --- |
| 1 | presence/shape: `createElement('canvas')` is `HTMLCanvasElement`, `getContext('2d')` is an object, same object twice, `getContext('webgl')`/`'webgl2'`/`'foo'` are `null`, default `width`/`height` 300/150 |
| 2 | drawing: `fillRect` red → `getImageData` pixel `(255,0,0,255)`; `clearRect` → `(0,0,0,0)`; diagonal `stroke` line → a pixel on the line is non-transparent; invalid `fillStyle` ignored (previous color kept); `save`/`restore` restores the transform |
| 3 | reset: draw red, set `canvas.width = 200` → `getImageData` is transparent black and `width` reads 200 |
| 4 | `toDataURL`: starts with `data:image/png;base64,`, decodes (in-page `atob`) to bytes starting with the PNG magic `89 50 4E 47 0D 0A 1A 0A` |
| 5 | compositing: page with a drawn canvas, `Page.captureScreenshot` → PNG magic OK + byte length strictly greater than the same page with an undrawn canvas (coarse signal — see §7 note below) |
| 6 | M71 payoff: `getContext('2d')` callable (was "not a callable function") |

Compositing pixel-exactness: the gate harness cannot decode screenshot
pixels (no PNG decoder — §0.4). The pixel-exact proof of the composited
page is a Tier 2 harness job, NOT faked here. What Tier 1 proves instead:
(a) the bitmap content, pixel-exact, via `getImageData`/`toDataURL`;
(b) the display builder emits an `Image` item for a canvas node with a
bitmap — a Rust unit test following the existing
`img_with_decoded_image_emits_image_item` (`display.rs:1381`) pattern
(`canvas_with_bitmap_emits_image_item`); (c) the screenshot length signal
(group 5). All three are real; none pretends to be a pixel read.

## §3. Tests

`crates/veyra-js/tests/canvas.rs`: Boa-runtime tests (presence, fill/clear
pixels, reset, toDataURL magic, same-context identity, webgl null) + a
pure-Rust test for the surface if it exposes pure helpers (e.g. color
parsing is NOT re-tested — it belongs to `veyra-css`). `veyra-paint`
tests: `CanvasSurface` unit tests (fill rect pixels, transform, save/restore)
+ the display-builder `Image`-item test (§2). Grep both M81-lesson places
for stale canvas-absence tests before and after the build.

## §4. Verification baselines (M84 PARENT numbers — do NOT copy older ones)

Battery: default **1308**, real-text **1328**, no-default **1308**, stub
**45**, TND **70/47**, M11 ✓✓, fuzz **2000/2000** (slowest 16,135 µs).
Regressions baseline **83 → 85** (two new gate scripts join the glob
automatically — verify the count). Raw **9/9**, Gate 3 **23/23**.
Cross-check: new tests × 3 phases must close exactly against the M84 sum
(1308+1328+1308+45+70 = **4059/47**).

Eval: `docs/CANVAS_EVALUATION.md` (§§1–6 builder, §7 "[Parent fills in.]").

## §5. Driver + workflow rules (standing)

- Copy ALL FOUR drivers from `~/workspace/m84-logs-v/` into
  `~/workspace/m85-logs/` and update the hardcoded `L=` in EVERY one
  FIRST, then diff all of them against the previous milestone's before the
  first run (M80 lesson — a driver once overwrote the previous
  milestone's logs).
- Build the binary, not just the libraries (`cargo build --offline`, debug +
  release) before gates. Suites run SEQUENTIALLY; never a second full cargo
  run beside a live one. Each `muse.exec` is a fresh shell: prefix
  `export PATH="$HOME/.cargo/bin:$PATH"` AND `cd ~/workspace/veyra`.
- Gate scripts do NOT rebuild the binary. Gates run on an IDLE VM.
- Brevity guard: ALL long output to log files in `~/workspace/m85-logs/`;
  report back in ONE concise message: files changed, unit/gate/battery/
  regression/raw/Gate 3 numbers, deviations, open items. No pasted logs.
