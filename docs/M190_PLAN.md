# M190 Plan — Nested frameLocator click via CDP (DOM.resolveNode realm)

El gas 2026-12-12 06:55 WIB. Baseline: HEAD `15eeff5` (M189 `73b7d57` +
testing re-run 8 build), regresi 323/323, jscompat 121/0/0, matrix
212/114, CDP 93/16, battery 1963/1983/1963/83, TND 104/47.

## 1. Temuan (build 12 tes re-run 8, T8-02)

`playwright-framelocator-depth.mjs` check 2 PIN: nested
`page.frameLocator('#mid').frameLocator('#leaf').locator('#btn').click()`
timeout, tidak mendarat. Twin BiDi mendarat. Asimetri driver.

## 2. Audit parent (probe 2026-12-12, binary M189 `860cd726…`)

- boundingBox nested BENAR: `{x:24,y:24,w:56,h:19.2}` (leaf rect 8,8 +
  leaf iframe 8,8 + mid iframe 8,8). Quads/offset bukan masalah.
- `page.mouse.click(52,33)` mendarat (`__clicks=1`), `click({force:true})`
  mendarat. Hit-test + dispatch bukan masalah.
- Click normal: visible/stable OK, scroll OK, lalu Playwright
  "element was detached from the DOM, retrying" sampai timeout.
  Itu `error:notconnected` dari `_checkFrameIsHitTarget`
  (playwright-core coreBundle): per frame ancestor ia ambil
  `frame.frameElement()` → boundingBox → `describeIFrameStyle`
  evaluateInUtility; gagal = notconnected.
- `frameElement()` CDP = `DOM.getFrameOwner(frameId)` lalu
  `DOM.resolveNode(backendNodeId, executionContextId=<parent utility>)`.
- Root cause: server arm `DOM.resolveNode`
  (`crates/veyra-devtools/src/server.rs`) memvalidasi
  `executionContextId` lalu MEMBUANGNYA; `frame_id` hanya dari
  `params.frameId` (Playwright tidak mengirimnya) → engine
  `dom_resolve_node(None, …)` membungkus node di runtime TOP.
  Untuk nested, owner element (`#leaf`) hidup di dokumen mid —
  objectId realm top, dievaluasi di konteks mid → gagal.
  Single-level lolos karena owner di dokumen top.
  Return objectId juga selalu bare, tidak pernah frame-tagged
  (`f<frame>:<id>`), padahal `callFunctionOn` tanpa contextId
  mengandalkan tag itu (M179).

## 3. Scope fix

1. Server `DOM.resolveNode`: turunkan frame dari
   `executionContextId` via `frame_for_context`, teruskan ke engine,
   tag objectId balikan `f<frame>:<id>` bila frame child.
2. Engine `dom_resolve_node`: bila `frame_id` None tapi node hidup di
   dokumen child frame, bungkus di runtime pemiliknya dan laporkan
   frame-nya ke server (signature boleh berubah; actor ikut).
   Node top tetap bare/top persis seperti sekarang.
3. Audit arm DOM lain yang menerima objectId/executionContextId
   (`describeNode`, `getContentQuads`, `getBoxModel`,
   `scrollIntoViewIfNeeded`, `setFileInputFiles` bila ada) — perbaiki
   hanya yang terbukti salah realm dengan cara sama; catat sisanya.
4. Gate: flip PIN check 2 `playwright-framelocator-depth.mjs` jadi
   positif (click mendarat, `__clicks===1`), tambah nested fill
   (`#inp`) di kedua driver depth bila twin BiDi setara; regresi
   tetap 323 (gate yang sama, check bertambah) — laporkan angka persis.
5. Negctl: gate depth CDP lawan binary M189 harus gagal di check
   click (PIN lama membuktikan; jalankan ulang sebagai bukti).

Di luar scope: postMessage, deviasi M184 lain (CSS eksternal child,
touch/wheel, paint child), document.write Tier 2, M79, Bab IV.

## 4. Verifikasi builder

Battery penuh, TND set 47 identik, regresi penuh, raw 17, Gate3 23,
jscompat dua jalur, lib, matrix check. Log mentah di
`~/workspace/m190-logs/` (builder), parent verifikasi independen di
`m190-logs-v/`. Eval `docs/NESTED_FRAMELOCATOR_CDP_EVALUATION.md`
§§3–6 builder, §7 parent. Dashboard live-update. Builder tidak commit.
