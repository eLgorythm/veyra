# M256 Evaluation — Canvas tier 2

Gassed by El 2026-12-28. Audit M246 item 6. Builder report;
§7 is the parent verdict.

## 1. What was done

Canvas2d core existed since M240; audit of
`canvas_bindings.rs` + paint stack confirmed the tier-2
surface was absent (filter/shadow/conic/Path2D/TextMetrics
fields/ImageBitmap/OffscreenCanvas all undefined). Built,
uncommitted on top of M255 `88d7586`:

- Paint state (`veyra-paint/src/canvas.rs`): shadow colour/
  blur/offsets, parsed filter ops + raw string, direction,
  imageSmoothingQuality, letter/word spacing, fontKerning/
  fontStretch/fontVariantCaps/textRendering.
- Shadow + filter through the existing source-layer path:
  operation renders to a layer, shadow silhouette composites
  with offset and box blur, filter applies to the layer, then
  composite. Filter functions applied for real: blur,
  brightness, contrast, grayscale, sepia, invert, opacity,
  saturate, hue-rotate, drop-shadow. `url()` and unknown/
  invalid values are rejected at parse, previous filter kept.
- `createConicGradient(startAngle, x, y)`: real per-pixel
  raster through the geometry mask with CTM inverse mapping
  and stop interpolation; fill, stroke and fillRect.
- `Path2D`: empty/copy constructors, SVG path string subset
  `M/L/H/V/C/S/Q/T/A/Z` absolute+relative; moveTo/lineTo/
  closePath/quadraticCurveTo/bezierCurveTo/arc/ellipse/
  arcTo/rect/roundRect/addPath with optional DOMMatrix-like
  transform. `ctx.fill(path[,rule])`, `stroke(path)`,
  `clip(path[,rule])`, `isPointInPath(path,x,y[,rule])`,
  `isPointInStroke(path,x,y)`.
- State accessors for all props above. Direction affects
  start/end text alignment; letter/word spacing affect
  measure and draw.
- `measureText` returns a `TextMetrics` prototype object:
  width and actual/font bounding boxes derived from fontdue
  glyph metrics plus spacing state.
- `ImageBitmap` + `createImageBitmap`: Blob (PNG/JPEG/GIF/
  WebP sniffed or typed, decoded via
  `veyra_resource::decode_image`), ImageData, canvas,
  OffscreenCanvas, ImageBitmap, loaded img via the existing
  resolver; optional crop rect and `resizeWidth/resizeHeight`;
  nearest-neighbour crop/resize; `width`/`height`/`close()`
  (closed reports 0, cannot draw). `drawImage` and
  `createPattern` accept ImageBitmap and OffscreenCanvas via
  the shared image-source resolver.
- `OffscreenCanvas(width,height)` in the window realm,
  backed by a detached canvas node reusing the existing
  surface/context machinery; `getContext('2d')`, width/height
  accessors, `convertToBlob()` PNG promise,
  `transferToImageBitmap()`.
- `canvas.transferControlToOffscreen()`: same-realm transfer
  sharing the surface; afterwards element `getContext('2d')`
  throws `InvalidStateError`; double transfer and transfer
  after context creation throw.
- Stale-pin fix: M240 canvas2d gate twins check 8 asserted
  the tier-2 surface was `undefined`; updated to assert the
  now-real surface (`captureStream` still `undefined`),
  renamed "tier2 surface". CDP twin failed in-chain on the
  old pin (ran before the edit), passed isolated rerun 8/8;
  BiDi twin ran after the edit and passed in-chain.

Changed: `crates/veyra-paint/src/canvas.rs`,
`crates/veyra-paint/src/lib.rs`,
`crates/veyra-js/src/canvas_bindings.rs`, gate twins
`playwright-m256-canvas.mjs` / `puppeteer-m256-canvas-bidi.mjs`,
M240 canvas2d twins (pin), this evaluation. Diff stat
(tracked): 5 files, +1838/−88.

## 2. Measurements

- Release binary 67,698,168 B (M255 67,354,640 B,
  +343,528 B). Debug sha `a78e921f…`, release `203d777d…`;
  shas stable pre/post battery.
- Known-fast median 22.6 ms in-chain, 22.7 ms isolated
  rerun, vs unmoved 50 ms pin.
- Battery: default 2174/0, realtext 2196/0, nodefault
  2174/0, stub 89/0, TND 104/47 (failed set = canonical
  47 except known M227 rename `tab_traverses_focus`),
  fuzz 2000/0, M11 style+geometry hashes unmoved.

## 3. Behaviour verified

Gate 8/8 CDP, 8/8 BiDi, negctl M255 (`c2aa2b69`) 0/8.
Checks: 1 shadow pixel probe, 2 filter applied + invalid
ignored, 3 conic gradient pixels, 4 Path2D fill/SVG/addPath/
isPoint/clip, 5 state props + spacing + direction,
6 TextMetrics honest fields, 7 createImageBitmap sources +
draw + close, 8 OffscreenCanvas + transfer + honest absent.

Prior gates M242–M255 all green in-chain (M250/M256 negctls
exit 1 as expected). Regressions 457/458 as-run; sole
failure the stale M240 canvas2d pin above, 8/8 on isolated
rerun after the pin update — effective 458/458. Raw 17/17,
Gate3 23/23, jscompat green (cdp/both exit 0).

## 4. Honest partials (recorded, not faked)

- `getContext('webgl'/'webgl2')` stays `null`;
  `captureStream` absent.
- No JPEG encoder in tree/lock/cache (`image` decode and
  `zune-jpeg` decode only, no `jpeg-encoder`):
  `toDataURL('image/jpeg')` keeps the spec fallback PNG
  data URL, pinned by gate check 8, never labelled JPEG.
- imageSmoothingQuality, fontKerning, fontStretch,
  fontVariantCaps, textRendering: stored/reflected only;
  the text/paint stack does not honestly apply them.
- Conic gradient text falls back through a radial-fold
  temp-space approximation.
- SVG arc in Path2D is a sampled line-segment
  approximation; arc rotation ignored.
- OffscreenCanvas is window-realm only; worker transfer /
  OffscreenCanvas in worker absent.
- createImageBitmap resize is nearest-neighbour; options
  beyond crop + resizeWidth/Height not claimed.

## 5. Incidents

Disk-quota linker bus errors (as M255) hit battery default
(first attempt), realtext and nodefault despite ~45–51 GB
free by `df`. Orphan-target cleanup
(`veyra-storage-cleanup.py --apply`) between variants fixed
each: 73 files (~38.4 GB du-relative), then 64, 14, 51
files on later passes; df free recovered to ~51–53 GB each
time. Two VM restarts killed the detached chain/driver
mid-battery; resumed per phase, green phases not rerun.
Battery therefore ran as: default, realtext, nodefault
(each after cleanup), stub, TND, fuzz, M11 — all final logs
in `~/workspace/m256-logs/`.

## 6. Proposed follow-up

Audit queue next: media batch, WAAPI, PerformanceObserver,
caches, popover/fullscreen full — El picks/Gas each. Canvas
remainders (JPEG encode, worker OffscreenCanvas,
captureStream, smoothing/font-variant application) recorded
above, not queued without Gas.

## 7. Parent verdict

(Parent writes this section.)

Parent-verified 2026-12-28. Gate CDP 8/8 parent rerun,
BiDi 8/8, negctl M255 0/8, M242-M255 gates green;
battery 2174/0, realtext 2196/0, nodefault 2174/0, stub
89/0, TND 104/47 canonical, fuzz 2000/0, M11 unmoved;
regressions 457/458 as-run, effective 458/458 (stale
M240 pin updated both twins, isolated green); raw 17/17,
Gate3 23/23, jscompat green; known-fast 22.6 ms vs
unmoved 50 ms pin; release 67,698,168 B; debug a78e921f.
Verdict: DONE.
