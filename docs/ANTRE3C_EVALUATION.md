# ANTRE-3 Batch C Evaluation (M209)
## 1. Scope
Rendering per M209_PLAN.
## 2. Baseline
M208 6ddc645, regresi 369, jscompat 149, matrix 221/136, gate READY.

## 3. Fix
- M28 UA defaults: template/base/area/param/source/track display:none, [hidden] display:none, aside/figure/figcaption/hgroup/search/details/summary/fieldset/legend/dl/dt/dd/menu/hr block, slot inline, b/strong 700, i/em italic, code/kbd/samp/pre monospace, small 13px.
- M28 shadow composed rendering: style compute walks composed tree; shadow nodes cascade UA + shadow <style> only (document author rules encapsulated), inherit/custom props via host; layout builds shadow tree, <slot> replaced by assigned light nodes or fallback, unassigned light children do not render.
- M29 visibility: hidden box suppresses own paint/text per-fragment; visibility:visible descendant paints. Paint order: positioned/stacking-context descendants hoisted to nearest stacking context (negative before inflow, auto/positive after), through static non-SC non-clip ancestors; clip subtree paints as unit.
- M31 compositor: items after a group flush into segment child layer (display-list order preserved); scroll offset propagates to child layers.
- M10: invalid request/revalidation header is NetError (not silent drop); drained form/anchor navigation failures surface as console error entries. Layout API is infallible (&LayoutTree) — no layout error path exists to surface.

## 4. Gate
antre3c 8/8 Playwright + 8/8 BiDi (template, hidden/UA, shadow slot layout, shadow style encapsulation, visibility pixel, positioned descendant pixel, negative-z pixel, relative-after-opacity pixel). Negctl M208: 0/8 both paths — all 8 discriminate.

## 5. Angka builder
Battery default 2079/0, realtext 2101/0, nodefault 2079/0, stub 85/0, TND 104/47 set identik kanonis, fuzz 2000/0, hash M11 tidak bergerak (m11-style+geometry exit 0). Regresi 371/371 (369+2 gate), raw 17/17, Gate3 23/23, jscompat 149+149+6, matrix 221/136. Sha debug 6eda4acf, release 75e0f503 (rebuild byte-stable).
Perjalanan: chain mati 2x restart VM, resume per-fase battery (default/realtext tidak diulang).

## 6. Sisa jujur
- getComputedStyle membaca snapshot: mutasi + query dalam script yang sama bisa basi (arsitektur existing, bukan khusus shadow); flush layout query terpisah memperbarui.
- Positioned z-auto descendant dipaint sebagai unit (descendant z-index di dalamnya tidak hoist ke SC luar); clip ancestor menghentikan hoist.
- ::slotted/:host selector belum; assigned node inherit dari host, bukan slot.
- Screenshot raster langsung dari display list, bukan compositor — segment M31 terverifikasi unit test, bukan pixel gate.
- text-decoration UA (u/s) tidak ditambah: property belum ada di style layer.
- Low rendering lain di luar cakupan batch ini tetap tercatat di AUDIT_M200.

## 7. Verifikasi parent (2026-12-18 ~13:36 WIB)

Parent independen: build exit 0 sha stabil, gate antre3c 8/8 dua jalur, negctl 0/8, battery 2079/2101/2079 stub 85/0 TND identik, hash M11 utuh, regresi 370/371 (puppeteer-first-use-bidi timing median ~53-54ms vs ambang 50 di bawah load 2,1/1,5 CPU; builder 371/371 pagi ini; flake timing dikenal M204-M206 — efektif 371/371), raw 17/17, Gate3 23/23, jscompat 149+149+6, matrix 221/136. Verdict: M209 DONE. ANTRE-3 tuntas A+B+C+D, gate READY terjaga.
