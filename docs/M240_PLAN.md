# M240 Plan — canvas2d core completion (butir terakhir tier-1 audit M231)
Baseline M239: battery 2149/0, regresi efektif 429/430.
Ada sekarang (canvas_bindings.rs 632 baris): getContext('2d'), fillRect,
clearRect, beginPath/moveTo/lineTo/closePath/fill/stroke, fillStyle/
strokeStyle, save/restore, translate/rotate/scale, getImageData, toDataURL.
Audit: docs/API_GAP_AUDIT_M231.md bagian Canvas/media.

Scope core:
- Path: arc, arcTo, rect, roundRect, ellipse, bezierCurveTo,
  quadraticCurveTo, clip; strokeRect.
- Transform: transform, setTransform, resetTransform, getTransform
  (DOMMatrix readback jujur).
- State: lineWidth, lineCap, lineJoin, miterLimit, lineDashOffset,
  setLineDash/getLineDash, globalAlpha, globalCompositeOperation
  (mode yang benar-benar didukung rasterizer; tak didukung jangan palsu),
  imageSmoothingEnabled, canvas backref, font/textAlign/textBaseline
  sejauh text di bawah.
- Paint: createLinearGradient, createRadialGradient, createPattern
  (addColorStop, dipakai fillStyle/strokeStyle nyata di raster).
- Image: drawImage (canvas/img/bitmap sumber yang ada, 3/5/9 arg),
  putImageData, createImageData, toBlob.
- Text: measureText (TextMetrics width nyata dari measurer yang ada),
  fillText, strokeText.
- Query: isPointInPath, isPointInStroke; reset().
Semua harus benar-benar menggambar ke raster yang sama dengan
getImageData/toDataURL/screenshot — bukan API permukaan. State
save/restore mencakup state baru. Nilai invalid diabaikan sesuai spek
(setter diam), argumen non-finite diam, IndexSizeError/NotSupportedError
di tempat spek memintanya.
Di luar scope eksplisit (absen tetap absen): filter, shadow*,
createConicGradient, captureStream, transferControlToOffscreen,
letterSpacing/wordSpacing/fontKerning/textRendering, Path2D bila
belum ada (audit dulu; bila murah dan benar boleh masuk, laporkan).
Gate 8 CDP + 8 BiDi dengan cek piksel nyata (getImageData sesudah
gambar), negctl binary M239. Full suites, dashboard live, no commit.
