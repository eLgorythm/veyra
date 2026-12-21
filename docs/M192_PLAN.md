# M192 Plan — Playwright gate bump 1.66.0 + background page

El gas 2026-12-12 18:46 WIB. Baseline HEAD `85978d5` (M191),
regresi 325/325, jscompat 121/0/0, matrix 213/115, CDP 93/16.
Changelog 1.66.0 sudah dibaca (riset 2026-12-12, aturan El).

## 1. Audit parent

- Pin `playwright-core 1.65.0` di dua client package.json
  (devtools + bidi), package-lock ter-track, node_modules
  gitignored. npm registry reachable, 1.66.0 ada.
- `Target.createTarget` (server.rs) hanya baca `url` +
  `browserContextId`; `background` diabaikan diam-diam →
  `newPage({background:true})` tetap foreground. Model active
  tab ada (`browser.active_tab()`, `Page.bringToFront`).
- Risiko flip bump (driver-side, bukan engine): cookie path
  default RFC 6265, aria snapshot `[required]` + option label,
  `locator.waitForFunction` promise semantics.

## 2. Scope

1. Bump pin 1.65.0 → 1.66.0 dua client + lock + install.
   Puppeteer pin tidak disentuh.
2. `background:true` jujur: createTarget dengan background
   TIDAK mencuri active tab; tanpa background tetap foreground
   (perilaku lama). `Page.bringToFront`/`Target.activateTarget`
   tetap bisa mengaktifkan page background. Buktikan via gate:
   page A aktif → newPage background B → A tetap aktif
   (observable: bringToFront semantics / evaluate target /
   urutan context.pages() sesuai yang bisa diamati jujur —
   builder pilih observable yang benar-benar membedakan,
   jangan gate yang lolos di binary lama).
3. Gate baru `playwright-background-page.mjs` (CDP; BiDi tidak
   punya konsep ini — satu gate, regresi 325→326). Negctl vs
   binary M191: check background gagal.
4. Regresi penuh di bawah 1.66: flip apa pun diadjudikasi —
   gate yang assert perilaku driver lama diperbaiki gate-nya
   dengan catatan, engine tidak dibengkokkan. `locateOnlyVisible`
   dipin di gate baru bila murah.
5. Matrix/docs: pin dicatat; baris background page bila ada.

Di luar scope: Puppeteer bump, screencast, document.write
Tier 2, M79, Bab IV.

## 3. Verifikasi builder

Battery penuh, TND 47 identik, regresi (harap 326), raw 17,
Gate3 23, jscompat, lib, matrix. Log `~/workspace/m192-logs/`,
parent `m192-logs-v/`. Eval `docs/PLAYWRIGHT_166_EVALUATION.md`
§§3–6 builder, §7 parent. Dashboard live-update. Tidak commit.
PENTING insiden M191 (issue 151): driver verifikasi jangan
dobel — cek proses sebelum launch, satu pohon saja.
