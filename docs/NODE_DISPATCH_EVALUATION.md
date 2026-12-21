# `Node.prototype.dispatchEvent` (M28)

## 1. Ringkasan

M28 mengimplementasi `Node.prototype.dispatchEvent` — pintu
masuk yang hilang untuk event yang sudah dikonstruksi di node.
Mesin dispatch-nya sudah ada sejak M7/M24
(`dispatch_js_event`: window capture → node capture → target
→ bubble → window bubble); M28 hanya menambahkan
`dispatch_event_at_node` di atas walk yang SAMA (refactor,
bukan salinan kedua) + binding `"dispatchEvent"` di
`build_node_proto`. Document mendapatkannya otomatis lewat
rantai document proto → node proto (diverifikasi tes, bukan
asumsi).

Gate 1 Playwright DOM (`playwright-dom-mo.mjs`) **bergerak
maju satu langkah**: blocker `dispatchEvent` HILANG — gagal
sekarang di gap berikutnya yang bernama jelas, **`Node`
constructor global tidak didefinisikan** (`ReferenceError:
Node is not defined`, `previewNode` injected script memakai
`Node.TEXT_NODE` / `Node.ELEMENT_NODE`). Per plan §4.3, M28
tetap DONE: `Node.dispatchEvent` dibuktikan 12 tes Rust +
Gate 2 (HIJAU).

## 2. Desain

### 2.1 Jalur kode

- **`events.rs` (refactor, satu walk):**
  `run_propagation_walk(ctx, state, target, event_state,
  event_obj)` — window capture → node capture (root → parent)
  → target (capture+bubble, urutan registrasi) → bubble
  (parent → root, hanya bila `bubbles`) → window bubble
  terakhir (hanya bila `bubbles`). Semua jalur keluar lewat
  `finish`. `dispatch_js_event` (M7, event baru) dan
  `dispatch_event_at_node` (M28, event sudah dikonstruksi)
  sama-sama memanggilnya — tidak ada salinan kedua loop
  propagasi. `dispatch_event_at_window` (M24, target phase
  window saja) tidak berubah kecuali `finish` kini yang
  meng-clear `dispatching` (baris clear eksplisit di sana
  dihapus — satu tempat, bukan dua).
- **`dispatch_event_at_node`** — set `dispatching = true`,
  `target = node`, `target_is_window = false`, lalu jalankan
  walk. `finish` meng-clear `dispatching` di SEMUA jalur
  keluar (termasuk early-return saat propagasi berhenti),
  jadi event yang sama bisa di-dispatch ulang sesudah selesai.
- **`bindings.rs` (`build_node_proto`)** — `"dispatchEvent"`
  di samping `addEventListener` / `removeEventListener`:
  `this` = node (`this_node`), arg 0 = objek Event
  (`this_event_state` → TypeError `"method called on a
  non-Event object"` bila bukan Event, `"dispatchEvent
  requires an Event argument"` bila tanpa argumen), cek
  `dispatching` → TypeError persis M24
  (`"InvalidStateError: Event is already being dispatched"`),
  panggil `dispatch_event_at_node`, kembalikan
  `js_bool(!(cancelable && default_prevented))`.
- **Tidak disentuh:** `veyra-dom`, `veyra-layout`,
  `veyra-css`, `veyra-devtools`, `veyra-bidi`, `~/MEMORY.md`.
  Tidak ada `EngineCommand` baru, tidak ada metode `Engine`
  baru, tidak ada perubahan protokol.

### 2.2 Kontrak (plan §2 — semua terpenuhi)

1. `this` harus wrapper node; argumen harus objek Event —
   selain itu TypeError (pola binding window).
2. `dispatching` sudah true → TypeError InvalidStateError
   persis M24.
3. `target` = node ini, `target_is_window = false`;
   `currentTarget` di-update tiap fase; `currentTarget` =
   null sesudah selesai (`finish`).
4. Return `!(cancelable && default_prevented)` — persis
   `finish()`; `preventDefault()` pada event non-cancelable
   tidak berpengaruh.
5. `composed` dibaca tapi tidak mengubah walk (tanpa shadow
   DOM — deviasi tercatat).
6. Listener `once` terhapus sesudah jalan; listener yang
   throw masuk `errors_staging`, tidak menghentikan sisanya
   (binding tidak memanggil `drain_staging` sendiri — sama
   seperti binding window).
7. Event yang sama BOLEH di-dispatch ulang sesudah selesai
   (`finish` meng-clear `dispatching`).
8. `detail` CustomEvent tetap terbaca sesudah dispatch.

## 3. Tes Rust (12 baru, `crates/veyra-js/tests/node_dispatch.rs`)

Fixture (`#app > #target` + `#sibling`); listener mencatat
ke array JS lalu dibaca kembali (pola M24 `window_events.rs`).

1. `dispatch_element_basic` — listener elemen jalan;
   `target === elemen`, `currentTarget === elemen` saat
   jalan, `type` benar, return `true`.
2. `dispatch_bubbles_order` — urutan persis
   [window-capture, doc-capture, app-capture, target,
   app-bubble, doc-bubble, window-bubble], return `true`.
3. `dispatch_no_bubble` — `bubbles:false` → hanya capture +
   target; tidak ada bubble (window bubble pun tidak jalan).
4. `dispatch_cancelable_prevented` — `cancelable:true` +
   `preventDefault()` → return `false`,
   `defaultPrevented` true di dalam listener.
5. `dispatch_non_cancelable` — `cancelable:false` +
   `preventDefault()` → return `true`,
   `defaultPrevented` tetap false.
6. `dispatch_document` — `document.dispatchEvent`:
   listener document jalan, `target === document`, urutan
   [window-capture, doc-target, window-bubble].
7. `dispatch_window_listeners_run` — window capture +
   bubble jalan untuk event yang di-dispatch DI node.
8. `dispatch_stop_propagation` — capture di #app memanggil
   `stopPropagation()` → listener target TIDAK jalan,
   return tetap `true`, urutan berhenti di app-capture.
9. `dispatch_redispatch_while_dispatching` — listener
   memanggil `dispatchEvent(eventYangSama)` di tengah
   dispatch → TypeError InvalidStateError (ditangkap
   listener); listener lain tetap jalan.
10. `dispatch_reuse_after_finish` — event yang sama
    di-dispatch dua kali berurutan → keduanya sukses,
    listener jalan 2×.
11. `dispatch_non_event_arg` — `dispatchEvent({})` /
    `dispatchEvent("x")` / tanpa argumen → TypeError.
12. `dispatch_once_and_throw` — listener `once` jalan
    sekali dalam dua dispatch; listener yang throw tidak
    menghentikan berikutnya (error ter-staging sebagai
    script error `"boom"`); `detail` CustomEvent tetap 7.

## 4. Deviasi + batas (dicatat, bukan disembunyikan)

1. **Tanpa `eventPhase`** — 0 kemunculan di
   `coreBundle.js`; Playwright tidak pernah membacanya.
2. **Tanpa `stopImmediatePropagation`** — 2 kemunculan di
   bundle, keduanya di `consumeEvent` (jalur hit-target /
   click, bukan Gate 1); `veyra-dom/src/event.rs:5`
   mencatatnya sebagai belum diimplementasi.
3. **`composed` disimpan, tidak diobservasi** — tanpa
   shadow DOM (warisan M24).
4. **`passive` di-parse + disimpan, TIDAK di-enforce**
   (warisan M24).
5. **Urutan listener JS-dulu-lalu-Rust** per node/fase
   (warisan `events.rs` — urutan registrasi tidak
   dipertahankan lintas dua store).
6. **Tidak ada perubahan pada `window.dispatchEvent`**
   kecuali refactor walk yang mengharuskannya; tes
   `window_events` 20/20 harus tetap hijau (lihat §6).

## 5. Real-client results

### Baseline (sebelum implementasi)

Gate 1 terhadap tree TANPA M28 — tetap MERAH dengan FAIL
line M27 yang sama (log `~/workspace/m28-logs/gate1-baseline.txt`):
```
FAIL flow: elementHandle.textContent: TypeError: not a callable function (<devtools>:1:52)
    at <main> (<devtools>:8208:32)
```

### Gate 1 — Playwright DOM (`playwright-dom-mo.mjs`): MERAH di gap berikutnya yang bernama

**Catatan metodologi (jebakan yang sempat terjadi):**
run pertama sesudah implementasi MASIH menunjukkan FAIL
line M27 yang sama — karena harness `playwright-dom-mo.mjs`
TIDAK me-rebuild binary (`target/debug/veyra` masih
bertanggal 09:19, sebelum edit 09:51); `cargo build -p
veyra-js` hanya membangun library, bukan binary. Sesudah
`cargo build` penuh (binary 09:52), Gate 1 bergerak maju.
Pelajaran: gate script ini harus dijalankan sesudah build
binary, bukan sesudah build library saja.

Hasil sesudah rebuild (log `~/workspace/m28-logs/gate1.txt`,
exit 1):
```
FAIL flow: elementHandle.textContent: ReferenceError: Node is not defined (<devtools>:1:52)
    at <main> (<devtools>:8045:32)
```

Akar masalah (diekstrak dari `coreBundle.js`
`source5`, 8.634 baris — sama persis dengan file rakitan
M27): `previewNode(node)` memakai `Node.TEXT_NODE`
(baris 8041) dan `Node.ELEMENT_NODE` (baris 8043);
`Node` global tidak didefinisikan di Veyra sama sekali.
`previewNode` dipanggil dari `_generateSelectors`
(baris 8077: `preview: this.previewNode(m)`) — jalur
yang dipakai Playwright saat memformat info elemen
(`textContent()` memanggilnya sesudah
`_markAsTargetElement` lolos). Pemakaian `Node.*` di
injected script: ~20 tempat (`Node.TEXT_NODE`,
`Node.ELEMENT_NODE`, `Node.DOCUMENT_NODE`,
`Node.COMMENT_NODE`) + `instanceof Node` (baris 7675,
jalur select/Input). Yang dibutuhkan berikutnya:
konstruktor global `Node` dengan konstanta numerik
(`ELEMENT_NODE=1`, `TEXT_NODE=3`, `COMMENT_NODE=8`,
`DOCUMENT_NODE=9`, …) dan dukungan `instanceof`.
Per plan §4.3, M28 TIDAK mengejarnya — ini gap
berikutnya (kandidat M29).

Yang TERBUKTI lolos oleh pergerakan ini:
`_markAsTargetElement` (document + element
`dispatchEvent`) sudah tidak melempar — Gate 1 kini
gagal JAUH sesudahnya, di pemformatan hasil.

### Gate 2 — raw CDP (`cdp-node-dispatch.mjs`): HIJAU

```
{"ok":true,"order":["window-capture","doc-capture","app-capture","target","app-bubble","doc-bubble","window-bubble"],"returned":true,"cancelled":false,"docDispatch":{"ran":true,"targetIsDoc":true,"returned":true}}
```
Urutan propagasi persis, return `true`,
`preventDefault()` + cancelable → `false`,
`document.dispatchEvent` jalan dengan `target ===
document`.

### Gate 3

Tidak ada (alasan dicatat): dispatch adalah pemanggilan
listener yang sudah ada; tidak ada hot path baru, tidak
ada alokasi per-frame — sama seperti M25/M26/M27.

## 6. Baterai penuh (§5 plan) — semua run saya sendiri

- **Default** (`cargo test --offline`, log
  `~/workspace/m28-logs/test-default.txt`): **610/610,
  0 failed, 0 warning**, exit 0 (598 + 12 baru M28).
  M11 hash `m11_geometry_hashes_unchanged` +
  `m11_style_hashes_unchanged` byte-identik.
- **Real-text** (`cargo test --offline --features real-text`,
  log `test-real-text.txt`): **630/630, 0 failed**,
  exit 0; M11 hash byte-identik. Satu warning
  PRE-EXISTING: `veyra-paint` tests/raster.rs:241
  (`unused_mut`) — sudah ada sebelum M28, bukan regresi.
- **No-default** (`cargo test --offline --no-default-features`,
  log `test-no-default.txt`): **610/610, 0 failed**,
  exit 0; M11 hash byte-identik. 15 warning PRE-EXISTING:
  dead-code fuzz-helper `veyra-cli` — bukan regresi.
  (Catatan M23 tetap berlaku: run workspace no-default
  TIDAK menguji stub build karena feature unification —
  cek stub yang benar di bawah.)
- **Paint real-text** (`cargo test -p veyra-paint --features
  real-text`, log `test-paint-real-text.txt`): **40/40**,
  0 failed.
- **BiDi** (`cargo test -p veyra-bidi`, log `test-bidi.txt`):
  **28/28**, 0 failed.
- **DevTools** (`cargo test -p veyra-devtools`, log
  `test-devtools.txt`): **49 total = 5 lib + 44
  integration** — integration tetap 44/44, tidak ada tes
  devtools baru (sesuai ekspektasi plan §5: M28 tidak
  menyentuh devtools).
- **Stub** (`cargo test -p veyra-js --no-default-features`,
  log `test-stub.txt`): **9/9**.
- **window_events** (`cargo test -p veyra-js --test
  window_events`, log `test-window-events.txt`):
  **20/20** — refactor walk tidak merusak M24.
- **Fuzz release** (`./target/release/veyra layout-fuzz
  --iterations 2000`, log `fuzz-release.txt`): **2000/2000,
  0 panics**, slowest 20.581 µs (#728), exit 0.

## 7. Verifikasi mandiri parent (2026-11-08, run sendiri — bukan angka subagent)

**Baterai penuh (log `/tmp/m28-v-*.txt`, semua run saya
sendiri):**

- **Default** (`cargo test --offline`): **610/610, 0 failed,
  0 warning**, exit 0 — TAPI run pertama saya exit 101 di
  499+1: `layout::tests::m12_probe_layouts_stay_out_of_phases`
  panik (`layout.rs:2537`, "this fixture runs probe layouts").
  Itu flake yang SUDAH DIKENAL (bukan regresi M28):
  tes yang sama lolos 3/3 saat di-run sendiri, dan
  re-run baterai penuh sesudahnya hijau 610/610.
  DevTools integration 44/44 di dalam run ini.
- **Real-text**: **630/630, 0 failed**; M11 hash ok; 2 baris
  warning = 1 pre-existing (`veyra-paint` raster.rs:241
  `unused_mut`) + baris ringkasannya.
- **No-default**: **610/610, 0 failed**; M11 hash ok; 16 baris
  warning = 15 pre-existing dead-code fuzz-helper
  `veyra-cli` + ringkasan.
- **Paint real-text**: **40/40** (2 baris warning =
  raster.rs:241 + ringkasan, sama seperti real-text).
- **BiDi**: **28/28**, 0 warning. **Stub**
  (`-p veyra-js --no-default-features`): **9/9** (16 baris
  warning = stub-build pre-existing, pola M23).
  **window_events**: **20/20**, 0 warning — refactor walk
  tidak merusak M24. **node_dispatch: 12/12** (juga 12/12
  di real-text dan no-default).
- **Fuzz release** (`./target/release/veyra layout-fuzz
  --iterations 2000`, binary 17:05 — LEBIH BARU dari edit
  source 16:51, jadi valid terhadap tree M28): **2000/2000,
  0 panics**, slowest 41.394 µs (#318; varians VM).

**Baca kode (saya sendiri):** `events.rs` —
`run_propagation_walk` SATU walk, dipakai
`dispatch_js_event` dan `dispatch_event_at_node`; semua
jalur keluar lewat `finish`, dan `finish` satu-satunya
tempat yang meng-clear `dispatching` (clear eksplisit lama
di `dispatch_event_at_window` sudah tidak ada — tidak ada
double-clear). `dispatch_js_event` tidak mengubah perilaku:
event buatan engine tetap `dispatching=false` selama walk,
sama seperti sebelum M28. Binding `dispatchEvent` di
`build_node_proto` (`bindings.rs:953`) persis pola M24
(`this_node`, `this_event_state`, pesan InvalidStateError
yang sama, return bool).

**Gate 1 (run saya, sesudah `cargo build` penuh):** exit 1,
byte-identik dengan klaim subagent:
`FAIL flow: elementHandle.textContent: ReferenceError: Node
is not defined (<devtools>:1:52)`, stack
`at <main> (<devtools>:8045:32)`. Baseline (log
`~/workspace/m28-logs/gate1-baseline.txt`) saya cek: FAIL
line M27 yang sama persis. Blocker `dispatchEvent` SUDAH
HILANG — `_markAsTargetElement` lolos.

**Gap berikutnya — saya verifikasi substansinya sendiri
(dari `coreBundle.js` `source5`):** 19 pemakaian `Node.*`
(`TEXT_NODE`, `ELEMENT_NODE`, `COMMENT_NODE`,
`DOCUMENT_NODE`) + 1× `instanceof Node` (jalur
select/Input); badan `previewNode` memakai
`Node.TEXT_NODE` lalu `Node.ELEMENT_NODE`; grep
membuktikan TIDAK ADA global `"Node"` di `veyra-js`.
Catatan jujur soal nomor baris: ekstraksi naif saya
menghasilkan 8.652 baris (naik ~18 dari file rakitan 8.634
baris yang dipakai subagent), jadi nomor baris persis
(8041/8043/8077/7675 di §5) bergeser menurut ekstraksi —
substansinya (fungsi + konstanta + hitungan) terkonfirmasi,
nomornya jangan dikutip sebagai pasti.

**Gate 2 (run saya):** HIJAU exit 0, output byte-identik
dengan subagent (`order` 7 fase persis, `returned:true`,
`cancelled:false`, `docDispatch` lengkap).

**Koreksi:** tidak ada. Semua klaim subagent di §5–§6
ter-reproduksi oleh run saya. M28 DONE.

## 8. Gap analysis — apa selanjutnya

1. **Konstruktor global `Node`** (konstanta
   `ELEMENT_NODE`/`TEXT_NODE`/`DOCUMENT_NODE`/
   `COMMENT_NODE` + `instanceof Node`) — blocker Gate 1
   yang bernama jelas sesudah M28. Dipakai ~20 tempat di
   injected script (aria snapshot, `elementText`,
   selector, `previewNode`/`_generateSelectors`).
   Kandidat M29.
2. **BiDi `browsingContext.locateNodes`** (jalur
   Puppeteer) — permukaan terpisah: locator
   css/xpath/innerText/accessibility, `startNodes`,
   `serializationOptions`, serialisasi node BiDi.
3. **Input** (click/fill/type/keyboard/mouse) — langkah
   Playwright berikutnya sesudah DOM; butuh event dispatch
   node juga (klik mensintesis event di target) — pintunya
   sudah dibuka M28.
4. **Network events** (`page.on('request')`,
   `networkidle`), **`browser.createUserContext`**
   (`browser.newContext()`), **navigation history**
   (back/forward), **`captureBeyondViewport`**,
   **jpeg/webp**, **clip BiDi**, **full-page screenshot**
   — gap yang sudah bernama di M26/M27 §8, tidak berubah.
5. **`eventPhase` / `stopImmediatePropagation`** —
   belum diimplementasi; `eventPhase` 0 pemakaian di
   Playwright, `stopImmediatePropagation` hanya di jalur
   click.
