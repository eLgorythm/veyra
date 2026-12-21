# Playwright 1.66 bump + background page — Evaluation (M192)

## 1. Scope

Pin playwright-core 1.65.0→1.66.0, `newPage({background:true})`
jujur. Plan: `docs/M192_PLAN.md`.

## 2. Audit (parent, 2026-12-12)

createTarget mengabaikan `background`; model active_tab ada.
Changelog dibaca riset 2026-12-12.

## 3. Implementation (builder)

- Pin playwright-core 1.65.0→1.66.0 exact, dua client + lock.
  Puppeteer tidak disentuh. `ws@8.23.1` kini terdeklarasi di
  devtools client (sebelumnya extraneous; npm prune memecah
  4 gate + jscompat-cdp — dashboard 152, rerun hijau).
- Foreground dipisah dari active-tab routing:
  `Browser::foreground_tab_id` (veyra-core); new_tab =
  foreground, close foreground jatuh ke tab aktif.
  `Target.createTarget background:true` mengembalikan
  foreground ke tab sebelumnya SEBELUM navigate (load script
  sudah membaca hidden). BiDi `browsingContext.create
  background` diteruskan juga.
- Observable: `document.visibilityState`/`document.hidden`
  baru, cell engine-synced (`Engine::sync_visibility` di
  tab_js access + create/bringToFront).
- `Target.activateTarget` baru (= bringToFront by id);
  CDP 93→94 methods/16 domains.

## 4. Gate results (builder)

`playwright-background-page.mjs` **8/8**: foreground visible;
background hidden termasuk at-load; foreground tetap visible;
background functional; bringToFront flip dua arah; plain
newPage mencuri foreground; pages() lengkap. Negctl vs
M191: **2/8** (visibilityState absen). Risiko flip 1.66
(cookie path/aria/waitForFunction): tidak ada flip di regresi
selain insiden ws (bukan perilaku driver).

## 5. Deviations / follow-ups (builder)

- Tanpa `visibilitychange` event saat flip foreground.
- `document.hasFocus()` tetap selalu true (M38).
- locateOnlyVisible: tidak ditemukan di types 1.66.0 —
  tidak dipin.

## 6. Full-suite numbers (builder)

Battery 1963/1983/1963/83 bersih, TND 104/47 set identik
kanonik, fuzz+m11 exit 0. Regresi 322/4 di run pertama
(ws prune, dashboard 152) → rerun 4 gate hijau = efektif
**326/326**. Raw 17/17, Gate3 23/23, jscompat BiDi 121/0/0,
CDP rerun 121/0/0, both 6/6, lib veyra-js 371/371 +
workspace 1023/0, matrix 214/116, CDP 94/16.
Sha debug 23ec557d…, release 92244d0c….

## 7. Parent verdict

PASS (parent, 2026-12-12). Rebuild paksa sha persis builder
(23ec557d/92244d0c). Gate parent 8/8, negctl vs M191 2/8.
Battery parent 1963/1983/1963/83 bersih, TND 104/47 set
identik, regresi 326/326, raw 17/17, Gate3 23/23, jscompat
121/0/0 dua jalur + 6/6, lib exit 0, matrix 214/116, CDP
94/16. Tidak ada flip perilaku Playwright 1.66; insiden ws
prune (152) fix deklarasi. Deviasi: tanpa visibilitychange.
