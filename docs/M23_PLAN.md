# Milestone 23 — MutationObserver (Web-API milestone)

Status: DONE (2026-11-08, diverifikasi subagent + terverifikasi mandiri parent: default 546/546, real-text 566/566, no-default 546/546, paint 40/40, bidi 28, fuzz 2000/2000 0 panic, M11 hash byte-identik, Gate 1 `{"ok":true,"records":4}`, Gate 2 RED — `window.addEventListener`, smoke CDP `1|childList,attributes`).
El: "Gas M23 — MutationObserver" 05:40 WIB. Hasil subagent: default **546/546**,
real-text **566/566**, no-default **546/546**, paint real-text **40/40**, bidi 28/28,
devtools 5+12, 0 warning (build default), M11 hash byte-identik, layout-fuzz 2000
release 0 panic. Gate 1 Puppeteer **`{"ok":true,"records":4}`**; Gate 2 Playwright
screenshot RED dengan gap berikutnya bernama (`window.addEventListener` tidak ada,
lalu `Page.getLayoutMetrics` — lihat `MUTATION_EVALUATION.md` §5.2); Gate 3 overhead
**1,01×**. Detail lengkap: `docs/MUTATION_EVALUATION.md`.
Target jangka panjang (El 04:33 WIB): kompatibilitas penuh dengan skrip Playwright standar/umum.
M23 adalah langkah berikutnya sesudah M22: `MutationObserver` di engine, supaya skrip
injeksi Playwright bisa terpasang (ia mengkonstruksi `MutationObserver` saat startup)
dan auto-waiting / `page.screenshot()` tidak lagi gagal di titik itu.

## Baseline (jangan digeser)

- Default **506/506**, real-text **526/526**, no-default **506/506**, paint real-text **40/40**,
  `veyra-bidi` 13 unit + 15 integrasi = 28/28, `veyra-devtools` 5 unit + 12 integrasi
  (semuanya di dalam 506 default), `cargo build` 0 warning, layout-fuzz 2000 release 0 panic.
- M11 hash: style `0x6a9085a8656cf962`, flex-grid `0xcb0928bc735737b3`; geometri
  `0x4ce347036db9a169`, `0x4b8561e050956a0d`, `0x8c6fc9f7a14434c7`, `0xbe223f555cf2551a`,
  `0xd91d7e71817466e3`, `0x096f805fbe8b3dbc` — bila hash bergerak, REVERT, jangan update hash.
- Jangan ubah ekspektasi tes yang sudah ada. Jangan ubah perilaku CDP M21 / BiDi M22.
- `~/MEMORY.md` TIDAK disentuh subagent (itu urusan parent, sesudah verifikasi mandiri).

## Temuan audit (terverifikasi 2026-11-08, jangan ulangi audit ini)

1. **Kenapa MutationObserver memblokir Playwright** (empiris, dari `playwright-core` 1.65.0
   yang terpasang): `lib/coreBundle.js` (skrip injeksi, minified) mengkonstruksi
   `new MutationObserver(...)` saat startup — sekali untuk melacak `documentElement`
   baru (`entries.some(e => Array.from(e.addedNodes).includes(document.documentElement))`),
   sekali untuk hover/highlight. Bila `MutationObserver` undefined, instalasi skrip
   injeksi throw `ReferenceError` → semua yang memakai skrip injeksi gagal, termasuk
   `page.screenshot()` dan auto-waiting. Mekanisme ini dicatat di `BIDI_EVALUATION.md` §9.
2. **Puppeteer MutationPoller** (`puppeteer-core` 25.16.0,
   `lib/puppeteer/injected/Poller.js:63-115`): `new MutationObserver(cb)` +
   `observe(root, { childList: true, subtree: true, attributes: true })`, callback
   membaca `mutation.addedNodes` dengan `for...of`. Playwright memakai
   `Array.from(entry.addedNodes)`. Jadi `addedNodes`/`removedNodes` HARUS iterable.
3. **Boa 0.22 punya job queue yang bisa dipakai**: `Context::enqueue_job(job: Job)`
   (`boa_engine-0.22.0/src/context/mod.rs:493`), `run_jobs()`; `BoaRuntime::drain_jobs()`
   (`crates/veyra-js/src/runtime.rs:882`) memanggilnya. `Job` enum
   (`src/job.rs:709`) punya varian `GenericJob(GenericJob)`; `NativeJob::new(closure)`
   (`FnOnce(&mut Context) -> JsResult<JsValue>`) adalah cara membuat job kustom —
   VERIFIKASI konversi `NativeJob` → `Job` di `src/job.rs` (pola `.into()` dipakai
   kode promise Boa), jangan asumsi nama variannya.
4. **Drain sudah ada di banyak titik** (`drain_jobs` dipanggil `eval_awaited` 546,
   modul 819/852, `tick` 1239/1243, executor 1637+), TAPI `Engine::evaluate_js`
   (`veyra-engine-api/src/lib.rs:552`) memanggil `runtime.eval` BIASA lalu `after_js()`.
   Apakah `eval` (runtime.rs:483) sendiri me-drain job — BELUM terbukti; subagent WAJIB
   membuktikan jalur delivery ujung-ke-ujung (lihat §3). `evaluate_js_awaited` (568)
   me-drain sampai promise settle.
5. **Titik mutasi di bindings** (semuanya sudah memanggil `mark_mutated`, di
   `crates/veyra-js/src/bindings.rs`): `appendChild` (604), `removeChild` (611),
   `insertBefore` (618), `replaceChild` (626), setter `textContent` (810) →
   `set_text_content` (517) → `clear_children` (508, manipulasi field LANGSUNG, bukan
   lewat `remove_child`!) + `append_child`; setter `innerHTML` (832); `setAttribute`
   (860), `removeAttribute` (872). TIDAK ADA `createTreeWalker`, `requestAnimationFrame`,
   `NodeFilter`, `shadowRoot`/`attachShadow` — semuanya tidak ada di Veyra.
6. **`wrap_node_list`** (bindings.rs:490) mengembalikan **JS Array** (bukan NodeList).
   Dipakai ulang untuk `addedNodes`/`removedNodes` — lihat §2 butir 5.
7. **Tidak ada setter data teks in-place**: tidak ada binding `CharacterData.data`.
   Tanpa itu, observasi `characterData` adalah kode mati — lihat §2 butir 6.
8. `docs/JS_EVALUATION.md:414` mencatat "no `MutationObserver`" sebagai gap yang diketahui.
   M23 menutup baris itu.

## §1 Desain

Modul baru `crates/veyra-js/src/observer.rs` (registry + tipe record, Rust-side) +
binding di `crates/veyra-js/src/bindings.rs` (konstruktor + konstruksi `MutationRecord`)
+ delivery lewat `NativeJob` di `crates/veyra-js/src/runtime.rs`.
TIDAK ada perubahan di `veyra-dom` (parser tidak disentuh; pencatatan hanya di titik
binding §2) dan TIDAK ada perubahan protokol CDP/BiDi (evaluate meneruskan JS apa adanya).

- **Tipe record (Rust)**: `kind` (`ChildList` | `Attributes` | `CharacterData`),
  `target: NodeRef`, `added: Vec<NodeRef>`, `removed: Vec<NodeRef>`,
  `previous_sibling / next_sibling: Option<NodeRef>`,
  `attribute_name: Option<String>`, `attribute_namespace: Option<String>` (selalu
  `None` — Veyra tanpa namespace),
  `old_value: Option<String>` (hanya bila `attributeOldValue` / `characterDataOldValue`).
- **Observer**: callback disimpan sebagai ref id di `__veyra_refs` (disiplin yang sama
  dengan listener/timer: JANGAN simpan `JsValue` di `HostState`, hanya ref id /
  primitif — lihat `runtime.rs` komentar `HostState`). State observer
  (`HashMap<u64, ObserverState>`) hidup di `HostState` (field baru `observers`):
  target yang diobservasi (`NodeRef` → opsi), antrean record, flag `delivery_scheduled`.
  Id observer ditaruh di objek JS sebagai property non-enumerable (atau lewat
  `__veyra_refs`, putuskan di implementasi — yang penting identitas wrapper terjaga
  lewat `wrapper_cache` yang sudah ada).
- **Opsi `observe(target, options)`**: `childList`, `attributes`, `characterData`,
  `subtree`, `attributeOldValue`, `characterDataOldValue`, `attributeFilter`
  (array string). Validasi spek: minimal satu dari `childList`/`attributes`/
  `characterData` harus true, kalau tidak → `TypeError`. `attributeOldValue` /
  `characterDataOldValue` tanpa tipe pasangannya → oldValue tidak direkam (bukan error).
  `attributeFilter` tanpa `attributes: true` → diabaikan. Target bukan Node →
  `TypeError`. Callback bukan callable → `TypeError` di konstruktor.
- **API**: `new MutationObserver(callback)`, `observe(target, options)`,
  `disconnect()` (mengosongkan antrean record + melepas semua registrasi — sesuai spek),
  `takeRecords()` (kembalikan record yang tertunda, kosongkan antrean).
  `MutationObserver` dipasang sebagai global di `install_globals` (seperti global lain);
  di build stub tanpa `js`, konstruktor ABSEN → `ReferenceError`, jujur.
- **Transient observer (WAJIB, bukan edge)**: node yang dilepas dari subtree yang
  diobservasi tetap teramati secara transient sampai record-nya terkirim (spek).
  Tanpa ini, `removedNodes` pada observasi subtree salah.
- **Penggabungan record (spek, observable)**: `queue a mutation record` menggabung —
  childList pada target yang sama dalam satu checkpoint: SATU record, `addedNodes` /
  `removedNodes` diakumulasi, `previousSibling`/`nextSibling` diperbarui;
  attributes pada target + nama atribut yang sama: SATU record, `oldValue` = nilai
  PERTAMA; characterData pada target yang sama: SATU record, `oldValue` pertama.
  Tes §4 mengunci perilaku ini.
- **Delivery (microtask, TIDAK sinkron)**: saat record pertama masuk antrean sebuah
  observer yang belum terjadwal, enqueue SATU `NativeJob` (flag `delivery_scheduled`).
  Job berjalan di `drain_jobs()` berikutnya (sesudah script / timer selesai) — callback
  TIDAK PERNAH dipanggil sinkron di tengah mutasi. Job memanggil tiap observer yang
  punya record tertunda dengan `(records, observer)`; record dikosongkan SEBELUM
  callback dipanggil (supaya mutasi di dalam callback masuk checkpoint BERIKUTNYA,
  bukan yang sama — dan job baru di-enqueue bila ada record baru sesudah job jalan).
  Callback yang throw → dicatat sebagai script error (disiplin `drain_jobs` yang
  sudah ada), observer lain tetap terkirim.
- **Urutan delivery vs `evaluate`**: `evaluate_js_awaited` me-drain sampai promise
  settle — itu jalur yang dipakai Playwright/Puppeteer (`awaitPromise: true`).
  Subagent WAJIB membuktikan: skrip `observe(); mutate(); await Promise.resolve();`
  dievaluasi lewat `evaluate_js_awaited` → callback terpanggil SEBELUM promise
  settle (job observer berjalan dalam drain). Bila terbukti TIDAK (mis. job tidak
  jalan karena urutan antrean), perbaiki di lapisan yang benar dan DOKUMENTASIKAN
  (jangan diam-diam mengubah semantik `eval`). Untuk `evaluate_js` biasa (tanpa
  await), delivery terjadi di drain berikutnya (tick / evaluate berikutnya) —
  dokumentasikan keterbatasan ini di evaluasi, jangan klaim sinkron.

## §2 Sumber mutasi (SATU-SATUNYA tempat pencatatan — parser TIDAK disentuh)

Di samping tiap pemanggilan `mark_mutated` yang sudah ada di `bindings.rs`, panggil
`record_mutation(...)` (registry §1). Parser awal TIDAK direkam (tidak ada observer
yang bisa hidup sebelum skrip jalan — skrip jalan sesudah parse). `Engine::navigate`
me-reparse dokumen baru (runtime baru, observer gugur). `cloneNode` tidak direkam
(salinan detached, tidak ada perubahan tree).

1. `appendChild` → childList, `addedNodes=[child]`, `previousSibling`/`nextSibling`
   sesuai posisi akhir.
2. `insertBefore` → childList, `addedNodes=[child]`, sibling sesuai posisi akhir.
3. `removeChild` → childList, `removedNodes=[child]`, sibling sesuai posisi sebelum
   dilepas (spek: previous/next sibling dari child SEBELUM dilepas).
4. `replaceChild` → childList, `addedNodes=[new]`, `removedNodes=[old]`, dalam SATU
   record (spek).
5. Setter `textContent` → `clear_children` HARUS direkam eksplisit (ia bypass
   `remove_child`): SATU record childList `removedNodes` = semua child lama
   (document order), lalu record childList `addedNodes` = text node baru bila
   value non-empty. Bila value kosong dan tidak ada child lama → tidak ada record.
6. Setter `innerHTML` → sama seperti (5): child lama dilepas (satu record
   `removedNodes`), child hasil parse fragment ditambah (satu record `addedNodes`,
   document order). Parse fragment itu sendiri BUKAN mutasi.
7. `setAttribute` → attributes, `attributeName`, `oldValue` = nilai lama bila
   `attributeOldValue` (atau `null` bila atribut baru). Bila nilai baru == nilai
   lama → TIDAK ADA record (spek).
8. `removeAttribute` → attributes, `attributeName`, `oldValue` = nilai lama bila
   `attributeOldValue`; bila atribut tidak ada → tidak ada record.
9. Setter `document.title` → lewat `set_text_content` → tercakup butir (5).
10. **BARU, minimal: accessor `data` pada text node** (`CharacterData.data` getter +
    setter, hanya untuk node teks). Setter mengubah data in-place → record
    characterData, `oldValue` = data lama bila `characterDataOldValue`. Alasan:
    tanpa ini observasi `characterData` tidak pernah bisa berbunyi. HANYA `data` —
    `appendData`/`insertData`/`deleteData`/`replaceData`/`substringData`/`length`
    TETAP ABSEN (jangan bangun API yang tidak dibutuhkan gate).

## §3 Bukan scope M23 (catat sebagai follow-up, jangan dibangun)

- Shadow DOM (`attachShadow`/`shadowRoot`): tidak ada. Poller Puppeteer yang
  berjalan di tree tanpa shadow root tidak butuh ini.
- `document.createTreeWalker` / `NodeFilter`: TIDAK di M23. Ini yang dibutuhkan
  `MutationPoller.#observeShadowRoots` — jadi gate Puppeteer M23 memakai evaluate
  langsung (Gate 1), BUKAN `waitForFunction` `polling: 'mutation'`. TreeWalker
  adalah kandidat milestone berikutnya.
- `requestAnimationFrame`: TIDAK di M23. Polling default `waitForSelector` Puppeteer
  adalah `'raf'` — gate M23 tidak memakai polling default; rAF adalah milestone
  tersendiri.
- Perubahan protokol CDP/BiDi: tidak ada.
- Namespace atribut: `attributeNamespace` selalu `null`.
- `MutationRecord` sebagai class yang bisa dikonstruksi: tidak — record adalah
  plain object (sesuai spek: interface, bukan konstruktor).

## §4 Tes Rust (wajib — `crates/veyra-js/tests/`, file baru, ikuti pola `test262_modules.rs`)

Semua lewat `BoaRuntime` langsung (tanpa server): buat runtime, `eval` skrip yang
memasang observer + memutasi, lalu `drain_jobs`, lalu baca hasilnya dari JS
(variabel global yang ditulis callback) atau dari `takeRecords()`.

1. childList `appendChild`: satu record, `type` childList, `target` = parent,
   `addedNodes` panjang 1 dan node-nya benar, `removedNodes` kosong.
2. Callback TIDAK terpanggil sinkron (assert flag false sesudah `eval` tanpa drain),
   terpanggil sesudah `drain_jobs`.
3. `removeChild`: `removedNodes`, `previousSibling`/`nextSibling` benar.
4. `replaceChild` / `insertBefore`: added + removed dalam satu record / posisi benar.
5. Setter `textContent`: child lama di `removedNodes` + text baru di `addedNodes`,
   satu checkpoint.
6. Setter `innerHTML`: sama seperti (5) dengan fragment multi-node.
7. Attributes: `setAttribute` tanpa oldValue (default) dan dengan
   `attributeOldValue`; `setAttribute` nilai sama → tidak ada record;
   `removeAttribute` + oldValue; `attributeFilter` (hanya atribut terdaftar
   direkam); `attributes: false` → tidak ada record.
8. characterData: setter `data` pada text node → record + oldValue bila
   `characterDataOldValue`.
9. `subtree`: mutasi di descendant sampai ke observer ancestor; tanpa `subtree` →
   tidak sampai.
10. `takeRecords`: kembalikan pending + kosongkan antrean; callback sesudahnya
    tidak menerima apa-apa.
11. `disconnect`: hentikan semua delivery; antrean pending dibuang;
    `takeRecords` sesudah disconnect → `[]`.
12. Dua observer pada target yang sama → keduanya terpanggil; satu observer pada
    dua target.
13. Transient: observe subtree, lepas sebuah subtree node, mutasi DI DALAM node
    yang dilepas sebelum delivery → record tetap terkirim.
14. Validasi opsi: `observe` dengan `{}` → TypeError; callback bukan callable →
    TypeError; target bukan Node → TypeError.
15. Callback throw → tercatat sebagai script error, observer lain tetap terkirim.
16. Reentrancy: callback yang appendChild → delivery KEDUA di checkpoint
    berikutnya, bukan yang sama.
17. Penggabungan: dua `appendChild` dalam satu checkpoint → SATU record,
    `addedNodes` berisi keduanya; `setAttribute` dua kali → SATU record,
    `oldValue` = nilai PERTAMA.

## §5 Fase 3 — gate klien nyata

- **Gate 1 (UTAMA, Puppeteer langsung)**: `crates/veyra-bidi/tests/client/puppeteer-test-mo.mjs`
  (baru; pola `puppeteer-test-bidi.mjs` — spawn debug `veyra bidi --port 0`, fixture
  HTTP lokal): `puppeteer.connect({ browserWSEndpoint, protocol: 'webDriverBiDi' })` →
  newPage → goto fixture → `evaluate` async: pasang observer di `document.body`
  `{ childList: true, subtree: true, attributes: true }`, mutasi
  (`appendChild` elemen baru, `setAttribute` + oldValue, `textContent` pada child),
  `await Promise.resolve()` (microtask-only — JANGAN `setTimeout`, lihat §1),
  baca record yang terkumpul → assert bentuk (type, target id, addedNodes length,
  attributeName, oldValue) → screenshot TIDAK di gate ini. Exit 0 = lolos.
  (Catatan: `evaluate` Puppeteer memakai `awaitPromise`, jadi jalur
  `evaluate_js_awaited` + drain yang dipakai.)
- **Gate 2 (KONDISIONAL, Playwright CDP screenshot)**: skrip Playwright baru
  (`crates/veyra-devtools/tests/client/playwright-screenshot-mo.mjs`, pola
  `playwright-test.mjs`): `chromium.connectOverCDP` → newPage → goto fixture →
  `page.screenshot()` → assert PNG magic + panjang non-trivial. HIJAU = M23
  membuka jalan itu (headline laporan). MERAH = baca errornya: bila errornya
  API hilang BERIKUTNYA yang bernama jelas (bukan MutationObserver), catat sebagai
  gap berikutnya di `BIDI_EVALUATION.md` §9 + `DEVTOOLS_EVALUATION.md` + 
  `JS_EVALUATION.md` §8, dan M23 TETAP DONE (observer dibuktikan Gate 1 + §4).
  JANGAN pernah menyajikan gate merah sebagai lolos, dan JANGAN memperluas M23
  untuk mengejar API berikutnya.
- **Gate 3 (pengukuran, bukan gate)**: overhead delivery — 1000× `appendChild`
  dengan observer aktif vs tanpa observer, median 7, binary release, catat di
  `BENCHMARKS.md` + `MUTATION_EVALUATION.md` §5. Tanpa target angka (implementasi
  pertama, correctness dulu); bila overhead >2×, catat sebagai catatan, bukan
  kegagalan.

## §6 Dokumen

- Baru: `docs/MUTATION_EVALUATION.md` (desain §1 + tabel cakupan
  implemented/deviasi/follow-up + hasil Gate 1/2 + pengukuran §5 Gate 3 +
  daftar bug).
- `docs/JS_EVALUATION.md` §8: hapus baris "no `MutationObserver`", tulis keadaan baru.
- `docs/BIDI_EVALUATION.md` §9: perbarui baris MutationObserver (hasil Gate 1/2).
- `docs/DEVTOOLS_EVALUATION.md`: hasil Gate 2 (bila jalan via CDP) + baris gap
  berikutnya bila merah.
- `docs/BENCHMARKS.md` (overhead delivery), `docs/ARCHITECTURE.md` (§3.27
  observer di veyra-js), `docs/ROADMAP.md` (M23 done), `docs/ENGINE_DECISIONS.md`
  §32, `docs/COMPATIBILITY.md` (baris MutationObserver + Playwright screenshot),
  `M23_PLAN.md` → DONE.

## Baterai verifikasi (parent, mandiri)

Standar: default 506+baru / real-text 526+baru / no-default 506+baru / paint 40 /
bidi 28 / devtools 5+12, 0 warning semua build, M11 hash byte-identik,
layout-fuzz 2000 release 0 panic. Parent menjalankan sendiri Gate 1 + Gate 2
dan smoke (CDP evaluate: observer + mutasi + drain → callback terpanggil).
