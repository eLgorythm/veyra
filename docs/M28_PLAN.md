# Milestone 28 — `Node.dispatchEvent` (Element + Document)

Status: DONE — terverifikasi mandiri parent 2026-11-08 17:17 WIB (default 610/610, real-text 630/630, no-default 610/610, paint 40/40, bidi 28/28, devtools 44/44, stub 9/9, window_events 20/20, node_dispatch 12/12, fuzz 2000/2000 0 panic, M11 hash byte-identik; Gate 2 HIJAU; Gate 1 MERAH di gap berikutnya yang bernama: konstruktor global `Node`). DIGAS El 2026-11-08 16:47 WIB (widget M27). Plan ditulis parent.
Implementasi oleh subagent; verifikasi mandiri oleh parent (seperti M21–M27).

## 0. Kenapa milestone ini

Gate 1 Playwright DOM (`playwright-dom-mo.mjs`) masih MERAH
di M27 — dan koreksi parent di `DOM_EVALUATION.md` §7
menetapkan urutannya dengan tepat: `markTargetElements`
Playwright memanggil `this.document.dispatchEvent(resetEvent)`
SEBELUM loop `element.dispatchEvent(markEvent)`, dan
keduanya `undefined` (hanya `window.dispatchEvent` yang ada,
M24). Jadi lemparan pertama adalah di **document**, bukan
elemen. Perbaikannya satu: `dispatchEvent` di
`Node.prototype` — document dan elemen sama-sama node
(`build_document_proto` merantai ke `node_proto`), jadi satu
binding menutup keduanya. Sesudah ini, `page.$` +
`textContent` + `$$` + `waitForSelector` + `locator` +
`boundingBox` diharapkan hijau sekaligus (semuanya lewat
`_markAsTargetElement`).

## 1. Audit — mesin dispatch sudah ada, tinggal pintu masuknya

Sumber: `crates/veyra-js/src/` + `playwright-core 1.65.0`
`lib/coreBundle.js`.

| Bagian | Status | Lokasi |
|---|---|---|
| Walk propagasi lengkap | ADA | `events.rs:38` `dispatch_js_event` — window capture dulu → node capture (root→parent) → target (capture+bubble, urutan registrasi) → bubble (parent→root) → window bubble terakhir; `finish()` mengembalikan `!(cancelable && default_prevented)` |
| Dispatch event yang sudah dikonstruksi, di window | ADA | `events.rs:97` `dispatch_event_at_window` — target phase saja; validasi + flag `dispatching` oleh caller (binding window) |
| `run_phase` / `run_window_phase` | ADA | `events.rs:194` / `:131` — snapshot listener, `once` dihapus sesudah jalan, `propagation_stopped` dipatuhi, listener yang throw masuk `errors_staging` tanpa menghentikan sisanya, Rust listener di-mirror balik |
| `propagation_path` | ADA | `veyra-dom/src/event.rs:138` — target→root |
| `EventState` | ADA | `bindings.rs:104` — type/bubbles/cancelable/default_prevented/propagation_stopped/target/current_target/target_is_window/current_target_is_window/composed/dispatching |
| Ambil state dari objek Event JS | ADA | `bindings.rs:327` `this_event_state` (downcast `EventData`) |
| Konstruktor `Event`/`CustomEvent` | ADA | `bindings.rs:2554` / `:2658` — `parse_event_init` (`:2487`) membaca bubbles/cancelable/composed, default false; `detail` sebagai own property `__detail` |
| Accessor Event | ADA | `build_event_proto` (`:1504`) — preventDefault, stopPropagation, type/target/currentTarget/bubbles (+ cancelable/defaultPrevented — cek sendiri) |
| `addEventListener`/`removeEventListener` node | ADA | Node prototype (M7); `HostState.listeners` keyed `(node_ptr, type)`; `ListenerEntry` punya capture/once/passive (passive di-parse + disimpan, TIDAK di-enforce — deviasi M24) |
| `dispatchEvent` di global (window) | ADA | `bindings.rs:2933` `set_method(&global, "dispatchEvent", …)` — pola yang harus diikuti binding node (validasi arg, cek `dispatching` → TypeError `"InvalidStateError: Event is already being dispatched"`, panggil `dispatch_event_at_window`, kembalikan `js_bool`) |
| `dispatchEvent` di Node.prototype | TIDAK ADA | — ini M28 |
| `eventPhase` | TIDAK ADA | **Bukan blocker:** 0 kemunculan `eventPhase` di seluruh `coreBundle.js` — Playwright tidak pernah membacanya. Jangan tambahkan di M28. |
| `stopImmediatePropagation` | TIDAK ADA | **Di luar scope:** 2 kemunculan di bundle, keduanya di `consumeEvent` (hit-target/click path, bukan Gate 1); `veyra-dom/src/event.rs:5` mencatatnya sebagai belum diimplementasi. Jangan tambahkan di M28. |

Jalur lain yang memanggil `node.dispatchEvent` di injected
script (baris dari ekstraksi parent M27): select/input fill
(7720–21, 7744–45, 7837–38), helper `dispatchEvent(node,
type, eventInitObj)` (7966) + `node.dispatchEvent(event)`
(8053). Itu jalur **Input** (click/fill) — M28 hanya
membuka pintunya; metode Input-nya sendiri tetap milestone
terpisah. Jangan kejar fill di M28.

## 2. Kontrak — `Node.prototype.dispatchEvent(event)`

1. `this` harus wrapper node (`this_node`, pola
   `addEventListener`); argumen harus objek Event
   (`this_event_state`) — selain itu TypeError
   (`"method called on a non-Event object"` / pola yang sama
   dengan binding window).
2. Bila `event_state.dispatching` sudah true → TypeError
   `"InvalidStateError: Event is already being dispatched"`
   (persis pesan M24 — jangan parafrase).
3. Set `target` = node ini (`target_is_window = false`),
   `dispatching = true`, lalu jalankan walk yang SAMA dengan
   `dispatch_js_event`: window capture → node capture →
   target → bubble (hanya bila `event.bubbles`) → window
   bubble terakhir (hanya bila bubbles). `currentTarget`
   di-update tiap fase (pola `run_phase`/`run_window_phase`);
   `currentTarget` = null sesudah dispatch selesai (`finish`).
4. Kembalikan boolean `!(cancelable && default_prevented)`
   — persis `finish()`. `preventDefault()` pada event yang
   tidak cancelable tidak berpengaruh (sudah begitu di
   proto).
5. `composed` dibaca dari event tapi tidak mengubah walk
   (tanpa shadow DOM — deviasi tercatat, sama seperti M24).
6. Listener `once` terhapus sesudah jalan; listener yang
   throw tidak menghentikan sisanya (error masuk
   `errors_staging`, pola `run_phase` — binding TIDAK
   memanggil `drain_staging` sendiri, ikuti binding window).
7. Event yang sama BOLEH di-dispatch ulang sesudah selesai
   (`dispatching` di-clear oleh `finish` — cek
   `dispatch_event_at_window` melakukan clear eksplisit;
   walk node harus melakukan hal yang sama).
8. `detail` CustomEvent tetap terbaca sesudah dispatch
   (accessor `__detail` tidak tersentuh).

## 3. Desain implementasi

### 3.1 `events.rs` — JANGAN duplikasi walk

- Fungsi baru, mis. `dispatch_event_at_node(ctx, state,
  event_state, event_obj, target)` — menerima event yang
  SUDAH dikonstruksi + target node, lalu menjalankan walk
  (window capture → … → window bubble) dengan
  `run_phase` / `run_window_phase` / `propagation_path` /
  `finish` yang sudah ada.
- Refactor `dispatch_js_event` supaya MEMAKAI jalan yang sama
  (ia hanya berbeda di pembuatan `EventState` + `event_obj`
  baru via `wrap_event`, lalu memanggil fungsi walk yang
  sama). Satu walk, dua pintu masuk — jangan ada dua salinan
  loop propagasi. `dispatch_event_at_window` tetap seperti
  adanya (target phase window saja).
- `dispatch_event_at_node` harus men-set `dispatching =
  true` di awal dan meng-clear-nya di akhir (termasuk jalur
  early-return saat propagasi berhenti — audit `finish` dan
  semua `return` di walk; flag yang tertinggal true akan
  membuat event itu tidak bisa dipakai lagi).

### 3.2 `bindings.rs` — binding di Node prototype

- Tambahkan `"dispatchEvent"` di `build_node_proto`
  (di samping `addEventListener`/`removeEventListener`,
  bukan di global): `this` = node, arg 0 = event object
  (`this_event_state`), cek `dispatching` → TypeError
  InvalidStateError (persis M24), panggil
  `dispatch_event_at_node`, kembalikan `js_bool(hasil)`.
- Document otomatis mendapatkannya (document proto merantai
  ke node proto) — verifikasi dengan tes, jangan asumsi.
- **JANGAN sentuh `veyra-dom`, `veyra-layout`, `veyra-css`,
  `veyra-devtools`, `veyra-bidi`.** Ini murni `veyra-js`
  (tidak ada perubahan CDP/BiDi, tidak ada `EngineCommand`
  baru, tidak ada metode `Engine` baru).

### 3.3 Yang TIDAK dilakukan

- Tidak ada `eventPhase` (0 pemakaian di Playwright).
- Tidak ada `stopImmediatePropagation` (jalur click, bukan
  Gate 1).
- Tidak ada `composed` path / shadow DOM.
- Tidak ada Input (click/fill/type/keyboard/mouse) — hanya
  pintu `dispatchEvent` yang mereka pakai.
- Tidak ada perubahan pada `window.dispatchEvent` (M24)
  kecuali refactor walk yang mengharuskannya (dan bila
  refactor menyentuhnya, tes `window_events` 20/20 harus
  tetap hijau).

## 4. Tes

### 4.1 Baseline (WAJIB, sebelum implementasi)

Jalankan Gate 1 (§4.3) terhadap tree TANPA M28. Harus tetap
MERAH dengan FAIL line yang sama seperti M27:
`FAIL flow: elementHandle.textContent: TypeError: not a callable function (<devtools>:1:52)`,
stack `at <main> (<devtools>:8208:32)`. Simpan outputnya
(`gate1-baseline.txt` di `~/workspace/m28-logs/`).

### 4.2 Tes Rust (baru, file baru `crates/veyra-js/tests/node_dispatch.rs` — pola `window_events.rs` M24)

Fixture: dokumen kecil (`#app > #target` + `#sibling`),
listener dicatat ke array JS lalu dibaca kembali
(pola M24). Minimal 12 tes:

1. **dispatch_element_basic:** listener elemen menerima
   event; `target` === elemen; `currentTarget` === elemen
   saat jalan; `type` benar; return `true`.
2. **dispatch_bubbles_order:** capture window → capture
   document → capture #app → target #target → bubble #app
   → bubble document → bubble window (catat urutan ke
   array, assert persis). Event `bubbles:true`.
3. **dispatch_no_bubble:** `bubbles:false` → hanya capture
   + target; tidak ada bubble (window bubble tidak jalan).
4. **dispatch_cancelable_prevented:** `cancelable:true` +
   listener memanggil `preventDefault()` → return `false`.
5. **dispatch_non_cancelable:** `cancelable:false` +
   `preventDefault()` → return `true`
   (`defaultPrevented` tetap false).
6. **dispatch_document:** `document.dispatchEvent` —
   listener document jalan, `target` === document; urutan
   window capture → document (target) → window bubble.
7. **dispatch_window_listeners_run:** window capture +
   bubble listener jalan untuk event yang di-dispatch di
   node (bukan hanya window.dispatchEvent).
8. **dispatch_stop_propagation:** capture listener di #app
   memanggil `stopPropagation()` → listener target TIDAK
   jalan, return tetap `true`.
9. **dispatch_redispatch_while_dispatching:** listener
   memanggil `dispatchEvent(eventYangSama)` di tengah
   dispatch → TypeError InvalidStateError; listener lain
   tetap jalan (error ter-staging, bukan abort).
10. **dispatch_reuse_after_finish:** event yang sama
    di-dispatch dua kali berurutan → keduanya sukses
    (flag `dispatching` di-clear).
11. **dispatch_non_event_arg:** `dispatchEvent({})` /
    `dispatchEvent("x")` / tanpa argumen → TypeError.
12. **dispatch_once_and_throw:** listener `once` jalan
    sekali lalu terhapus; listener yang throw tidak
    menghentikan listener berikutnya; `detail` CustomEvent
    tetap terbaca sesudah dispatch.

### 4.3 Gate 1 (PRIMER)

Script yang SUDAH ADA
`crates/veyra-devtools/tests/client/playwright-dom-mo.mjs`
(jangan tulis ulang — pakai apa adanya):

- `page.$('#target')` → `textContent()` == teks yang
  diharapkan; `page.$$('li')` → 3; `waitForSelector('#late')`
  → ketemu; `locator('#target').textContent()`; 
  `elementHandle.boundingBox()` → `{x, y, width: 200,
  height: 100}` (±1px); `page.$('#hidden')` →
  `boundingBox()` → `null`.
- **Ekspektasi M28: HIJAU, exit 0.** Ini pertama kalinya
  alur Playwright DOM penuh hijau (M26 hijau di screenshot,
  M27 merah di dispatchEvent).
- Bila MASIH MERAH di method yang bernama jelas → itu gap
  berikutnya, M28 tetap DONE (Node.dispatchEvent dibuktikan
  tes Rust + Gate 2); JANGAN kejar gap itu di M28. Dua
  kandidat yang sudah diketahui dari audit M27 §7:
  (a) `DOM.requestNode` mengemisikan `setChildNodes`
  SESUDAH respons (Chrome: sebelum) — toleransi Playwright
  belum teruji; (b) apa pun yang muncul sesudah
  `_markAsTargetElement` lolos.

### 4.4 Gate 2 (smoke CDP mentah)

Script Node baru
`crates/veyra-devtools/tests/client/cdp-node-dispatch.mjs`
(pola `cdp-dom.mjs` M27):

- Spawn `veyra devtools --port 0`, WS, `Page.enable`,
  `Page.navigate` ke fixture kecil, tunggu load.
- `Runtime.evaluate` skrip yang: pasang listener capture/
  bubble di window/document/#app/#target (catat urutan),
  `document.getElementById('target').dispatchEvent(new
  CustomEvent('t', {bubbles:true, cancelable:true}))`,
  kembalikan `{order, returned}`; assert urutan persis
  [window-capture, doc-capture, app-capture, target,
  app-bubble, doc-bubble, window-bubble] dan `returned ===
  true`.
- Evaluasi kedua: listener `preventDefault()` +
  `cancelable:true` → `returned === false`; evaluasi
  ketiga: `document.dispatchEvent(new CustomEvent('d'))`
  → listener document jalan.
- Exit 0, output `{"ok":true, ...}`.

### 4.5 Gate 3 — tidak ada

Dispatch adalah pemanggilan listener yang sudah ada; tidak
ada hot path baru, tidak ada alokasi per-frame. Alasan
dicatat, bukan diukur.

## 5. Baterai penuh (§7 baseline — harus hijau semua)

- `cargo test --offline` (default): 598 + baru, 0 warning.
- `cargo test --offline --features real-text`: 618 + baru.
- `cargo test --offline --no-default-features`: 598 + baru.
- `cargo test --offline --features real-text -p veyra-paint`: 40/40.
- `cargo test --offline -p veyra-bidi`: 28/28.
- `cargo test --offline -p veyra-devtools`: 44 + baru
  (tidak ada tes devtools baru yang diharapkan — bila
  bertambah, jelaskan kenapa).
- `cargo test --offline -p veyra-js --no-default-features`: 9/9
  (cek stub yang BENAR — lihat temuan M23).
- `cargo test --offline -p veyra-js`: tes `window_events`
  20/20 harus tetap hijau (refactor walk tidak boleh
  merusak M24).
- M11 hash byte-identik (`m11_style_hashes_unchanged`,
  `m11_geometry_hashes_unchanged` — bila hash bergerak,
  perubahan SALAH, revert).
- Layout-fuzz release 2000 iterasi, 0 panic.
- Warning baru di file yang disentuh = 0 (warning pre-existing
  BOLEH tetap — catat, jangan klaim sebagai milikmu).

## 6. Dokumen

- Baru: `docs/NODE_DISPATCH_EVALUATION.md` — §1 ringkasan,
  §2 desain + kontrak, §3 hasil Gate 1/2 + baseline,
  §4 deviasi + batasan (tanpa eventPhase, tanpa
  stopImmediatePropagation, composed disimpan-tidak-diobservasi,
  passive tidak di-enforce — warisan M24), §5–§6 seperti
  pola M27, **§7 Verifikasi mandiri parent — DIKOSONGKAN
  untuk parent**.
- Update: `JS_EVALUATION.md` §8 (tambah dispatchEvent node
  + koreksi atribusi M27: lemparan pertama document,
  bukan elemen), `COMPATIBILITY.md` (baris dispatchEvent +
  Playwright DOM gate), `ARCHITECTURE.md` §3.32,
  `ROADMAP.md` (M28 DONE), `ENGINE_DECISIONS.md` §37.
  `DEVTOOLS_EVALUATION.md` dan `BIDI_EVALUATION.md` TIDAK
  disentuh (tidak ada perubahan protokol).
- `M28_PLAN.md` ini → DONE (status line di atas diperbarui
  setelah verifikasi parent, bukan oleh subagent).
- **JANGAN sentuh `~/MEMORY.md`.** Itu urusan parent.
- Jangan ubah ekspektasi tes lama tanpa komentar yang
  menjelaskan alasannya (pola M23).

## 7. Catatan untuk subagent

- Baca `crates/veyra-js/src/events.rs` SELURUHNYA (294
  baris) + `bindings.rs:104` (EventState), `:327`
  (`this_event_state`), `:717` (`build_node_proto`),
  `:1504` (`build_event_proto`), `:2487`
  (`parse_event_init`), `:2933` (binding window
  dispatchEvent — pola yang diikuti), `:2554`/`:2658`
  (konstruktor Event/CustomEvent) SEBELUM menulis kode.
- Baca `docs/DOM_EVALUATION.md` §7 (koreksi parent soal
  document-dulu) + `docs/WINDOW_EVENTS_EVALUATION.md` §7
  (verifikasi M24).
- Jalankan Gate 1 SEBELUM implementasi (baseline §4.1)
  dan simpan outputnya.
- Log lengkap (stdout+stderr) tiap command verifikasi ke
  `~/workspace/m28-logs/` (buat direktorinya bila belum ada).
