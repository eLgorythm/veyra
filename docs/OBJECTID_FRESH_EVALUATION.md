# CDP objectId segar per `resolveNode` (M34)

## 1. Ringkasan

M34 mengubah `object_id_for_node`
(`crates/veyra-js/src/runtime.rs`, satu-satunya site yang
berubah di jalur JS) supaya tiap `DOM.resolveNode` minting
objectId SEGAR — seperti Chrome — alih-alih mengembalikan
id STABIL per node dari wrapper cache. Mekanismenya persis
pola `boa_to_host` (jalur evaluate / callFunctionOn, yang
sudah minting segar sejak M27): `wrap_node` seperti biasa
(wrapper identity tetap SATU per node lewat cache), lalu
mint id baru via `next_ref_id` dan simpan wrapper yang SAMA
di bawah `__obj_{fresh}`. `release_object`,
`resolve_object`, `node_for_object_id`, `boa_to_host`,
`wrap_node`, dan `wrapper_cache` TIDAK disentuh;
`DOM.requestNode` dan domain DOM lain TIDAK disentuh.
Komentar `dom_resolve_node` di engine-api (`dom.rs:408`)
yang mengklaim resolve mengembalikan "id yang sama dengan
yang `Runtime.evaluate` kembalikan" diperbarui — klaim itu
kini SALAH dengan sengaja dan tidak boleh benar lagi.

Gate 1 Playwright DOM (`playwright-dom-mo.mjs`) **HIJAU
PENUH — pertama dalam sejarah Veyra**: `$ + textContent
OK`, `$$ count OK`, `waitForSelector OK`, `locator
textContent OK`, `boundingBox OK: {"x":0,"y":0,"width":200,
"height":100}`, `hidden boundingBox null OK`,
`{"ok":true,...}` (exit 0). Rantai "lanjut sampai gate
hijau" (El, 20:07 WIB) SELESAI di M34.

## 2. Desain

### 2.1 Jalur kode

- **`object_id_for_node` (`runtime.rs:913`)** — sebelum M34:
  `wrap_node`, lalu baca id dari `wrapper_cache` (keyed by
  pointer node — STABIL per node) dan simpan wrapper di
  bawah `__obj_{id}` itu. Sesudah M34: `wrap_node` sama,
  lalu mint id segar dari `state.next_ref_id` (increment,
  pola `boa_to_host` runtime.rs:1398–1401) dan simpan
  wrapper yang sama di bawah `__obj_{fresh}`. Kembalikan id
  segar itu. Tidak ada pembacaan `wrapper_cache` lagi di
  fungsi ini — `Rc::as_ptr` dan error "node wrapper was not
  cached" hilang (tidak ada lagi jalur gagal di situ).
- **`dom_resolve_node` (`dom.rs:408`)** — hanya komentar
  yang berubah: kontrak baru "tiap resolve minting id
  segar; tiap id di-release independen". Kode tidak
  berubah (ia hanya memanggil `object_id_for_node`).
- **Yang TIDAK berubah (larangan plan §2.2 dipatuhi):**
  `release_object` tetap menghapus tepat `__obj_{id}`
  yang diminta (bukan no-op, bukan refcount);
  `resolve_object` / `node_for_object_id` tetap membaca
  `__obj_{id}` — id segar resolve dengan cara yang sama;
  `boa_to_host` / jalur evaluate / callFunctionOn tidak
  disentuh (sudah segar); `wrap_node` / `wrapper_cache`
  tidak disentuh (identitas wrapper stabil adalah invarian
  M27 yang dipakai `firstChild === childNodes[0]` dkk);
  `DOM.requestNode` tidak disentuh (ia mengembalikan
  nodeId/backendNodeId, bukan objectId).
- **Stub (`#[cfg(not(feature = "js"))]`, runtime.rs:1527)**
  tidak berubah: tetap error "JavaScript is disabled" —
  tidak ada id untuk di-mint tanpa JS.

### 2.2 Yang dicek dulu (bukan asumsi)

- `DOM.getBoxModel` menerima `objectId` (server.rs:1939,
  `dom_ids` → `dom_get_box_model(target_id, node_id,
  backend_node_id, object_id)`) — jadi tes integrasi bisa
  membuktikan kesegaran lewat jalur yang persis dipakai
  driver Playwright, bukan lewat jalur lain.
- Pesan error id basi adalah `"Could not find object with
  given id"` (runtime.rs:868, dari `resolve_object`) —
  dipakai tes + Gate 2 sebagai bukti negatif.
- `model.width` untuk `#target` adalah 230 (border-box;
  tes Rust `dom_get_box_model_target`), sedangkan lebar
  content-nya 200 — Gate 2 mengassert keduanya supaya
  angka plan "(width 200)" terpenuhi secara tepat (content
  quad 200) dan angka tes Rust terpenuhi (width 230).
- Tes round-trip lama `dom_resolve_node_round_trip` SUDAH
  mencakup bagian callFunctionOn (resolve → `this.tagName`
  → `"DIV"`), jadi tes #2 plan §3 tidak diduplikasi —
  hanya tes #1 yang ditambahkan.

## 3. Tes (1 baru, `crates/veyra-devtools/tests/integration.rs`)

| Tes | Yang dibuktikan |
|---|---|
| `dom_resolve_node_fresh_ids` | resolve `#target` dua kali → dua objectId BERBEDA; keduanya `getBoxModel` OK (width 230); release id pertama → id kedua MASIH `getBoxModel` OK; release id kedua → `getBoxModel` dengan id itu error "Could not find object with given id" |

Tes ini **gagal SEBELUM fix** (`two resolves mint two
DIFFERENT ids: 2 vs 2`) dan **hijau SESUDAH fix** —
tesnya memang diskriminatif, bukan tautologi. Tes
round-trip lama `dom_resolve_node_round_trip` tetap hijau
(resolve → callFunctionOn `this.tagName` → `"DIV"`),
membuktikan handle segar tetap handle node yang benar.
Keduanya hijau dalam satu run
(`cargo test -p veyra-devtools --test integration
dom_resolve_node`, 2/2).

## 4. Deviasi + batas (dicatat, bukan disembunyikan)

- **Kebocoran `__obj_*` per resolve (bukan gate):** tiap
  `resolveNode` kini meninggalkan satu entri `__obj_*`
  sampai di-release — model yang SAMA dengan evaluate
  (Chrome juga begitu; driver me-release handle-nya).
  Sebelum M34 satu node hanya pernah punya satu entri
  `__obj_*`; sesudah M34 satu node bisa punya N entri
  (satu per resolve yang belum di-release), semuanya
  menunjuk wrapper yang sama. Bukan alasan menahan M34;
  tidak ada eviction/LRU yang dibangun (Chrome juga
  tidak meng-evict — release adalah tanggung jawab
  client).
- **Id segar TIDAK berarti wrapper baru:** dua id segar
  untuk node yang sama menunjuk objek wrapper JS yang
  SAMA (identitas lewat `wrapper_cache` tidak berubah) —
  jadi `firstChild === childNodes[0]` dan invarian
  identitas M27 lainnya tetap berlaku.
- **Tidak ada perubahan perilaku lain:** `enumerable` M31
  tidak berubah; `returnByValue` M30 tidak berubah;
  `DOM.requestNode` / `describeNode` / `getDocument` /
  `getContentQuads` / `scrollIntoViewIfNeeded` tidak
  berubah.

## 5. Real-client results

### Gate 2 — raw CDP (`cdp-objectid-fresh.mjs`, baru): HIJAU

```
{"ok":true}
```

Exit 0. Urutan yang direproduksi: resolveNode `#target`
→ id A; resolveNode lagi → id B (B ≠ A); `getBoxModel`
via A dan via B OK (width 230, content quad 200);
`releaseObject` A → `getBoxModel` via B tetap OK;
`getBoxModel` via A error "Could not find object with
given id". Ini urutan yang persis dibuat driver
Playwright untuk `boundingBox()`.

### Gate 1 — Playwright DOM (`playwright-dom-mo.mjs`): HIJAU PENUH

```
[playwright-dom-mo] $ + textContent OK
[playwright-dom-mo] $$ count OK
[playwright-dom-mo] waitForSelector OK
[playwright-dom-mo] locator textContent OK
[playwright-dom-mo] boundingBox OK: {"x":0,"y":0,"width":200,"height":100}
[playwright-dom-mo] hidden boundingBox null OK
{"ok":true,"text":"Target text","liCount":3,"lateText":"Late text","box":{"x":0,"y":0,"width":200,"height":100},"hiddenBox":null}
```

Exit 0 (log `/tmp/m34-gate1.txt`). Keenam langkah lolos
— **Gate 1 DOM hijau pertama dalam sejarah Veyra**.
Langkah terakhir `#hidden` `boundingBox() == null` ikut
lolos seperti diprediksi plan §2.3 (driver memetakan
error "Node does not have a layout object" dari
`DOM.getContentQuads` ke `null`). Rantai "lanjut sampai
gate hijau" SELESAI.

## 6. Baterai penuh (§5 plan) — semua run saya sendiri

Baseline M33 → hasil M34 (tes baru: +1
`dom_resolve_node_fresh_ids`):

| Suite | M33 | M34 | Keterangan |
|---|---|---|---|
| Default (`cargo test --offline`) | 652/652, 0 warning | **653/653, exit 0, 0 warning** | log `/tmp/m34-default.txt`; M11 hash 2/2 ok; devtools integrasi 61/61 di dalam run ini |
| Real-text (`--features real-text`) | 672/672 | **673/673, exit 0** | 2 baris warning = `paint` `raster.rs:241` pre-existing + ringkasan; M11 hash 2/2 ok; log `/tmp/m34-realtext.txt` |
| No-default (`--no-default-features`) | 652/652 | **653/653, exit 0** | 16 baris warning = fuzz-helper `veyra-cli` pre-existing + ringkasan; M11 hash 2/2 ok; log `/tmp/m34-nodefault.txt` |
| Paint real-text (`-p veyra-paint --features real-text`) | 40/40 | **40/40** | log `/tmp/m34-paint.txt` |
| BiDi (`-p veyra-bidi`) | 28/28 | **28/28** | log `/tmp/m34-bidi.txt` |
| DevTools (`-p veyra-devtools`) | 69/69 | **70/70** (5 lib + 65 integrasi) | log `/tmp/m34-devtools.txt`; 1 tes baru + tes round-trip M27 semua hijau |
| Stub (`-p veyra-js --no-default-features`) | 9/9 | **9/9** | log `/tmp/m34-stub.txt` |
| `window_events` | 20/20 | **20/20** | log `/tmp/m34-window.txt` |
| `node_dispatch` | 12/12 | **12/12** | log `/tmp/m34-nodedispatch.txt` |
| `node_global` | 12/12 | **12/12** | log `/tmp/m34-nodeglobal.txt` |
| Fuzz release (`./target/release/veyra fuzz --iterations 2000 --seed 42`) | 2000/2000, 0 panics | **2000/2000, 0 panics** (slowest 1.733 µs #734) | log `/tmp/m34-fuzz.txt`; release binary di-build ulang dulu (`/tmp/m34-build-release.txt`, exit 0) |

Tidak ada flake di run mana pun kali ini
(`m12_probe_layouts_stay_out_of_phases`,
`measurer_counters_add_up`, `microbenchmark_split_sane`
tidak muncul). Suite berat dijalankan sekuensial, bukan
bersamaan.

## 7. Verifikasi mandiri parent (2026-11-08, run sendiri — bukan angka subagent)

Semua angka di bawah adalah hasil run parent (log `/tmp/m34-v-*.txt`),
bukan angka subagent. Subagent TIDAK menyentuh `~/MEMORY.md`
dan TIDAK mengubah `M34_PLAN.md` (masih DIGAS sampai parent flip
di bawah).

**Baterai (semua exit 0 sesudah konfirmasi flake):**
- Default: **653/653, 0 failed, 0 warning** (652 + 1 baru).
- Real-text: run pertama exit 101 pada **flake tercatat**
  `m12_probe_layouts_stay_out_of_phases` (layout.rs:2537,
  probe-counter race — SUDAH tercatat sejak M28, di file
  `veyra-layout` yang TIDAK disentuh M34); isolasi **3/3
  lolos** + run penuh ulang **673/673, 0 failed**. 2 baris
  warning = pre-existing `veyra-paint` raster.rs:241 +
  ringkasan.
- No-default: **653/653, 0 failed**; 16 baris warning =
  pre-existing dead-code fuzz-helper `veyra-cli` + ringkasan.
- Paint real-text: **40/40**. BiDi: **28/28**.
- DevTools (`-p veyra-devtools`): **70/70** (5 lib + 65
  integration).
- Stub (`-p veyra-js --no-default-features`): **9/9**.
- `window_events`: **20/20**. `node_dispatch`: **12/12**.
- `node_global`: **12/12**.
- M11 hash byte-identik di ketiga run (6 baris `ok`).
- Fuzz release (`./target/release/veyra fuzz --iterations 2000
  --seed 42`, binary dari tree saat ini): **2000/2000,
  0 panics**, slowest 2.445 µs (#1331) — angka agent 1.733 µs
  (#734) = varians VM.
- Tes baru `dom_resolve_node_fresh_ids` lolos di default run.

**Kode (dibaca parent):** `object_id_for_node`
(runtime.rs:909–934) — `wrap_node` seperti biasa (identitas
wrapper tetap satu per node), lalu mint id SEGAR via
`next_ref_id` dan simpan wrapper yang SAMA di bawah
`__obj_{fresh}` (pola `boa_to_host`). `release_object`,
`resolve_object`, `node_for_object_id`, `boa_to_host`,
`wrap_node`, `wrapper_cache` TIDAK disentuh. Komentar
`dom_resolve_node` (dom.rs:406–411) diperbarui: klaim lama
"id yang sama dengan evaluate" dinyatakan salah dengan
sengaja. Scope bersih: hanya 2 file source (runtime.rs +
komentar dom.rs) + 1 tes + script Gate 2 + dokumen.
Tidak ada server stray.

**Gate 2 (parent, `cdp-objectid-fresh.mjs`): HIJAU, exit 0,
`{"ok":true}`.**

**Gate 1 (parent, `playwright-dom-mo.mjs`): HIJAU PENUH,
exit 0 — byte-identik dengan laporan agent:**
```
[playwright-dom-mo] $ + textContent OK
[playwright-dom-mo] $$ count OK
[playwright-dom-mo] waitForSelector OK
[playwright-dom-mo] locator textContent OK
[playwright-dom-mo] boundingBox OK: {"x":0,"y":0,"width":200,"height":100}
[playwright-dom-mo] hidden boundingBox null OK
{"ok":true,"text":"Target text","liCount":3,"lateText":"Late text","box":{"x":0,"y":0,"width":200,"height":100},"hiddenBox":null}
```
**Rantai "lanjut sampai gate hijau" SELESAI di M34.**
Ini Gate 1 DOM hijau pertama dalam sejarah Veyra.

**Probe parent sendiri** (`/tmp/m34-v-probe-fresh.mjs`,
script dihapus sesudahnya) — inversi persis M33:
resolveNode dua kali → `"3"` vs `"4"` (BERBEDA; M33: `"2"`
dua kali); `getBoxModel` via keduanya OK; release id
pertama → id kedua MASIH OK; id pertama sesudah release →
`"Could not find object with given id"`.

**Koreksi kecil terhadap plan §3 (bukan implementasi):**
plan menulis `getBoxModel` OK "(width 200)" — yang benar
`model.width` = **230** (border box: content 200 + padding
2×10 + border 2×5; model height 130). Content quad tetap
200 lebar (mulai x=15). Tes agent mengassert 230 dengan
benar; probe parent mengonfirmasi (model 230×130, quad
[15,15,215,15]).

**Keputusan parent:** M34 DONE. Sesuai rekomendasi yang
diterima El 20:07 WIB ("selesaikan gate, lalu jeda"),
rantai milestone CDP-Playwright DIJEDA di sini. Gap
berikutnya yang bernama (belum digas, menunggu keputusan
El): stability check jalur action (`requestAnimationFrame`
+ `performance` + `getBoundingClientRect`), global
`Element`/`HTML*`, BiDi `locateNodes`, Input, network
events, `createUserContext`, navigation history.

## 8. Gap berikutnya (rantai "lanjut sampai gate hijau" SELESAI)

Gate 1 DOM hijau penuh — rantai yang dimulai El 20:07
WIB ("lanjut sampai gate hijau") ditutup M34. Jeda
sesuai keputusan El. Pilihan berikutnya (diputuskan El,
bukan subagent):

- **Stability / rAF untuk jalur action:** `click`/`fill`
  butuh `requestAnimationFrame` (masih `undefined`),
  `performance.now()`, `getBoundingClientRect()` — ini
  blocker actionability, bukan `waitForSelector` (koreksi
  M33 §2.3).
- **Global `Element` / `HTML*`:** `page.textContent` /
  `innerText` lewat `elementText()` memakai `root
  instanceof HTMLInputElement` — global itu belum ada.
- **BiDi `browsingContext.locateNodes`** (jalur Puppeteer
  atas BiDi).
- **Input** (click/fill/type/keyboard/mouse), **network
  events** (`page.on('request')`, `networkidle`),
  **`browser.createUserContext`** (`browser.newContext()`),
  **navigation history** (back/forward).

## 9. Referensi

- Plan: `docs/M34_PLAN.md` (status DIGAS — parent yang
  flip ke DONE sesudah verifikasi mandiri).
- Kode: `crates/veyra-js/src/runtime.rs`
  (`object_id_for_node`, ~913); `crates/veyra-engine-api/
  src/dom.rs` (`dom_resolve_node`, ~408, komentar saja).
- Tes: `crates/veyra-devtools/tests/integration.rs`
  (`dom_resolve_node_fresh_ids`, sesudah
  `dom_resolve_node_round_trip`).
- Gate 2: `crates/veyra-devtools/tests/client/
  cdp-objectid-fresh.mjs`. Gate 1:
  `playwright-dom-mo.mjs` (tidak diubah).
- Lihat juga: `docs/DEVTOOLS_EVALUATION.md` §3.14 + §4,
  `docs/ARCHITECTURE.md` §3.38, `docs/ROADMAP.md`,
  `docs/ENGINE_DECISIONS.md` §43,
  `docs/COMPATIBILITY.md`.
