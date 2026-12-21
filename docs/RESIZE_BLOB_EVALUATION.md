# ResizeObserver + blob URL — evaluasi M198

## 1. Audit parent

Lihat `docs/M198_PLAN.md`. Keduanya absen total.

## 2. Scope & gate

Scope plan M198. Gate Playwright+BiDi diskriminan per-check
vs binary M197 `d6742d0`.

## 3. Implementasi

- `ResizeObserver` Tier 1 (`crates/veyra-js/src/resize.rs`,
  pola `intersection.rs`): registry per-realm di `HostState`,
  ctor callback callable, observe/unobserve/disconnect,
  options.box content-box (default)/border-box/
  device-pixel-content-box (invalid = TypeError), target
  wajib Element. Initial entry ASYNC di tick runtime sesudah
  rAF; entry berikutnya saat ukuran box teramati berubah.
  Entry {target, contentRect (DOMRectReadOnly, x/y =
  padding+border), borderBoxSize, contentBoxSize,
  devicePixelContentBoxSize} — box size array frozen
  [{inlineSize, blockSize}]. Border box dari layout hook;
  content box = border inset padding+border computed
  (px + keyword border; %/em/rem baca 0, limitasi tercatat).
  DPR=1 jadi device-pixel = content. Loop: callback mutasi
  DOM + tick berikutnya ada perubahan tak terkirim →
  window error event "ResizeObserver loop completed with
  undelivered notifications." dan delivery lanjut tick itu;
  mutasi tanpa perubahan ukuran = tanpa error.
- Geometry freshness (temuan builder): `tick_js` tidak
  layout dulu, dan `await_promise_fast` tick runtime
  langsung 10x sebelum layout engine — RO initial sempat
  melaporkan ukuran pra-mutasi (400 bukan 200, repro
  tercatat). Fix dua lapis: delivery tunda selama flag
  `mutated` pending; `Engine::tick_js` konsumsi flag +
  `note_dom_mutation` + `layout_before_js` sebelum tick.
- Blob URL: registry `blob_urls` di `SharedDocState`
  (per-tab/frame; worker + sandbox tab yang sama berbagi,
  jadi worker bisa mint dan page fetch URL-nya).
  `URL.createObjectURL(blob)` → `blob:<origin>/<uuid>`
  (origin dokumen, `null` bila opaque), statics di ctor URL
  sehingga window + worker dapat; argumen non-Blob
  TypeError. `revokeObjectURL` hapus entri, unknown no-op.
  Loader: fetch + XHR intercept skema `blob:` sebelum
  same-origin/CORS/hook — GET/HEAD saja, status 200,
  content-type dari blob type, content-length, final_url =
  blob URL, type basic; revoke/unknown/POST = gagal jujur
  (fetch reject TypeError, XHR error status 0). Isolasi
  antar tab: registry tab lain miss → reject (gate 13).
- Pin flip: `fetch_companions.rs` typeof create/revoke,
  legacy-surface-batch check 9, fetch-companions check
  presence[7..8] (dua twin) — absent → present M198.

## 4. Gate & negctl

Gate baru `playwright-resize-blob.mjs` +
`puppeteer-resize-blob-bidi.mjs`, 14 check per-check:
surface/validasi, initial async + entry shapes
(padding/border), callback resize style, border-box vs
content-box saat padding berubah, unobserve/disconnect,
loop error + delivery lanjut, viewport resize (Playwright;
BiDi tak punya setViewport — twin pakai container resize,
label jujur), blob shape+fetch MIME, bytes/HEAD/POST
reject, revoke/unknown, XHR blob + revoked, dynamic img
no-load pin, isolasi tab, worker createObjectURL + page
fetch blob worker (worker fetch absent pin).
Hasil: 14/14 dua jalur. Negctl binary M197
(`addae6fa`): 0/14 dua jalur, per-check diskriminan.

## 5. Battery & regresi

Battery penuh (log `~/workspace/m198-logs-v/`): default
1967/0 (run pertama 1966/1 = pin flip fetch_companions,
rerun fase default sesudah flip; log pertama disimpan
`battery-default-pinflip.log`), realtext 1987/0,
nodefault 1967/0, stub 83/0, TND 104/47 set identik
kanonis M160 (diff kosong), fuzz exit 0, M11 style +
geometry exit 0. Regresi 349/349 (347 + 2 gate; run
pertama 348/1 pin legacy-surface, resume sesudah flip
349/0), raw 17/17, Gate3 23/23, jscompat 141/0/0 dua
jalur + 6/6. Matrix 221/136 (ResizeObserver + blob URL
VERIFIED, gate-capability check OK). Sha debug
`28a5f2f1`, release `7294b26f` (rebuild sesudah battery
byte-identik).

## 6. Deviasi & follow-up

- Dynamic img/script/link loading tidak ada di Veyra
  (semua skema, bukan hanya blob:) — blob img dinamis
  dipin no-load jujur (complete=false, naturalWidth=0),
  bukan difake. Blob URL navigation top-level tidak
  dibangun (di luar jalur; catat).
- Worker `fetch` tidak ada (deviasi pra-M198) — worker
  createObjectURL jalan, fetch blob dari worker belum.
- RO: tanpa `ResizeObserverEntry`/`ResizeObserverSize`
  ctor (entry plain object, pola IO), padding %/em/rem
  baca 0, re-observe update box + re-arm initial,
  delivery tunda satu tick selama mutasi pending.
- Blob registry per-frame: blob URL frame anak tak bisa
  di-fetch frame induk (registry SharedDocState terpisah)
  — belum digate, catat.
- IntersectionObserver tidak disentuh (luar scope);
  document.write tetap parkir.

## 7. Parent verdict

PASS — M198 DONE & parent-verified 2026-12-15 ~12:34 WIB.
Verifikasi independen parent `~/workspace/m198-logs-v2/`:
sha cocok persis builder; gate 14/14 dua jalur, negctl 0/14;
battery default 1966/1, realtext 1986/1, nodefault 1966/1
(merah tunggal `m12_probe`, flake lama dikenal), stub 83/0,
TND set identik kanonis, fuzz/M11 hijau; regresi **349/349**,
raw 17/17, Gate3 23/23, jscompat 141/0/0 dua jalur + 6/6.
Matrix 221/136, CDP 95/16, BiDi 40.
Adjudikasi riset 2026-12-15: loop detection RO heuristik
tanpa aturan kedalaman spek — diterima sebagai deviasi
tercatat, follow-up depth-rule; bukan blocker Tier 1.
Deviasi §6 diterima.
