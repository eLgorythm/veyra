# M256 Plan — Canvas tier 2

Gassed by El 2026-12-28. Audit M246 item 6. Canvas2d core
exists since M240 (canvas_bindings.rs).

## Scope (honest tier 2, audit the code first)
1. ctx state props: filter (parse + apply where paint stack
   honestly supports; unsupported functions recorded, never
   silently claimed), shadowColor/shadowBlur/shadowOffsetX/Y
   (apply in paint), direction, imageSmoothingQuality,
   letterSpacing/wordSpacing, fontKerning/fontStretch/
   fontVariantCaps/textRendering (store + reflect; apply only
   where text stack supports, label rest).
2. createConicGradient (real gradient paint).
3. Path2D (construct from path/commands/SVG string subset,
   use in fill/stroke/clip/isPointInPath).
4. TextMetrics return from measureText (width + actualBoundingBox*
   + fontBoundingBox* honestly derived).
5. createImageBitmap (from Blob/ImageBitmap/canvas/ImageData
   sources honestly available; options subset).
6. OffscreenCanvas + transferControlToOffscreen: only if worker
   seam is honest; otherwise record absent with reason, do not
   fake. captureStream likewise only if real.
7. toDataURL jpeg: encode real JPEG if encoder available in
   tree; otherwise keep PNG but record — never label PNG as jpeg
   silently... check current behaviour first.
8. getContext('webgl'/'webgl2') stays null honest.

## Verification
Gate CDP+BiDi twins + negctl M255 (c2aa2b69), pixel-probe
assertions for shadow/conic/Path2D, prior gates M242-M255,
battery variants, regressions, raw, Gate3, jscompat,
known-fast vs unmoved 50ms pin. Evaluation §1-6, §7 parent.
No commit/push/dashboard.
