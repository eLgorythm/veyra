# M34 — CDP objectId segar per `resolveNode`

Status: DONE — terverifikasi mandiri parent 2026-11-08 22:06 WIB
(subagent selesai 21:52 WIB; baterai 653/653 default, 673/673
real-text sesudah konfirmasi flake m12 tercatat, no-default
653/653; Gate 2 HIJAU; **Gate 1 HIJAU PENUH — pertama dalam
sejarah Veyra** — semua 6 langkah lolos. Rantai "lanjut sampai
gate hijau" SELESAI di M34; arc CDP-Playwright dijeda sesuai
keputusan El 20:07 WIB. Gap berikutnya menunggu keputusan El:
stability (rAF + performance + getBoundingClientRect, jalur
action), Element/HTML* global, BiDi locateNodes, Input,
network events, createUserContext, navigation history.)

## 1. Kenapa

Gate 1 Playwright DOM (`playwright-dom-mo.mjs`) sesudah M33:
`$ + textContent OK`, `$$ count OK`, `waitForSelector OK`,
`locator textContent OK`, lalu `FAIL boundingBox: expected a
box, got null`.

Akar — dibuktikan parent (M33 eval §7) dari probe raw CDP
sendiri + kode:
- `DOM.resolveNode` (backend 8) dua kali → objectId `"2"`
  dua kali (STABIL per node).
- `Runtime.evaluate` untuk node yang SAMA → objectId `"3"`.
- `DOM.getBoxModel {objectId: "2"}` SEBELUM release → OK
  (width 200).
- `Runtime.releaseObject {objectId: "2"}` → sesudahnya
  `DOM.getBoxModel {objectId: "2"}` → `{"error": {"code":
  -32602, "message": "Could not find object with given id"}}`.
- `resolveNode` lagi → `"2"` lagi, `getBoxModel` +
  `getContentQuads` OK. Domain DOM tidak rusak.

Mekanisme di kode (`object_id_for_node`, runtime.rs:913):
ia memanggil `wrap_node` lalu mengembalikan id dari
`wrapper_cache` (keyed by pointer node) dan menyimpan wrapper
di bawah `__obj_{id}`. Id itu STABIL per node — dua resolve
mengembalikan id yang sama. `release_object` (runtime.rs:1062)
menghapus entri `__obj_{id}` — jadi me-release SATU handle
membunuh SEMUA handle ke node itu. Driver Playwright
me-release handle sementara (hasil resolve kedua), lalu memakai
handle `target` ("20" di log protokol) untuk `boundingBox()` —
id yang sama, sudah dihapus.

Di Chrome tiap `resolveNode` minting id BARU, jadi me-release
satu handle tidak pernah membunuh handle lain ke node yang
sama. `boa_to_host` (runtime.rs:1379, jalur evaluate /
callFunctionOn) SUDAH begitu: tiap objek mendapat id SEGAR
dari `next_ref_id` di bawah `__obj_{id}`. Hanya
`object_id_for_node` yang memakai ulang id cache. M34
menyamakan resolveNode dengan evaluate: **id segar per
panggilan**.

## 2. Kontrak

### 2.1 Site: `object_id_for_node`, `crates/veyra-js/src/runtime.rs`

- Ubah `object_id_for_node` (runtime.rs:913): JANGAN lagi
  mengembalikan id dari `wrapper_cache`. Sebagai gantinya:
  `wrap_node` seperti sekarang (wrapper identity tetap
  lewat cache — SATU wrapper per node, jangan diubah), lalu
  mint id SEGAR via `next_ref_id` dan simpan wrapper yang
  SAMA di bawah `__obj_{fresh}` (pola `boa_to_host`).
  Kembalikan id segar itu.
- `wrapper_cache` (`__node_{id}`) TIDAK disentuh — wrapper
  identity harus selamat dari release (dokumen
  `release_object` sudah menjanjikan itu).
- `release_object` TIDAK berubah (hapus tepat
  `__obj_{id}` yang diminta).
- `resolve_object` / `node_for_object_id` TIDAK berubah
  (mereka membaca `__obj_{id}` — id segar resolve dengan
  cara yang sama).
- Perbarui komentar yang kini BOHONG: `dom_resolve_node`
  (engine-api dom.rs:408) berkata "return its `__veyra_refs`
  id (the same id `Runtime.evaluate` would return for it)"
  — sesudah M34 itu TIDAK LAGI BENAR (dan memang tidak
  boleh benar: Chrome minting segar per resolve). Tulis
  kontrak baru: tiap resolve minting id segar; tiap id
  di-release independen.

### 2.2 Yang DILARANG

- **DILARANG** membuat `release_object` no-op untuk id node,
  atau refcount id. Driver mengandalkan release untuk
  membebaskan handle; Chrome me-release tepat id yang
  diminta. Perilaku release tidak berubah — yang berubah
  hanya: tiap resolve mendapat id SENDIRI.
- **DILARANG** mengubah `boa_to_host` / jalur evaluate /
  callFunctionOn (mereka sudah minting segar).
- **DILARANG** mengubah `wrap_node` / `wrapper_cache`
  (identitas wrapper stabil adalah invarian M27 yang
  dipakai `firstChild === childNodes[0]` dkk).
- **DILARANG** mengubah `DOM.requestNode` (ia mengembalikan
  nodeId/backendNodeId, bukan objectId) atau domain DOM lain.
- **DILARANG** memperluas scope ke stability / rAF /
  `performance` / `getBoundingClientRect` / `Element` global.
  Itu gap sesudah `boundingBox` (lihat §2.3).

### 2.3 Yang menunggu sesudah M34

- Langkah gate TERAKHIR: `#hidden` `boundingBox()` harus
  `null` (elemen `display:none` — `DOM.getContentQuads`
  untuk `#hidden` sudah mengembalikan error "Node does not
  have a layout object" di M27, dan `boundingBox()` driver
  memetakan itu ke `null`). Bila langkah itu lolos, **Gate 1
  HIJAU pertama dalam sejarah Veyra** — hasil yang
  diharapkan, bukan kriteria DONE (lihat §4).
- Sesudah gate hijau, rantai "lanjut sampai gate hijau"
  SELESAI — jeda sesuai keputusan El 20:07 WIB, lalu
  pilihan berikutnya (stability/rAF untuk jalur action,
  `Element` global, BiDi `locateNodes`, Input, network
  events, `createUserContext`) diputuskan El, bukan
  subagent.

## 3. Tes

### Baru di `crates/veyra-devtools/tests/integration.rs`

1. `dom_resolve_node_fresh_ids`: resolve `#target` dua kali
   → dua objectId BERBEDA; keduanya `getBoxModel` OK;
   release id pertama → id kedua MASIH `getBoxModel` OK;
   release id kedua → `getBoxModel` dengan id itu error
   "Could not find object with given id". (Inilah tes yang
   gagal SEBELUM M34 dan hijau SESUDAHNYA.)
2. `dom_resolve_node_still_is_the_node`: resolve → id segar →
   `Runtime.callFunctionOn` `this.tagName` → `"DIV"` (tes
   round-trip lama tetap berlaku; periksa apakah
   `dom_resolve_node_round_trip` yang sudah ada cukup —
   bila ya, jangan duplikat, cukup tambah tes #1).

### Gate 2 — raw CDP baru (`cdp-objectid-fresh.mjs`)

Pola Gate 2 M25–M33: reproduksi urutan Gate 1 — resolveNode
`#target` → simpan id A; resolveNode lagi → id B (B ≠ A);
releaseObject A → `getBoxModel {objectId: B}` tetap OK
(width 200); `getBoxModel {objectId: A}` error
"Could not find object with given id" → `{"ok":true}`,
exit 0.

## 4. Gate

### Gate 1 — Playwright DOM (`playwright-dom-mo.mjs`): HARUS MAJU

- SEBELUM M34 (baseline M33): `$ + textContent OK`,
  `$$ count OK`, `waitForSelector OK`, `locator textContent
  OK`, lalu `FAIL boundingBox: expected a box, got null`.
- SESUDAH M34, M34 DONE bila `boundingBox()` LOLOS
  (mengembalikan box 200×100 untuk `#target`). Harapan:
  langkah terakhir `#hidden` `boundingBox() == null` ikut
  lolos dan **Gate 1 HIJAU** — bila gagal di tempat lain,
  catat blocker sebenarnya, jangan ditebak. M34 DONE =
  id segar terbukti + `boundingBox` lolos; hijau penuh
  adalah hasil yang diharapkan, bukan syarat DONE.
- JANGAN ubah isi `playwright-dom-mo.mjs`. Selalu
  `cargo build --offline` (full) dulu sebelum gate.

## 5. Baterai penuh — baseline M33

| Suite | M33 | Harapan M34 |
|---|---|---|
| Default (`cargo test --offline`) | 652/652, 0 warning | 652+N, exit 0, 0 warning |
| Real-text (`--features real-text`) | 672/672 | 672+N, exit 0 |
| No-default (`--no-default-features`) | 652/652 | 652+N, exit 0 |
| Paint real-text (`-p veyra-paint --features real-text`) | 40/40 | 40/40 |
| BiDi (`-p veyra-bidi`) | 28/28 | 28/28 |
| DevTools (`-p veyra-devtools`) | 69/69 | 69+N |
| Stub (`-p veyra-js --no-default-features`) | 9/9 | 9/9 |
| `window_events` | 20/20 | 20/20 |
| `node_dispatch` | 12/12 | 12/12 |
| `node_global` | 12/12 | 12/12 |
| Fuzz release (`./target/release/veyra fuzz --iterations 2000 --seed 42`, binary di-build ulang dulu) | 2000/2000, 0 panics | 2000/2000, 0 panics |
| M11 hash | byte-identik | byte-identik |

Flake yang SUDAH tercatat (bukan regresi bila muncul):
`m12_probe_layouts_stay_out_of_phases`,
`measurer_counters_add_up`, `microbenchmark_split_sane`
(timing-sensitive; konfirmasi dengan run isolasi 3/3 +
run penuh ulang hijau). JANGAN jalankan suite berat
bersamaan.

Catatan kebocoran (bukan gate): tiap resolveNode kini
meninggalkan satu entri `__obj_*` sampai di-release —
model yang SAMA dengan evaluate (Chrome juga begitu;
driver me-release handle-nya). Catat di eval doc; bukan
alasan menahan M34.

## 6. Dokumen

- BARU `docs/OBJECTID_FRESH_EVALUATION.md` (§1–§6 oleh
  subagent, **§7 kosong untuk parent** — tulis
  `*(Diisi parent — bukan subagent.)*`).
- `docs/DEVTOOLS_EVALUATION.md` §3.14 + §4.
- `docs/COMPATIBILITY.md`, `docs/ARCHITECTURE.md` §3.38,
  `docs/ROADMAP.md` (M34 DONE + gap berikutnya yang bernama),
  `docs/ENGINE_DECISIONS.md` §43.
- `BIDI_EVALUATION.md` dan `RETURN_BY_VALUE_EVALUATION.md`
  tidak disentuh.

## 7. Di luar scope

Stability / rAF; `performance`; `getBoundingClientRect`;
`computeBox` / `defaultView`; global `Element`/`HTML*`;
Input; network events; `createUserContext`; navigation
history; `DOM.requestNode`; UI/shell.

## 8. Kriteria DONE

- Kontrak §2 terpenuhi (id segar per resolve; larangan
  §2.2 dipatuhi; komentar `dom_resolve_node` diperbarui).
- Tes §3 hijau (termasuk release-satu-id-meninggalkan-id-lain
  — reuse stabil terbukti tidak terjadi); Gate 2 hijau;
  Gate 1 `boundingBox` lolos (hijau penuh = harapan, bukan
  syarat).
- Baterai §5 hijau + fuzz 2000/2000 + M11 hash identik.
- Dokumen §6 lengkap kecuali §7 eval (punya parent).
- Tidak ada server stray yang tertinggal (`ps aux | grep
  "[v]eyra"` bersih sesudah semua gate).
