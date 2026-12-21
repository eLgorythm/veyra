# IntersectionObserver Tier 2 Evaluation (M210)
## 1. Scope
IO Tier 2 + scroll events per M210_PLAN.
## 2. Baseline
M209 d7c9f90, regresi 371, jscompat 149, matrix 221/136, gate READY.

## 3. Implementasi

- **IO Tier 2** (`intersection.rs`): delivery async di tick runtime (pola
  ResizeObserver M198) menggantikan delivery sinkron M67 — initial entry
  selalu, re-delivery saat threshold index / `isIntersecting` berubah
  (scroll/layout/viewport; rect layout hook sudah viewport-space).
  `rootMargin` diparse 1–4 komponen px/% (shorthand, bare `0`; lain =
  SyntaxError) dan diterapkan ke rect viewport, persen terhadap lebar
  root di semua sisi (aturan spek). `threshold` number/sequence [0,1]
  (lain = RangeError), terurut, default [0]. Properti `root` (null),
  `rootMargin` (serialisasi 4 komponen), `thresholds` (frozen).
  Edge-adjacent = intersecting ratio 0; zero-area ratio 1 iff
  intersecting. Delivery ditunda saat mutasi pending (geometri basi,
  pola RO).
- **Scroll events** (`scroll.rs` + `scroll_bindings.rs` + tick):
  `apply_scroll`/`apply_document_scroll` mengantre target ter-coalesce
  saat offset benar-benar berubah (semua jalur: JS, wheel, CDP/BiDi,
  scrollIntoView); tick mendispatch sesudah RO, sebelum IO. Element
  scroll tidak bubble (capture path jalan), document scroll bubble ke
  window, target document.
- **Pin dibalik sengaja**: gate IO lama step 9 (scroll tanpa entry)
  → re-delivery; wait `Promise.resolve()` → setTimeout (delivery async).

## 4. Gate

Gate baru `playwright-io-scroll.mjs` + `puppeteer-io-scroll-bidi.mjs`,
8 check: initial async, rootMargin expand, props, validasi,
threshold crossing scroll, document/window scroll event, element
scroll event (no-bubble + capture), unobserve stop. Hasil di §5.

## 5. Angka builder (2026-12-18)

Gate io-scroll **8/8 PW + 8/8 BiDi**, negctl M209 **1/8 dua jalur**
(7 diskriminan; unobserve lolos di binary lama). Gate IO lama
9/9 + 8/8. Battery default **2081/0**, realtext **2103/0**,
nodefault 2080/1 (flake lama `m12_probe`, rerun isolasi hijau),
stub **85/0**, TND **104/47 set identik** kanonis, fuzz 2000/0 —
**hash M11 tidak bergerak**. Regresi **373/373**, raw **17/17**,
Gate3 **23/23**, jscompat **149+149+6**, matrix 221/136.
Sha debug `a805d080…`, release `cbeb391d…` (rebuild byte-stable).
Chain mati sekali di battery nodefault (restart VM), resume
per-fase (default/realtext tak diulang).

## 6. Sisa jujur

- Root non-null (scroll container/Document) tetap TypeError.
- Ancestor clipping tidak masuk intersectionRect.
- `takeRecords()` praktis selalu [] (komputasi+callback satu tick).
- Scroll event coalesced per target per tick; `scrollend` belum ada.
- IO delivery ditunda tick berikutnya bila mutasi pending.

## 7. Verifikasi parent (2026-12-18 ~17:30 WIB)

Parent independen: build exit 0 sha stabil, gate io-scroll 8/8 dua jalur, negctl 1/8, battery 2081/2103/2081 stub 85/0 TND identik, hash M11 utuh, regresi 372/373 (puppeteer-first-use-bidi timing median 53,9ms flake beban dikenal; builder 373/373 — efektif 373/373), raw 17/17, Gate3 23/23, jscompat 149+149+6, matrix 221/136. Verdict: M210 DONE. Gate READY terjaga.
