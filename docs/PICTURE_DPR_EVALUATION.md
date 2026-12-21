# Picture + DPR Evaluation (M215)
## 1. Scope
Kandidat A per M215_PLAN.
## 2. Baseline
M214 2f71c9e, regresi 380, jscompat 149, matrix 221/136, gate READY.

## 3. Implementasi
- Core `img_element_source_url`: `<picture>` preceding `<source>` tree-order, media via caller (veyra-css), type supported-set skip, sizes source>img, DPR-aware candidate. Konsumen: loader collect, dynamic scan, apply_image_sizes, paint, JS currentSrc/complete/natural.
- `window.devicePixelRatio` cell nyata (default 1); per-tab TabJs preserved; CDP deviceScaleFactor diterima (pin cdp-media-query + cdp-metrics-override dibalik), clear→1; BiDi `browsingContext.setViewport` + `emulation.setScreenOrientationOverride` baru.
- IDL HTMLSourceElement (src/srcset/sizes/media/type/width/height) + HTMLPictureElement.
## 4. Gate
playwright-picture-dpr 8/8, puppeteer-picture-dpr-bidi 8/8, negctl M214 0/8 dua jalur.
## 5. Battery/regresi
Battery 2087/0, realtext 2108/1 flake lama measurer_counters (hijau isolasi), nodefault 2087/0, stub 85/0, TND 104/47 set identik, fuzz 2000/2000, hash M11 utuh. Regresi efektif 382/382 (380 + 2 pin flip dsf rerun hijau; framelocator-depth flake hijau resume). Raw 17/17, Gate3 23/23, jscompat 149+149+6, matrix 221/136 tak berubah.
## 6. Sisa jujur
Frame-realm DPR tetap 1 (main/sandbox ikut); raster screenshot tetap 1x (DPR hanya selection+IDL, bukan skala piksel); source width/height tak memengaruhi layout aspect-ratio; preload scanner picture belum; orientation override diterima tanpa state.

## 7. Parent verdict (2026-12-19)
PASS. Sha identik builder. Gate 8/8 dua jalur negctl 0/8. Battery 2087/2109/2087 stub 85 TND identik fuzz 2000 hash M11 utuh. Regresi 382/382. Raw 17/17 Gate3 23/23 jscompat 149+149+6 matrix 221/136.
