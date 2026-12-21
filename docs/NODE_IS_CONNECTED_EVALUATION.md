# `Node.isConnected` (M33)

## 1. Ringkasan

M33 mengimplementasi accessor read-only `Node.isConnected` di
`build_node_proto` (`crates/veyra-js/src/bindings.rs` saja —
`veyra-dom`, `veyra-layout`, `veyra-css`, `veyra-devtools`,
`veyra-bidi` tidak disentuh): parent-chain walk sampai
`Document`, `true` bila walk mencapai node dengan `kind ==
NodeKind::Document`, `false` bila tidak. Document sendiri →
`true` (0 langkah); elemen `createElement` yang belum
di-append → `false`; subtree detached → `false`.

Gate 1 Playwright DOM (`playwright-dom-mo.mjs`) **bergerak
maju DUA langkah sekaligus, bukan satu**: `waitForSelector`
LOLOS (`waitForSelector OK`) dan `locator textContent` LOLOS
— lalu gagal di `boundingBox: expected a box, got null`.
Akar boundingBox BUKAN di M33: `DOM.getBoxModel` dipanggil
driver dengan objectId `"20"` yang SUDAH di-release driver
sendiri (protokol log `DEBUG=pw:protocol`: `releaseObject`
id 47 → `getBoxModel` id 81 memakai id yang sama) — Veyra
menjawab `-32602 "Could not find object with given id"`,
`_sendMayFail` → `null` → `boundingBox()` → `null`.
Penyebabnya: `DOM.resolveNode` Veyra mengembalikan objectId
STABIL per node (`object_id_for_node` memakai wrapper cache
— id 39 dan id 44 sama-sama `"20"`), sementara Chrome
minting id BARU tiap resolve; me-release satu handle
sementara Veyra ikut membunuh handle `target` yang masih
hidup. Itu gap bernama jelas (kandidat M34: kesegaran
objectId), di luar scope M33.

**Dua koreksi terhadap audit plan §2.3** (dibuktikan dari
source driver + log protokol, bukan tebakan):
1. `waitForSelector` TIDAK mengecek "stable" — `Frame.waitForSelector`
   (coreBundle.js) per poll hanya memanggil
   `injected.elementState(element, "visible")` langsung.
   Stability check (`checkElementStates` dengan
   `["visible", "stable"]` → `_checkElementIsStable` →
   `requestAnimationFrame` / `performance.now()` /
   `getBoundingClientRect()`) hidup di jalur actionability
   (`_waitAndScrollIntoViewIfNeeded`, dipakai click/fill/dkk),
   BUKAN di `waitForSelector`. Jadi `requestAnimationFrame`
   yang masih `undefined` BUKAN blocker `waitForSelector` —
   ia blocker jalur action (klik/dkk) sesudahnya.
2. `locator.textContent()` TIDAK lewat `elementText()` —
   callback driver-nya `(injected, element3) => ({ result:
   element3.textContent })`, baca properti langsung.
   `elementText()` (yang punya `root instanceof
   HTMLInputElement`) dipakai jalur lain (`page.textContent`
   / `innerText`), bukan locator ini.

## 2. Desain

### 2.1 Jalur kode

- **`build_node_proto` (`bindings.rs`, sesudah accessor
  `ownerDocument`)** — pola M29: `define_accessor(&proto,
  "isConnected", Some(get), None, ctx)?`, getter memakai
  `this_node(this)?`.
- **Getter** — loop: bila `current.borrow().kind` adalah
  `NodeKind::Document` → `BoaValue::from(true)`; bila
  `parent_node(&current)` adalah `Some(parent)` → lanjut ke
  parent; bila `None` → `BoaValue::from(false)`.
  `parent_node` (`veyra-dom/src/node.rs:447`) sudah ada —
  tidak ada perubahan `veyra-dom`, tidak ada state baru di
  `HostState`, tidak ada perubahan protocol/layout/paint/
  style.
- **Bukan blanket-true**: tes `false` (elemen detached,
  subtree detached, append-lalu-`removeChild`) adalah
  load-bearing — blanket-true akan menggagalkan 3 dari 8
  tes baru.

### 2.2 Yang dicek dulu (bukan asumsi)

- `removeChild` SUDAH ada sebagai API JS publik
  (bindings.rs:800, `remove_child` di node.rs:409
  mengosongkan `parent = None`) — jadi tes append-lalu-lepas
  BISA ditulis tanpa membangun API detach baru (plan §3).
  `remove()` (tanpa parent) tetap belum ada — dicatat,
  bukan dibangun.
- `NodeKind` tidak punya varian `DocumentFragment` (hanya
  Document / DocumentType / Element / Text / Comment) —
  kasus "root-nya DocumentFragment → false" di plan §2.1
  tidak dapat terjadi di Veyra saat ini; tidak ada fragment
  untuk dites. Dicatat di §4.

## 3. Tes (8 baru, `crates/veyra-js/tests/node_isconnected.rs`)

Pola `node_global.rs` (fixture HTML kecil, `eval` →
`JsValue::Bool`):

| Tes | Yang dibuktikan |
|---|---|
| `document_is_connected` | Document → `true` |
| `document_element_is_connected` | `documentElement` → `true` |
| `element_in_document_is_connected` | `#target` → `true` |
| `text_node_in_document_is_connected` | text node `#target.firstChild` → `true` |
| `detached_created_element_is_not_connected` | `createElement` belum di-append → `false` (anti-blanket-true) |
| `detached_subtree_is_not_connected` | child yang di-append ke div detached → `false` (parent maupun child) |
| `append_then_remove_child_is_not_connected` | append → `true`, `removeChild` → `false` |
| `instanceof_node_still_holds` | `instanceof Node` tetap benar, attached maupun detached |

Semua 8 lolos di run pertama (`cargo test -p veyra-js
--test node_isconnected`, 0,04 dtk).

## 4. Deviasi + batas (dicatat, bukan disembunyikan)

- **Tidak ada `DocumentFragment`** di `NodeKind` — kasus
  plan "subtree yang root-nya DocumentFragment → false"
  tidak dapat dites dan tidak dapat terjadi; bila fragment
  ditambahkan nanti, walk yang sama sudah benar
  (fragment bukan Document → `false`).
- **`remove()` belum ada** (hanya `removeChild`); tes lepas
  memakai `removeChild` — gap API detach tetap terbuka,
  bukan M33.
- **`isConnected` hanya di `node_proto`** — elemen dan
  document mewarisinya lewat rantai proto (pola M29);
  tidak ada accessor duplikat di `element_proto` /
  `document_proto`.
- **Tidak ada perubahan perilaku lain**: `enumerable` M31
  tidak berubah (`isConnected` adalah accessor di proto,
  bukan own property — `Object.keys` tidak
  mengembalikannya).

## 5. Real-client results

### Gate 2 — raw CDP baru (`cdp-node-isconnected.mjs`): HIJAU

```
{"ok":true}
```

Exit 0 (log `/tmp/m33-gate2.txt`): `document.isConnected
=== true`; `#target` statis `=== true`; `#late` (ditambah
`setTimeout(300)`, M32) `=== true` sesudah poll; elemen
detached `=== false`; child subtree detached `=== false`.

### Gate 1 — Playwright DOM (`playwright-dom-mo.mjs`): MAJU 2 LANGKAH

```
[playwright-dom-mo] $ + textContent OK
[playwright-dom-mo] $$ count OK
[playwright-dom-mo] waitForSelector OK
[playwright-dom-mo] locator textContent OK
FAIL boundingBox: expected a box, got null
```

Exit 1 (log `/tmp/m33-gate1.txt`). `waitForSelector`
dan `locator textContent` LOLOS — `notconnected` hilang
(M33 DONE per plan §4). Blocker berikutnya adalah
`boundingBox`, yang akarnya DIBUKTIKAN (bukan ditebak)
dengan `DEBUG=pw:protocol` (log
`/tmp/m33-gate1-debug.txt`):

1. `page.$('#target')` → querySelector → objectId `"31"`;
   `DOM.describeNode` (31) → backendNodeId 1;
   `DOM.resolveNode` (backend 1) → objectId `"20"`;
   driver me-release `"31"`, menyimpan `"20"` sebagai
   handle `target`.
2. Langkah `$$`/locator berikutnya memanggil
   `DOM.resolveNode` (backend 1) LAGI → `"20"` LAGI —
   `object_id_for_node` (runtime.rs:913) mengembalikan id
   STABIL per node (wrapper cache keyed by pointer node).
3. Sesudah langkah itu driver me-release `"20"` (id 47,
   membuang handle sementara) — `release_object`
   (runtime.rs:1062) menghapus entri `__obj_20`, id tidak
   lagi resolve.
4. `target.boundingBox()` → `DOM.getBoxModel`
   `{objectId: "20"}` (id 81) → Veyra: `{"error":
   {"code": -32602, "message": "Could not find object
   with given id"}}` → driver `_sendMayFail` → undefined
   → `_getBoundingBox` return `null` → `boundingBox()`
   return `null` → gate FAIL.

Kontrol yang menyingkirkan hipotesis lain (probe raw CDP
`/tmp/m33-probe.txt`, script dihapus sesudahnya):
`DOM.getBoxModel` + `DOM.getContentQuads` untuk `#target`
BERHASIL langsung (border `[0,0,200,0,200,100,0,100]`,
quads `[[0,0,200,0,200,100,0,100]]`) — server DOM domain
tidak rusak; yang rusak adalah **kesegaran objectId**.
Di Chrome tiap `resolveNode` minting id baru, jadi
me-release satu handle tidak pernah membunuh handle lain
ke node yang sama. Veyra melanggar invarian itu.

### Koreksi audit plan §2.3 (driver source, coreBundle.js)

- `Frame.waitForSelector` per poll memanggil
  `injected.elementState(element, "visible")` LANGSUNG —
  TIDAK ada state `"stable"` di jalur ini. `computeBox`
  early-return `visible: true` (prediksi M31) terbukti
  benar di jalur ini. `_checkElementIsStable`
  (rAF + `performance.now()` + `getBoundingClientRect()`)
  hanya dipanggil `checkElementStates`, yang dipakai jalur
  actionability (`_waitAndScrollIntoViewIfNeeded`) — jadi
  `requestAnimationFrame`/`performance`/
  `getBoundingClientRect()` yang masih `undefined`
  (probe: ketiganya `"undefined"`) adalah blocker
  **klik/fill/action**, bukan `waitForSelector`.
- `locator.textContent()` membaca `element.textContent`
  langsung (callback driver terbaca di log protokol);
  `elementText()` + `instanceof HTMLInputElement` bukan
  jalur ini — global `Element`/`HTML*` tetap gap, tapi
  untuk `page.textContent`/`innerText`, bukan locator.

## 6. Baterai penuh (§5 plan) — semua run saya sendiri

Baseline M32 → hasil M33 (tes baru: +8
`node_isconnected_*`):

| Suite | M32 | M33 | Keterangan |
|---|---|---|---|
| Default (`cargo test --offline`) | 644/644, 0 warning | **652/652, exit 0, 0 warning** | log `~/workspace/m33-logs/test-default.txt`; M11 hash 2/2 ok |
| Real-text (`--features real-text`) | 664/664 | **672/672, exit 0** | 2 baris warning = `paint` `raster.rs:241` pre-existing + ringkasan; M11 hash 2/2 ok; log `test-real-text.txt` |
| No-default (`--no-default-features`) | 644/644 | **652/652, exit 0** (run penuh ke-2) | 16 baris warning = fuzz-helper `veyra-cli` pre-existing + ringkasan; M11 hash 2/2 ok; log `test-no-default.txt` (run ke-2; run ke-1 di `test-no-default-flake.txt`, lihat bawah) |
| Paint real-text (`-p veyra-paint --features real-text`) | 40/40 | **40/40** | log `test-paint-real-text.txt` |
| BiDi (`-p veyra-bidi`) | 28/28 | **28/28** | log `test-bidi.txt` |
| DevTools (`-p veyra-devtools`) | 69/69 | **69/69** | log `test-devtools.txt` |
| Stub (`-p veyra-js --no-default-features`) | 9/9 | **9/9** | log `test-stub.txt` |
| `window_events` | 20/20 | **20/20** | log `test-window-events.txt` |
| `node_dispatch` | 12/12 | **12/12** | log `test-node-dispatch.txt` |
| `node_global` | 12/12 | **12/12** | log `test-node-global.txt` |
| Fuzz release (`./target/release/veyra fuzz --iterations 2000 --seed 42`) | 2000/2000, 0 panics | **2000/2000, 0 panics** (slowest 1502 µs #1710) | log `fuzz-release.txt`; release binary di-build ulang dulu (`build-release.txt`, exit 0) |

Flake no-default run ke-1 (BUKAN regresi M33 — tes ada di
`crates/veyra-layout/src/layout.rs`, tidak disentuh M33;
M33 hanya menyentuh `veyra-js/src/bindings.rs` + tes baru
+ script Gate 2):

- Run penuh ke-1: `layout::tests::m12_probe_layouts_stay_out_of_phases`
  FAIL — flake probe-counter yang SUDAH tercatat di
  M28/M30/M31. Cargo berhenti di package yang gagal,
  jadi run ini hanya mencatat 541 passed + 1 failed
  (bukan 652).
- Isolasi 3×: **3/3 lolos**.
- Run penuh ke-2 (mesin sepi): **652/652, exit 0** —
  tes flaky hijau di dalamnya.

## 7. Verifikasi mandiri parent (2026-11-08, run sendiri — bukan angka subagent)

Semua angka di bawah adalah hasil run parent (log `/tmp/m33-v-*.txt`),
bukan angka subagent. Subagent TIDAK menyentuh `~/MEMORY.md`
dan TIDAK mengubah `M33_PLAN.md` (masih DIGAS sampai parent flip
di bawah).

**Baterai (semua exit 0, tanpa flake di run parent):**
- Default: **652/652, 0 failed, 0 warning** (644 + 8 baru).
- Real-text: **672/672, 0 failed**; 2 baris warning =
  pre-existing `veyra-paint` raster.rs:241 + ringkasan.
- No-default: **652/652, 0 failed**; 16 baris warning =
  pre-existing dead-code fuzz-helper `veyra-cli` + ringkasan.
  (Flake `m12_probe_layouts_stay_out_of_phases` yang agent
  kena di run no-default ke-1 TIDAK muncul di run parent —
  run penuh pertama langsung hijau.)
- Paint real-text: **40/40**. BiDi: **28/28**.
- DevTools (`-p veyra-devtools`): **69/69** (5 lib + 64
  integration).
- Stub (`-p veyra-js --no-default-features`): **9/9**.
- `window_events`: **20/20**. `node_dispatch`: **12/12**.
- `node_global`: **12/12**.
- M11 hash byte-identik di ketiga run (6 baris `ok`).
- Fuzz release (`./target/release/veyra fuzz --iterations 2000
  --seed 42`, binary dari tree saat ini): **2000/2000,
  0 panics**, slowest 2.016 µs (#304) — angka agent 1.502 µs
  (#1710) = varians VM.
- Ke-8 tes baru `node_isconnected_*` lolos di default run,
  termasuk `detached_created_element_is_not_connected`,
  `detached_subtree_is_not_connected`, dan
  `append_then_remove_child_is_not_connected` (bukan
  blanket-true — kasus `false` terbukti).

**Kode (dibaca parent):** accessor `"isConnected"` di
`build_node_proto` (bindings.rs:1256–1265) — pola M29
(`define_accessor` + `this_node`); getter walk
`parent_node` sampai `None`, `true` bila mencapai
`NodeKind::Document`. Scope bersih: hanya 1 file source
berubah di jendela M33 (`veyra-js/src/bindings.rs`) +
tes baru + script Gate 2 + dokumen. Catatan agent dicek
parent: `removeChild` memang SUDAH ada (bindings.rs:800 —
M7 yang belum ada adalah `Node.remove()`, API berbeda);
`NodeKind` memang TIDAK punya varian `DocumentFragment`
(node.rs:147 — kasus fragment di plan §2.1 tidak dapat
terjadi). Tidak ada server stray.

**Gate 2 (parent, `cdp-node-isconnected.mjs`): HIJAU, exit 0,
`{"ok":true}`** — byte-identik dengan output agent.

**Gate 1 (parent, `playwright-dom-mo.mjs`): MAJU DUA LANGKAH
— byte-identik dengan laporan agent:**
```
[playwright-dom-mo] $ + textContent OK
[playwright-dom-mo] $$ count OK
[playwright-dom-mo] waitForSelector OK
[playwright-dom-mo] locator textContent OK
FAIL boundingBox: expected a box, got null
```
`notconnected` hilang. M33 DONE per plan §4.

**Blocker berikutnya DIBUKTIKAN parent dengan probe raw CDP
sendiri** (`/tmp/m33-v-probe-objectid2.mjs`, output
`/tmp/m33-v-probe-objectid2.txt`, script dihapus sesudahnya)
— hasilnya sama dengan probe agent:
- `DOM.resolveNode` (backend 8) dua kali → id `"2"` dua
  kali (STABIL per node — dari `wrapper_cache` keyed by
  pointer, `object_id_for_node` runtime.rs:913).
- `Runtime.evaluate` untuk node yang SAMA → objectId `"3"`
  — dua skema id hidup berdampingan (resolveNode pakai id
  wrapper-cache, evaluate pakai id ref baru; angka agent
  5 vs 6 = pola yang sama).
- `DOM.getBoxModel {objectId: "2"}` SEBELUM release → OK
  (width 200).
- `Runtime.releaseObject {objectId: "2"}` → sesudahnya
  `DOM.getBoxModel {objectId: "2"}` → `{"error": {"code":
  -32602, "message": "Could not find object with given id"}}`.
  (`release_object` runtime.rs:1062 menghapus entri
  `__obj_{id}`; wrapper cache `__node_{id}` tidak disentuh.)
- `resolveNode` lagi → `"2"` lagi, `getBoxModel` +
  `getContentQuads` OK (quads `[0,0,200,0,...]`). Domain DOM
  tidak rusak — yang rusak invarian kesegaran id: di Chrome
  tiap `resolveNode` minting id BARU, jadi me-release satu
  handle tidak pernah membunuh handle lain ke node yang sama;
  di Veyra kedua resolve mengembalikan id yang sama, jadi
  release handle sementara driver membunuh handle `target`
  yang masih dipakai `boundingBox()`. **Gap berikutnya yang
  bernama: kesegaran objectId CDP (kandidat M34).**

**DUA KOREKSI parent terhadap audit plan M33 §2.3
(dibuktikan dari source driver, bukan dari klaim agent —
parent membaca sendiri `coreBundle.js`):**

1. **`Frame.waitForSelector` TIDAK PERNAH mengecek
   "stable".** Server `Frame.waitForSelector` (offset
   1361507) per poll memanggil langsung
   `injected.elementState(element, "visible", frameVisible)`
   (`.matches`) via `callOnSelectorHandle` — tanpa
   `checkElementStates`, tanpa "stable". Panggilan
   `checkElementStates(node, ["visible", "stable"])`
   (offset 1178806) hidup di `_waitAndScrollIntoViewIfNeeded`
   — jalur ACTIONABILITY (click/fill/dkk), bukan
   `waitForSelector`. Akibatnya: `requestAnimationFrame`,
   `performance`, dan `getBoundingClientRect` yang masih
   `undefined` BUKAN blocker `waitForSelector` — mereka
   blocker jalur action sesudahnya. Urutan di plan §2.3
   salah; koreksi ini menggantikan urutan itu.
2. **`locator.textContent()` TIDAK lewat `elementText()`.**
   Server (offset 1382788, verbatim): `async textContent(
   progress2, target) { const { result: result2 } = await
   this._waitForFunctionOnSelector(progress2, target,
   (injected, element3) => ({ result: element3.textContent }),
   void 0); return result2; }` — baca properti langsung.
   `elementText()` + `instanceof HTMLInputElement` adalah
   jalur lain (`page.textContent` / `innerText`), bukan
   locator ini. (Juga tercatat: server memakai
   `node.isConnected` di scope check `waitForSelector` —
   `isConnected` M33 memperbaiki dua jalur sekaligus.)

## 8. Gap berikutnya (kandidat M34)

**Kesegaran objectId CDP (M34):** `DOM.resolveNode`
mengembalikan id stabil per node; `Runtime.releaseObject`
membunuh id itu untuk SEMUA handle ke node yang sama.
Chrome minting id baru tiap resolve — Veyra harus
menyamainya (fresh id per `resolveNode`, dan audit apakah
`evaluate`/`callFunctionOn` punya masalah yang sama; di
probe M33, `evaluate` memberi id 6 sementara `resolveNode`
memberi id 5 untuk node yang sama — dua skema id hidup
berdampingan, perlu diaudit). Bukti: log protokol
`/tmp/m33-gate1-debug.txt` + probe `/tmp/m33-probe.txt`.

Sesudah itu, sesuai urutan jalur Gate 1: `#hidden`
`boundingBox` null (langkah 6, belum terjangkau);
`requestAnimationFrame` + `performance` +
`getBoundingClientRect` untuk jalur action (klik/fill);
global `Element`/`HTML*` untuk `page.textContent` /
`innerText`; lalu BiDi `locateNodes`, Input, network
events, `createUserContext`, navigation history.

## 9. Referensi

- Plan: `docs/M33_PLAN.md`.
- Driver: playwright-core 1.65.0 `lib/coreBundle.js` —
  `Frame.waitForSelector` (~1361507), `checkElementStates`
  / `_checkElementIsStable`, `elementState` (~1125737),
  `_getBoundingBox` (~2011650), `elementText`.
- Server: `crates/veyra-js/src/runtime.rs:897`
  (`node_for_object_id`), `:913` (`object_id_for_node`),
  `:1062` (`release_object`); `crates/veyra-devtools/src/server.rs:1880`
  (`DOM.resolveNode`), `:2367` (`Runtime.releaseObject`).
- Tes: `crates/veyra-js/tests/node_isconnected.rs` (8).
- Gate 2: `crates/veyra-devtools/tests/client/cdp-node-isconnected.mjs`.
