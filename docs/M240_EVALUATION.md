# M240 Evaluation — canvas2d core completion

Plan: `docs/M240_PLAN.md`. Baseline M239 (`163be73`):
battery 2149/0, regressions effective 429/430 (one known
timing flake), TND 104/47 (canonical set except the known
M227 rename), M11 hashes unmoved, gate READY. This was the
last tier-1 item from the M231 API gap audit.

## What was already there (audit)

M85 Tier 1: `getContext('2d')` (identity-cached),
`fillRect`/`clearRect`, `beginPath`/`moveTo`/`lineTo`/
`closePath`/`fill`/`stroke`, `fillStyle`/`strokeStyle`
(solid colours only), `save`/`restore`,
`translate`/`rotate`/`scale`, `getImageData`, `toDataURL`
(always PNG), `width`/`height` IDL with bitmap reset, and
compositing of the bitmap into the page frame. The surface
was a thin tiny-skia pixmap wrapper with no path geometry
beyond lines, no clip, no dash/alpha/composite state, no
gradients/patterns, no images, no text. Everything below
draws into the SAME pixmap `getImageData`/`toDataURL`/
screenshot read back — no surface-only API.

## What was built

- **Raster core** `crates/veyra-paint/src/canvas.rs`
  (rewritten): full drawing state (CTM, fill/stroke paint,
  line width/cap/join/miter, dash + offset, globalAlpha,
  composite, smoothing, font/align/baseline, clip mask)
  cloned whole by `save`/`restore`. Path segments
  move/line/quadratic/cubic/close; `arc`/`ellipse`
  flattened with sweep normalisation (incl. full turn),
  `arcTo` tangent geometry, `rect`, `roundRect` per-corner
  elliptical radii with flip + scale-down, `clip` via mask
  intersection, fill nonzero/even-odd, stroke with
  dash/cap/join.
- **Paint**: solid / linear gradient / radial gradient /
  pattern as one `CanvasPaint`. Gradient specs are shared
  `Rc<RefCell>` with the JS `CanvasGradient`, so
  `addColorStop` after assigning `fillStyle` is live.
  Shader geometry is user-space (follows the CTM at paint
  time). Patterns tile manually through a geometry mask so
  repeat/repeat-x/repeat-y/no-repeat are exact (tiny-skia's
  pattern shader has one spread mode and Pad smears).
- **Composite**: all 26 spec modes. The five Porter-Duff
  modes that erase the destination where the source is
  transparent (`source-in`, `source-out`,
  `destination-in`, `destination-atop`, `copy`) render the
  source into a full-size layer and composite manually
  inside the clip — path-coverage blending alone would
  wrongly preserve the destination outside the shape, and
  tiny-skia's mask only scales source alpha so it cannot
  bound the erasure. A no-op draw (invalid geometry, empty
  gradient) does not erase.
- **Images**: `drawImage` 3/5/9 args from canvas (snapshot,
  self-draw safe) and decoded `<img>` (new engine
  image-pixels hook over the shared image cache), source
  clipping with proportional dest adjustment, negative-size
  flips, smoothing quality, alpha/composite/clip/CTM.
  `putImageData` (dirty rect, ignores CTM/clip/alpha/
  composite), `createImageData`, `ImageData` constructor
  (both overloads, caller-array identity preserved),
  `toBlob` async PNG via generic job (zero-size → null).
- **Text**: `measureText` real fontdue advances,
  `fillText`/`strokeText` through a coverage-masked temp
  pixmap (gradient/pattern paint, maxWidth condense,
  align/baseline), `font` shorthand subset parse +
  normalised serialisation, invalid font ignored.
- **Bindings** `crates/veyra-js/src/canvas_bindings.rs`
  (rewritten): every method/accessor above plus
  `transform`/`setTransform` (6-arg, DOMMatrixInit dict,
  DOMMatrix, no-arg identity)/`resetTransform`/
  `getTransform` (real DOMMatrix), `canvas` backref,
  `isPointInPath` (CTM ignored, fill rule)/
  `isPointInStroke` (dash ignored), `reset()`.
  `fillStyle`/`strokeStyle` getters return the cached JS
  value, so gradient/pattern identity survives and
  save/restore mirrors it; a resize (IDL or setAttribute)
  clears it. Numeric state is stored f64 so getters read
  back exactly (`globalAlpha` 0.7, dash lists).
  `ImageData`/`CanvasRenderingContext2D`/`CanvasGradient`/
  `CanvasPattern` interface objects installed (illegal
  constructors for the latter three).
- **Spec error/silence split**: negative arc/ellipse/arcTo
  radius, radial-gradient radius, addColorStop offset,
  getImageData zero size, drawImage zero source size →
  `IndexSizeError`; non-finite gradient args, negative/
  non-finite dash entries → `NotSupportedError`;
  unparseable addColorStop colour / pattern repetition →
  `SyntaxError`; roundRect negative radii or >4 radii →
  `RangeError`; invalid setters (lineWidth, miterLimit,
  globalAlpha, lineCap/Join, composite, align/baseline,
  font, fill/stroke colour) silently ignored; non-finite
  draw arguments silently no-op. `createPattern` returns
  null for a zero-size/broken/not-yet-loaded source where
  `drawImage` throws `InvalidStateError` (broken) or
  no-ops (not yet loaded).

## Evidence

- Gate `playwright-canvas2d.mjs` + BiDi twin
  `puppeteer-canvas2d-bidi.mjs`: **8/8 + 8/8**, every check
  asserting real pixels via `getImageData` (paths/clip/
  even-odd, transforms, dash/alpha/composite incl.
  whole-bitmap copy/destination-in, gradients/patterns,
  drawImage 3/5/9 + img + ImageData + toBlob, text,
  isPoint/reset/save-restore, spec errors + absent
  surface). Negctl vs the M239 binary
  (`~/workspace/m240-logs/veyra-m239-negctl`): **0/8 both
  paths**.
- Existing M85 canvas gates (`cdp-canvas.mjs`,
  `puppeteer-canvas-bidi.mjs`) still pass unmodified.
- Unit: `veyra-paint` canvas tests **17/17** (incl. new
  whole-bitmap composite + clip-bound erasure test).
- Battery: default **2154/0**, realtext **2176/0**,
  nodefault **2154/0**, stub **89/0**, TND **104/47**
  exit 101 (failed set = canonical 47 except the known
  M227 rename, verified by name), fuzz 2000 iterations
  0 panics, M11 style+geometry exit 0, hashes unmoved.
  Two incidents on the way, both fixed and rerun: the
  first battery attempt panicked in img tests
  (`RefCell already mutably borrowed` — a `borrow_mut()`
  temporary in a match scrutinee at the second
  `cache_loaded_image` site held the image cache across
  an arm that borrows it again; bound the result first,
  same shape as the first site), and two stale M85 test
  pins flipped deliberately to spec behaviour
  (`fillStyle` object-toString DOMString conversion;
  `getImageData` negative size flips the rect instead of
  throwing). A service restart killed the nodefault
  compile mid-chain; resumed from that phase (realtext
  already green on final source, not rerun), default
  rerun in full after the pin flips.
- Regressions **432/432** clean first pass (430 baseline
  + the 2 new canvas2d gate scripts; modern-probe and
  puppeteer-first-use both green in-suite this run),
  raw **17/17**, Gate3 **23/23**, jscompat **149+149+6**.
- Binary sha256 stable pre/post battery: debug
  `26e99369d0a3b2bd24089d2002c550d530dd5e49f7213fa7d7d1b132ddff2652`,
  release
  `a884cb874189bfc296992031da6450c7a45f19f296545ff36a9cc6efa2d6f817`.
  Full chain logs in `~/workspace/m240-logs/`
  (`run-all-m240.sh` + `run-resume-m240.sh`).

## Honest remainders

- Absent on purpose (never faked): `filter`, `shadow*`,
  `createConicGradient`, `captureStream`,
  `transferControlToOffscreen`, `OffscreenCanvas`,
  `Path2D` (audited: the surface path is not exposed as a
  reusable object — deferred, not cheap-and-correct),
  `letterSpacing`/`wordSpacing`/`fontKerning`/
  `textRendering`, `direction` (start/end = left/right),
  `CanvasPattern.setTransform`, `imageSmoothingQuality`.
- `toDataURL`/`toBlob` always PNG (no JPEG/WebP encoder);
  type/quality arguments accepted and ignored.
- Radial gradients map onto tiny-skia's two-point conical
  shader (start radius folded into stop positions — exact
  for concentric circles, approximate otherwise);
  degenerate gradients (identical endpoints/circles, empty
  stops) paint nothing.
- Patterns snapshot the source bitmap at creation (later
  source mutation does not propagate); pattern phase is
  integer-rounded under fractional transforms.
- `strokeText` is a dilated-coverage ring approximation
  (fontdue exposes no glyph outlines); dash/cap/join/miter
  do not shape it. Text shaping is per-codepoint advances
  (no ligatures/kerning/bidi); family resolution is the
  page rasterizer's DejaVu/Liberation candidates with
  bold/italic variants, unknown families fall back.
  `measureText` bounding-box fields beyond `width` are
  approximations from font size.
- `drawImage` sources: canvas + decoded img only. Video
  throws `InvalidStateError` (no decoded frames exist);
  a detached `new Image()` never loads (M211 dynamic
  loading scans the document — recorded remainder there),
  so it draws as not-yet-loaded until inserted and loaded.
  Cross-origin tainting is not modeled (no origin-clean
  flag on the bitmap; `getImageData`/`toDataURL` never
  throw `SecurityError`).
- Caps (M206, unchanged): surface/ImageData over
  16,777,216 pixels → `RangeError` instead of OOM;
  oversize `width`/`height` setter on a live surface
  throws and leaves the attribute untouched.
- `ImageData` width/height/data are own non-writable
  properties (not prototype getters); `colorSpace` absent
  (settings argument accepted and ignored, always sRGB).

## §7 Parent verdict

(parent fills)

## §7 Parent verdict (2026-12-25)
DONE parent-verified. Sha debug 26e99369 cocok; gate parent 8/8 CDP +
8/8 BiDi cek piksel nyata; battery parent 2154/0. Builder: negctl
M239 0/8 dua jalur, regresi 432/432 bersih first pass, TND 104/47
identitas kanonis kecuali rename M227, M11 hash tak bergerak, raw
17/17, Gate3 23/23, jscompat 149+149+6, paint unit 17/17.
Antrean tier-1 audit M231 bersih total dengan milestone ini.
Sisa jujur: filter/shadow/conic/captureStream/Offscreen/Path2D absen,
toDataURL/toBlob selalu PNG, radial non-konsentris aproksimasi,
pattern snapshot, strokeText aproksimasi ring, shaping per-codepoint,
drawImage canvas/img saja, tainting cross-origin belum dimodelkan.
