# Milestone 27 — DOM domain CDP (`DOM.getDocument`, `describeNode`, `getContentQuads`, `getBoxModel`, …)

Status: SELESAI & terverifikasi mandiri parent 2026-11-08 (DIGAS El 15:22 WIB). Implementasi subagent; verifikasi parent: default 598/598, real-text 618/618, no-default 598/598, paint 40/40, bidi 28/28, devtools 44/44, stub 9/9, fuzz 2000/2000 0 panic, Gate 2 HIJAU, Gate 1 MERAH di gap bernama Node.dispatchEvent (koreksi parent di DOM_EVALUATION.md §7: lemparan pertama adalah document.dispatchEvent, bukan element.dispatchEvent).

**Jawaban pertanyaan El (15:22 WIB, "Ini pake cdp untuk
palwaright?"): IYA — M27 adalah CDP DOM domain untuk Playwright.**
Playwright nyetir Chromium lewat CDP (`connectOverCDP`); selektor
dan operasi elemennya memakai metode DOM.* di bawah. BiDi
`browsingContext.locateNodes` adalah jalur PARALEL untuk
Puppeteer (bukan Playwright) — sengaja DIPISAH jadi M28, bukan
bagian M27, supaya milestone ini tidak kegedean.

## 0. Kenapa milestone ini

Selektor inti (`page.$`, `page.$$`, `waitForSelector`,
`locator.textContent()`) berjalan lewat **InjectedScript +
Runtime** — `Runtime.evaluate` + `Runtime.callFunctionOn`
(server.rs:1695/1786, M21) + `document.querySelector` (M7) +
`MutationObserver` (M23) + `window.addEventListener` (M24).
Bagian itu kemungkinan besar SUDAH jalan (Gate 1 akan
membuktikannya lewat baseline, §5.2). Yang BELUM ADA dan
menghalangi operasi elemen berikutnya adalah **DOM domain**:
`boundingBox()` butuh `DOM.getBoxModel`, `click()` butuh
`DOM.getContentQuads` + `DOM.scrollIntoViewIfNeeded`, adopsi
antar-frame butuh `DOM.describeNode` + `DOM.resolveNode`,
`contentFrame()` butuh `describeNode.frameId`.

## 1. Audit — metode DOM.* mana yang dipakai Playwright

Sumber: `playwright-core 1.65.0`, `lib/coreBundle.js` +
`types/protocol.d.ts`. Daftar lengkap referensi `DOM.*` di
coreBundle: describeNode, disable, enable, getBoxModel,
getContentQuads, getDocument, getFrameOwner, requestNode,
resolveNode, scrollIntoViewIfNeeded, setChildNodes,
setFileInputFiles, setInputFiles. (TIDAK ADA `DOM.querySelector`
— selektor tidak lewat DOM domain.)

| Metode | Pemakai di Playwright | M27? |
|---|---|---|
| `DOM.getDocument` | `_requestNodeViaDOM` (tanpa params → depth default 1) | YA |
| `DOM.requestNode` + event `DOM.setChildNodes` | `_requestNodeViaDOM(objectId)` — "streams the node and its ancestor path through DOM.setChildNodes, but only once DOM.getDocument has let the agent observe the document" | YA |
| `DOM.describeNode({objectId})` | `_getContentFrame` (baca `node.frameId`), `_adoptElementHandle` (baca `node.backendNodeId`), cek frameId documentElement | YA |
| `DOM.resolveNode({backendNodeId, executionContextId})` | `_adoptBackendNodeId` (via `_sendMayFail` — gagal ditoleransi) | YA |
| `DOM.getContentQuads({objectId})` | `_getContentQuads` — clickable point (via `_sendMayFail`) | YA |
| `DOM.getBoxModel({objectId})` | `_getBoundingBox` — baca `result.model.border` (via `_sendMayFail`) | YA |
| `DOM.scrollIntoViewIfNeeded({objectId, rect})` | `_scrollRectIntoViewIfNeeded` (alur click) — menangkap error berisi `"Node does not have a layout object"` → `notvisible`, `"Node is detached from document"` → `notconnected`, error lain dilempar ulang | YA (kecil, jalur resolusi sama) |
| `DOM.enable` / `DOM.disable` | Hanya saat CSS coverage dimulai (`DOM.enable` + `CSS.enable` + `CSS.startRuleUsageTracking`) — BUKAN jalur selektor | YA, accept-only |
| `DOM.getFrameOwner` | Tidak ada call site di jalur selektor (PDF/frame tree) | TIDAK (error) |
| `DOM.setFileInputFiles` / `setInputFiles` | Upload file — fitur terpisah | TIDAK |
| `DOM.getFlattenedDocument`, `setAttributeValue`, dst. | Deprecated / mutasi DOM — terpisah | TIDAK |

**BiDi `browsingContext.locateNodes`**: TIDAK di M27 (M28).
Alasan: melayani Puppeteer, bukan Playwright; permukaannya
sendiri (locator css/xpath/innerText/accessibility,
`startNodes`, `serializationOptions`, serialisasi node BiDi)
adalah satu milestone penuh.

## 2. Bentuk protokol (protocol.d.ts playwright-core 1.65.0)

```ts
interface DOM.Node {
  nodeId: NodeId; parentId?: NodeId; backendNodeId: BackendNodeId;
  nodeType: number; nodeName: string; localName: string; nodeValue: string;
  childNodeCount?: number; children?: Node[];
  attributes?: string[]; // flat [name1, value1, name2, value2]
  // ... + documentURL/baseURL (document), publicId/systemId (doctype),
  // frameId (iframe), contentDocument (iframe), shadowRoots, templateContent
}
getDocumentParameters = { depth?: number; pierce?: boolean; }
// depth: "defaults to 1. Use -1 for the entire subtree or provide an integer larger than 0."
getDocumentReturnValue = { root: Node; }
describeNodeParameters = { nodeId?: NodeId; backendNodeId?: BackendNodeId; objectId?: Runtime.RemoteObjectId; }
resolveNodeParameters = { nodeId?: NodeId; backendNodeId?: BackendNodeId; objectGroup?: string; executionContextId?: Runtime.ExecutionContextId; }
resolveNodeReturnValue = { object: Runtime.RemoteObject; }
getContentQuadsParameters = { nodeId?: NodeId; backendNodeId?: BackendNodeId; objectId?: Runtime.RemoteObjectId; }
getContentQuadsReturnValue = { quads: Quad[]; } // "Quads that describe node layout relative to viewport."
getBoxModelParameters = { nodeId?: NodeId; backendNodeId?: BackendNodeId; objectId?: Runtime.RemoteObjectId; }
getBoxModelReturnValue = { model: BoxModel; } // {content, padding, border, margin: Quad, width, height}
requestNodeParameters = { objectId: Runtime.RemoteObjectId; /* + depth?, pierce? — baca dari d.ts */ }
requestNodeReturnValue = { nodeId: NodeId; }
DOM.setChildNodes (event) = { parentId: NodeId; nodes: Node[]; }
```

## 3. Sumber nilai — semua sudah ada di engine, tinggal dibaca

| Kebutuhan | Sumber (sudah ada) |
|---|---|
| Node DOM + atribut + anak | `veyra-dom` (`NodeRef`, tree document; `document.querySelector` M7) |
| Geometri | `Engine::layout_tree()` → `LayoutTree::find_by_node(node)` (layout/tree.rs:250) → `LayoutNode.box_model` (`content` rect + `padding`/`border`/`margin`; `border_box()` + `margin_box()` di geometry.rs:132/145) |
| objectId → NodeRef | `JsObjectId = u64` (js/runtime.rs:62); resolusi lewat `__veyra_refs` + helper `this_node` (js/bindings.rs:316) — pola yang sama dipakai `call_function_on` (runtime.rs:635) |
| Scroll offset | TIDAK ADA (engine tanpa scrolling) → quads viewport-relative == document-relative (invarian, dokumentasikan) |

**Node registry (kontrak):** registry BARU yang dimiliki `Engine`
(satu tempat — jangan di server, karena DOM hidup di engine
thread). Keyed by `NodeRef` (pointer `Rc`). Tiap node yang
pertama kali diekspos mendapat id monotonik yang tidak pernah
dipakai ulang selama engine hidup. **Penyederhanaan
terdokumentasi: `nodeId == backendNodeId`** (satu counter).
Chrome membedakan keduanya (nodeId per-sesi, backendNodeId
global); tidak ada perilaku Playwright yang bergantung pada
keduanya berbeda (adopsi memakai backendNodeId → resolveNode;
`_requestNodeViaDOM` mengunci by nodeId). Bila kelak ada client
yang butuh pembedaan, pisahkan counter-nya — jangan pura-pura
sudah terpisah.

**Definisi nilai (kontrak):**
- `nodeType`: 9 document, 1 element, 3 text, 10 doctype, 8
  comment (bila ada). `nodeName`: `#document`, tag UPPERCASE
  (`DIV`), `#text`, nama doctype. `localName`: tag lowercase /
  string kosong untuk non-element. `nodeValue`: isi text /
  string kosong. `attributes`: flat array hanya untuk element.
  `childNodeCount`: jumlah anak. `children`: sesuai `depth`.
  `parentId`: nodeId parent (bila sudah ter-assign).
  `documentURL`/`baseURL`: URL dokumen aktif (document node).
  `frameId`/`contentDocument`: TIDAK ADA di Veyra (tanpa
  iframe) — jangan fabrikasi.
- `getDocument(depth)`: default **1** (sesuai spec — root +
  anak langsung); `-1` = seluruh subtree; `N > 0` = N level.
  `pierce`: diterima-diabaikan (tanpa shadow DOM/iframe).
- `requestNode({objectId})`: kembalikan `{nodeId}` + emit
  event `DOM.setChildNodes` untuk tiap ancestor dari root
  sampai parent node yang diminta, masing-masing berisi
  anak-anak langsung ancestor itu (dengan nodeId yang
  sudah ter-assign). Ini yang dibaca `_requestNodeViaDOM`
  (mengumpulkan dari root getDocument + event-event ini).
- `describeNode`: terima SALAH SATU dari `nodeId` /
  `backendNodeId` / `objectId` (prioritas: objectId → nodeId
  → backendNodeId bila lebih dari satu; nol yang diberikan →
  error). Kembalikan `{node}` (tanpa children kecuali
  `depth` diminta — baca param `depth` di d.ts; default
  tanpa children).
- `resolveNode`: terima `nodeId` / `backendNodeId` →
  kembalikan `{object: {type: "object", subtype: "node",
  objectId: "<ref id>", ...}}` — objectId adalah id
  `__veyra_refs` untuk wrapper node itu (buat wrapper bila
  belum ada — pola yang sama dipakai `Runtime.evaluate`
  saat mengembalikan node). `executionContextId` bila
  diberikan dan bukan konteks utama → error (satu konteks
  di Veyra). `objectGroup` diterima-diabaikan.
- `getContentQuads`: terima salah satu dari ketiga id.
  Quad = 8 angka `[x1,y1, x2,y2, x3,y3, x4,y4]` dari rect
  content (sudut searah jarum jam dari kiri atas).
  Elemen block → SATU quad (content box). Elemen inline →
  SATU quad per line fragment (dari `LayoutNode.lines`).
  Tanpa layout box (`display:none`) → error persis
  `"Node does not have a layout object"` (string ini dicek
  Playwright — jangan parafrase). Node lepas dari dokumen →
  error `"Node is detached from document"`.
- `getBoxModel`: `{content, padding, border, margin}` (quad
  dari masing-masing rect BoxModel) + `width`/`height`
  (border-box). Tanpa layout box → error yang sama seperti
  di atas.
- `scrollIntoViewIfNeeded`: node tanpa layout box → error
  `"Node does not have a layout object"`; node lepas →
  `"Node is detached from document"`; SEBALIKNYA → sukses
  `{}` (no-op yang JUJUR: tanpa scroll offset, semua elemen
  sudah in-view; tidak ada yang digeser). `rect` param
  diterima-diabaikan.
- `DOM.enable` / `DOM.disable`: accept-only `{}` (pola M21
  untuk enable domain yang belum ber-event — registry
  selalu tersedia; dokumentasikan).

## 4. Desain implementasi

### 4.1 Registry + metode Engine (`veyra-engine-api`)

- Struct baru, mis. `DomRegistry` (di `veyra-engine-api`,
  dekat `Engine`): `HashMap<*const Node (atau NodeRef key),
  u64>` + counter. Metode: `id_for(node) -> u64`
  (assign bila baru), `node_for_id(id) -> Option<NodeRef>`.
  Simpan `NodeRef` (Rc) di registry supaya node tidak
  dibebaskan selama id-nya hidup (hati-hati: ini menahan
  node — dokumentasikan; registry dibersihkan saat dokumen
  diganti/navigasi baru? Chrome: backendNodeId tetap stabil
  per dokumen; navigasi = dokumen baru = registry baru.
  Definisikan: registry di-reset tiap `navigate` / dokumen
  baru. Subagent: baca jalur `navigate` di engine-api dan
  pasang reset di sana.)
- Metode `Engine` baru (pola M25 `layout_metrics()`):
  `dom_get_document(depth: Option<i32>) -> DomNode`,
  `dom_request_node(object_id: JsObjectId) -> (u64, Vec<DomChildNodesEvent>)`
  (atau: kembalikan nodeId + daftar ancestor untuk di-emit
  server sebagai event), `dom_describe_node(...)`,
  `dom_resolve_node(...) -> JsObjectId`,
  `dom_get_content_quads(...) -> Vec<Quad>`,
  `dom_get_box_model(...) -> DomBoxModel`,
  `dom_scroll_into_view(...) -> Result<(), String>`
  (error string PERSIS seperti §3).
  Serialisasi `DOM.Node` → `serde_json::Value` boleh di
  engine-api (struct serde) atau di server — SATU tempat,
  jangan dua.
- **Jangan sentuh `veyra-dom`, `veyra-layout`, `veyra-css`.**
  Ini pembacaan + registry, bukan perubahan layout/DOM.

### 4.2 Actor + command (pola M21/M25)

- Satu `EngineCommand` per metode (atau satu command
  `Dom { op, reply }` bila pola itu lebih rapi — pilih
  yang konsisten dengan file; jangan ciptakan pola ketiga
  tanpa alasan) + metode `EngineActor::dom_*`.
- `requestNode` butuh MENGIRIM EVENT (`DOM.setChildNodes`)
  dari handler actor/server — ikuti pola event yang sudah
  ada di server.rs (event `Runtime.consoleAPICalled` /
  `Page.frameNavigated`); event harus sampai ke sesi yang
  meminta (dan hanya sesi itu bila memungkinkan).

### 4.3 Server CDP (`server.rs`, domain DOM baru)

- Arm baru: `"DOM.enable"`, `"DOM.disable"`,
  `"DOM.getDocument"`, `"DOM.requestNode"`,
  `"DOM.describeNode"`, `"DOM.resolveNode"`,
  `"DOM.getContentQuads"`, `"DOM.getBoxModel"`,
  `"DOM.scrollIntoViewIfNeeded"`.
- Metode lain (`getFrameOwner`, `setFileInputFiles`,
  `setInputFiles`, `getFlattenedDocument`, mutasi DOM)
  → error `unknown method` (pola M21/M22) — JANGAN
  kembalikan sukses palsu.
- Error `INVALID_PARAMS` untuk: id tidak dikenal
  (nodeId/backendNodeId/objectId yang tidak ada di
  registry), nol id diberikan, depth bukan integer.
  Pesan error geometri HARUS persis seperti §3
  (`"Node does not have a layout object"`,
  `"Node is detached from document"`).

### 4.4 Yang TIDAK dilakukan

- Tidak ada BiDi `locateNodes` (M28).
- Tidak ada `DOM.getFrameOwner`, upload file, mutasi DOM
  (`setAttributeValue`, `removeNode`, …), `DOMSnapshot`.
- Tidak ada scrolling (scrollIntoViewIfNeeded = no-op
  sukses, §3).
- Tidak ada iframe/frameId (describeNode tanpa frameId).
- Tidak ada perubahan pada Runtime/Page/BiDi.

## 5. Tes

### 5.1 Baseline (WAJIB, sebelum implementasi)

Jalankan Gate 1 (§5.2) terhadap tree TANPA M27. Catat bagian
mana yang sudah hijau (diharapkan: `page.$`, `$$`,
`waitForSelector`, `textContent` — lewat Runtime) dan mana
yang merah (diharapkan: `boundingBox()` — butuh getBoxModel).
Baseline ini adalah bukti bahwa DOM domain-lah yang membuka
kunci `boundingBox`, bukan Runtime.

### 5.2 Tes Rust (baru, `crates/veyra-devtools/tests/integration.rs` — pola M25/M26)

Fixture: halaman lokal dengan struktur diketahui
(`#app` > `header#hdr` + `ul#list > li*3` + `div#target`
200×100 di posisi diketahui + `div#hidden display:none` +
`span.inline` multi-baris bila memungkinkan). Decode /
assert via CDP mentah (pola M25/M26) + `image` bila perlu.

1. **getDocument default (depth 1):** root nodeType 9,
   `childNodeCount` benar, children = 1 level (html),
   tanpa cucu.
2. **getDocument depth -1:** seluruh subtree; `#target`
   ditemukan di tree; `attributes` flat benar
   (`["id","target","class","..."]`); text node
   `nodeValue` benar.
3. **getDocument depth 2:** tepat 2 level.
4. **requestNode:** dari objectId hasil `Runtime.evaluate`
   (`document.getElementById('target')`) → nodeId +
   event `DOM.setChildNodes` diterima untuk ancestor path
   (assert minimal satu event + nodeId konsisten dengan
   getDocument).
5. **describeNode (ketiga id):** by objectId, by nodeId,
   by backendNodeId → `backendNodeId` sama; tanpa
   `frameId`; id tak dikenal → error.
6. **resolveNode:** backendNodeId → objectId → 
   `Runtime.callFunctionOn` di object itu mengembalikan
   `tagName` yang benar (round-trip).
7. **getContentQuads:** `#target` → SATU quad, angka
   cocok dengan geometri fixture yang dihitung tangan
   (viewport 800×600, posisi absolut diketahui).
   `#hidden` → error `"Node does not have a layout object"`.
8. **getBoxModel:** `#target` → `model.border` cocok
   dengan quad yang sama; `width`/`height` == border-box
   (200/100); `content`/`padding`/`margin` konsisten
   dengan style fixture (padding/border diketahui).
9. **scrollIntoViewIfNeeded:** `#target` → sukses `{}`;
   `#hidden` → error layout-object; node lepas
   (`document.createElement` tanpa append) → error
   detached.
10. **DOM.enable/disable:** sukses `{}`.
11. **Metode di luar scope** (`DOM.getFrameOwner`,
    `DOM.setFileInputFiles`) → error unknown method.

### 5.3 Gate 1 (PRIMER)

Script baru `crates/veyra-devtools/tests/client/playwright-dom-mo.mjs`
(pola `playwright-screenshot-mo.mjs`):

- `chromium.connectOverCDP` → `newPage` → goto fixture lokal
  (elemen: `#target` 200×100 teks diketahui, `ul li` ×3,
  `#late` ditambahkan script sesudah 300ms, `#hidden`
  display:none).
- `page.$('#target')` → `textContent()` == teks yang
  diharapkan.
- `page.$$('li')` → panjang 3.
- `waitForSelector('#late')` → timeout 5s → ketemu.
- `locator('#target').textContent()` == teks yang diharapkan.
- `elementHandle.boundingBox()` → `{x, y, width: 200,
  height: 100}` (posisi sesuai fixture; toleransi ±1px).
- `page.$('#hidden')` → `boundingBox()` → `null`.
- Exit 0, output `{"ok":true, ...}`.

**Ekspektasi M27: HIJAU.** (Bagian $/$$/waitForSelector
kemungkinan sudah hijau di baseline — yang DIBUKA M27
adalah `boundingBox()`.)
Bila Gate 1 MASIH MERAH di method yang bernama jelas →
itu gap berikutnya, M27 tetap DONE (DOM domain dibuktikan
tes Rust + Gate 2); JANGAN kejar gap itu di M27.

### 5.4 Gate 2 (smoke CDP mentah)

Script Node baru `crates/veyra-devtools/tests/client/cdp-dom.mjs`
(pola `cdp-layout-metrics.mjs` M25):

- Spawn `veyra devtools --port 0`, WS, `Page.enable`,
  `Page.navigate` ke fixture, tunggu load.
- `DOM.getDocument` depth -1 → root nodeType 9, `#target`
  ada di tree.
- `Runtime.evaluate` `document.getElementById('target')`
  → objectId → `DOM.describeNode` → backendNodeId ada.
- `DOM.resolveNode` → objectId kembali.
- `DOM.getContentQuads` → quad cocok geometri fixture.
- `DOM.getBoxModel` → width 200, height 100.
- Exit 0, output `{"ok":true, ...}`.

### 5.5 Gate 3 — tidak ada

Query read-only di atas layout yang sudah dihitung; registry
adalah HashMap insert. Tidak ada hot path baru. Alasan
dicatat, bukan diukur.

## 6. Baterai penuh (§7 baseline — harus hijau semua)

- `cargo test --offline` (default): 583 + baru, 0 warning.
- `cargo test --offline --features real-text`: 603 + baru.
- `cargo test --offline --no-default-features`: 583 + baru.
- `cargo test --offline --features real-text -p veyra-paint`: 40/40.
- `cargo test --offline -p veyra-bidi`: 28/28.
- `cargo test --offline -p veyra-devtools`: 29 + baru.
- `cargo test --offline -p veyra-js --no-default-features`: 9/9
  (cek stub yang BENAR — lihat temuan M23).
- M11 hash byte-identik (`m11_style_hashes_unchanged`,
  `m11_geometry_hashes_unchanged` — bila hash bergerak, perubahan
  SALAH, revert).
- Layout-fuzz release 2000 iterasi, 0 panic.
- Warning baru di file yang disentuh = 0 (warning pre-existing
  BOLEH tetap — catat, jangan klaim sebagai milikmu).

## 7. Dokumen

- Baru: `docs/DOM_EVALUATION.md` — §1 ringkasan, §2 desain +
  registry + definisi nilai, §3 hasil Gate 1/2 + baseline,
  §4 deviasi + batasan (nodeId == backendNodeId, tanpa iframe,
  tanpa scrolling, BiDi M28), §5–§6 seperti pola M26,
  **§7 Verifikasi mandiri parent — DIKOSONGKAN untuk parent**.
- Update: `DEVTOOLS_EVALUATION.md` §3.9 (DOM domain) + §4,
  `COMPATIBILITY.md` (baris DOM + Playwright selector/
  boundingBox), `ARCHITECTURE.md` §3.31, `ROADMAP.md`
  (M27 DONE), `ENGINE_DECISIONS.md` §36.
- `M27_PLAN.md` ini → DONE (status line di atas diperbarui
  setelah verifikasi parent, bukan oleh subagent).
- **JANGAN sentuh `~/MEMORY.md`.** Itu urusan parent.
- Jangan ubah ekspektasi tes lama tanpa komentar yang
  menjelaskan alasannya (pola M23).

## 8. Catatan untuk subagent

- Baca `types/protocol.d.ts` bagian `DOM.*` LANGSUNG
  (bukan dari ingatan): bentuk `Node`, param
  `requestNode`/`describeNode`/`getBoxModel`/
  `scrollIntoViewIfNeeded`, dan field `BoxModel`.
- Baca `docs/DEVTOOLS_EVALUATION.md` §3.7–§3.8 + server.rs
  pola dispatch + event SEBELUM menyentuh server.rs.
- Baca `crates/veyra-js/src/bindings.rs` (`this_node`,
  `wrap_node`, `__veyra_refs`) + `runtime.rs:635`
  (`call_function_on`) untuk jalur objectId → NodeRef.
- Baca `crates/veyra-layout/src/tree.rs` (`find_by_node`,
  `LayoutNode.lines`) + `geometry.rs` (`BoxModel`,
  `border_box`, `margin_box`) untuk geometri.
- Cari di mana `Engine::navigate` mengganti dokumen —
  di situlah registry di-reset (bila desainmu begitu).
- Jalankan Gate 1 SEBELUM implementasi (baseline §5.1)
  dan simpan outputnya.
- Log lengkap (stdout+stderr) tiap command verifikasi ke
  `~/workspace/m27-logs/` (buat direktorinya bila belum ada).
