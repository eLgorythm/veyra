# CDP DOM domain (M27)

## 1. Ringkasan

M27 mengimplementasi domain CDP **DOM** untuk Playwright:
`DOM.enable`/`disable`, `DOM.getDocument`,
`DOM.requestNode` (+ event `DOM.setChildNodes`),
`DOM.describeNode`, `DOM.resolveNode`,
`DOM.getContentQuads`, `DOM.getBoxModel`,
`DOM.scrollIntoViewIfNeeded`. Registry node baru dimiliki
`Engine` (keyed by `NodeRef`, counter monotonik,
`nodeId == backendNodeId` — penyederhanaan terdokumentasi),
direset tiap navigasi/dokumen baru. Semua geometri berasal
dari layout tree yang sudah dihitung (`BoxModel` + inline
fragments) — tidak ada angka yang ditebak.

Gate 1 (`playwright-dom-mo.mjs`) **MASIH MERAH**, tetapi di
gap berikutnya yang bernama jelas: `Element.dispatchEvent`
(node `dispatchEvent` tidak ada — M24 hanya mengimplementasi
`window.dispatchEvent`). Playwright memanggil
`_markAsTargetElement` sebelum SETIAP aksi pada ElementHandle
(`textContent`, `$$`, `waitForSelector`, …), dan itu
memanggil `element.dispatchEvent(markEvent)` — jadi satu API
yang hilang ini memblokir seluruh gate. Per aturan plan
§5.3, M27 tetap DONE: domain DOM-nya sendiri dibuktikan
oleh 15 tes Rust + Gate 2 (HIJAU). `dispatchEvent` node
adalah gap berikutnya (kandidat M28), BUKAN bagian M27.

Gate 2 (`cdp-dom.mjs`) **HIJAU**, exit 0:
`{"ok":true,"targetBackendNodeId":8,"contentQuad":[35,35,235,35,235,135,35,135],"boxWidth":230,"boxHeight":130}`.

## 2. Desain

### 2.1 Jalur kode

- **Engine (`crates/veyra-engine-api/src/dom.rs`, baru)**:
  `DomRegistry` (`HashMap` ptr→id + id→`NodeRef`, counter
  dari 1, `clear()`), dimiliki `Engine` sebagai field
  `dom_registry` — di-reset di `navigate` (skema lokal) dan
  di `load_html` (menutupi `navigate_network`). Metode
  `Engine::dom_*` mengikuti pola M25 `layout_metrics()`:
  `dom_get_document(depth)`, `dom_request_node(object_id)`
  (nodeId + payload event ancestor path),
  `dom_describe_node(...)`, `dom_resolve_node(...) ->
  JsObjectId`, `dom_get_content_quads(...) -> Vec<[f64; 8]>`,
  `dom_get_box_model(...) -> Value`,
  `dom_scroll_into_view(...) -> Result<(), String>`.
  Serialisasi `DOM.Node` hanya di satu tempat (`node_json`):
  `nodeType` 9/1/3/10/8, `nodeName` (`#document`, tag
  UPPERCASE, `#text`, nama doctype), `localName` lowercase,
  `nodeValue` (teks), `attributes` flat `[name, value, ...]`
  (elemen saja), `childNodeCount`, `children` per depth,
  `parentId`, `documentURL`/`baseURL` (node dokumen),
  `publicId`/`systemId` (doctype). `frameId` /
  `contentDocument` ABSEN — tidak ada iframe, tidak pernah
  difabrikasi.
- **Actor (`veyra-devtools` actor.rs)**: satu `EngineCommand`
  per metode (`DomGetDocument`, `DomRequestNode`,
  `DomDescribeNode`, `DomResolveNode`, `DomGetContentQuads`,
  `DomGetBoxModel`, `DomScrollIntoView`) + tiga perintah
  prasyarat Runtime (`ObjectSubtype`, `GetProperties`,
  `ReleaseObject`) + facade `EngineActor::dom_*`. Setiap
  handler switch ke target dulu, seperti `LayoutMetrics`.
- **Server (`server.rs`)**: arm-arm DOM + `Runtime.getProperties`
  + `Runtime.releaseObject`; `DOM.requestNode` mengemisikan
  `DOM.setChildNodes` lewat extras vec (sesudah respons);
  arm `Runtime.evaluate` / `Runtime.callFunctionOn`
  menanyakan `ObjectSubtype` bila hasilnya
  `JsValue::Object` (satu round-trip in-process per hasil
  objek; primitif tidak tersentuh). Metode di luar scope
  (`getFrameOwner`, `setFileInputFiles`, mutasi DOM,
  `DOMSnapshot`, …) TIDAK di-arm — jatuh ke error
  `unknown method` (-32601), tidak pernah sukses palsu.
- **BiDi tidak disentuh.** `locateNodes` BiDi adalah M28
  (jalur Puppeteer), bukan M27.
- **`veyra-dom` / `veyra-layout` / `veyra-css` tidak disentuh.**
  Semua geometri dibaca dari API publik yang sudah ada
  (`LayoutTree`, `BoxModel`, `LayoutNode.lines`).

### 2.2 Prasyarat Runtime yang ditemukan baseline Gate 1 (§5.1)

Baseline Gate 1 (sebelum implementasi M27) menemukan DUA
hal di luar plan yang ternyata prasyarat mutlak — keduanya
diimplementasi di dalam M27 dan didokumentasikan di sini
secara eksplisit, bukan disembunyikan sebagai bagian DOM:

**A. Stack overflow engine thread (crash, bukan sekadar merah).**
Baseline pertama crash server: `thread '<unknown>' has
overflowed its stack / fatal runtime error: stack overflow,
aborting`. Biseksi membuktikan pemicunya: Playwright mengirim
argumen `{"value": {...}}` bersarang ~15 level (objek params
serialisasi) ke `Runtime.callFunctionOn`; server
mengubahnya menjadi `CallArgument::Json` dan engine
mengevaluasinya sebagai literal JS — parser/kompilator Boa
0.22 rekursif menghabiskan ~400–470 KB stack native PER
LEVEL. Thread engine (default Rust 2 MiB) crash di
kedalaman 5; thread utama CLI (8 MiB) crash di kedalaman 20.
Perbaikan: thread engine kini dibuat dengan
`thread::Builder::new().stack_size(64 * 1024 * 1024)` di
`EngineActor::start` (actor.rs) — 64 MiB virtual, commit
on-demand, satu thread per server. Terverifikasi: kedalaman
5, 12, 50, **100** dievaluasi dengan baik; replay persis
panggilan Playwright id 34 yang crash kini sukses. Tes
regresi: `dom_stack_regression_deep_literal` (integration.rs).
**Batas yang tersisa (dicatat, bukan disembunyikan):** CLI
(`veyra js`) masih menjalankan engine di thread utama 8
MiB, jadi literal bersarang dalam di skrip inline halaman
tetap terbatas di CLI (~17 level) — hanya jalur CLI, bukan
server.

**B. Tiga prasyarat Runtime (tanpa ini `page.$` tidak bisa
mengembalikan ElementHandle).** MITM antara Playwright dan
Veyra menunjukkan: `page.$('#target')` MENGEMBALIKAN handle
(objectId 30), tetapi Playwright me-`releaseObject`-nya
karena `createHandle` tidak mengenalinya sebagai elemen —
`js_value_to_remote_object` mengirim `{"type":"object",
"description":"Object","objectId":...}` TANPA subtype, dan
Playwright hanya membangun `ElementHandle` bila
`remoteObject.subtype === "node"`. `page.$$('li')` gagal
dengan `Protocol error (Runtime.getProperties): Method not
found`. Maka diimplementasi (semua di `veyra-js` +
`engine-api` + actor + server, BiDi tidak tersentuh):
1. **`subtype: "node"`** pada RemoteObject hasil node —
   `BoaRuntime::is_node_object` (resolve `__veyra_refs` +
   downcast `NodeData`), `Engine::object_is_node`,
   `EngineCommand::ObjectSubtype`, ditanyakan server di arm
   `Runtime.evaluate`/`Runtime.callFunctionOn` bila hasil
   adalah objek. `getProperties` membawa `is_node` inline
   per properti (tanpa round-trip per elemen).
2. **`Runtime.getProperties`** — `BoaRuntime::
   object_properties(id, own_only)` via
   `JsObject::own_property_keys` + `obj.get(key)`; String/
   Index keys, Symbol dilewati; getter yang throw
   menggagalkan seluruh panggilan; `own_only=false`
   menelusuri rantai prototipe via `__proto__` (cap 32 link,
   properti sendiri menang bila nama bentrok).
   Enumerability/writable/configurable TIDAK dilaporkan:
   Boa 0.22 tidak punya query deskriptor, dan memfabrikasi
   nilainya adalah kebohongan.
3. **`Runtime.releaseObject`** — `BoaRuntime::release_object`
   memanggil `delete_from_refs("__obj_{id}")` yang sudah ada;
   wrapper cache (`__node_`) tidak disentuh; id tak dikenal
   = sukses no-op.
   Plus dua metode pendukung resolve: `node_for_object_id`
   (`resolve_object` + downcast `NodeData`) dan
   `object_id_for_node` (`wrap_node` + simpan JUGA di bawah
   `__obj_{id}` — karena `wrap_node` hanya menyimpan di
   bawah `__node_{id}` sedangkan `resolve_object` hanya
   mencari prefix `__obj_`). Kelima metode baru punya versi
   stub (`#[cfg(not(feature = "js"))]`) mengikuti pelajaran
   M23: metode inherent saja, tanpa metode trait baru, jadi
   tidak ada risiko rekursi trait-impl.

### 2.3 Semantik (kontrak, plan §3)

1. **`nodeId == backendNodeId`** (satu counter). Chrome
   memisahkannya; tidak ada perilaku Playwright yang
   bergantung pada keduanya berbeda. Bila suatu klien
   membutuhkannya, pisahkan counter nanti.
2. **`getDocument(depth)`**: default 1 (root + anak langsung);
   -1 = seluruh subtree; N > 0 = N level; `pierce`
   diterima-diabaikan (tidak ada shadow DOM/iframe).
3. **`requestNode({objectId})`** → `{nodeId}` + satu event
   `DOM.setChildNodes` per ancestor (root → … → parent),
   masing-masing berisi anak langsung ancestor itu (id sudah
   ditetapkan). Event dikirim sesudah respons (extras vec).
4. **`describeNode`**: SATU dari `nodeId`/`backendNodeId`/
   `objectId` (prioritas objectId → nodeId →
   backendNodeId; nol id → error; id tak dikenal → error
   `"no node with id {id}"`). Mengembalikan `{node}` TANPA
   children kecuali `depth` diminta (plan §3 — default
   Chrome adalah 1, di sini mengikuti plan).
5. **`resolveNode`**: `nodeId`/`backendNodeId` → `{object:
   {type: "object", subtype: "node", objectId: "<id ref>"}}`
   — objectId adalah id `__veyra_refs` wrapper node itu
   (dibuat bila belum ada — pola yang sama dengan
   `Runtime.evaluate` yang mengembalikan node);
   `executionContextId` yang bukan konteks utama → error;
   `objectGroup` diterima-diabaikan.
6. **`getContentQuads`**: satu dari tiga id. Quad = 8 angka
   `[x1,y1,x2,y2,x3,y3,x4,y4]` searah jarum jam dari kiri
   atas, dari content rect, relatif terhadap viewport (==
   dokumen — tanpa scrolling). Elemen blok → SATU quad.
   Elemen inline murni (`display: Inline`) → SATU quad per
   fragmen baris (dari `LayoutNode.lines` — SATU quad per
   kata-atom, bukan per baris: 60 kata "word" → 60 quad).
   Elemen tanpa layout box (`display:none`) → `"Node does
   not have a layout object"`; node lepas → `"Node is
   detached from document"` (cek lepas DULU — jalan naik
   rantai `parent` Weak ke root dokumen — sebelum lookup
   layout, supaya node lepas melaporkan "detached" bukan
   "no layout object").
7. **`getBoxModel`**: `{content, padding, border, margin}`
   quad + `width`/`height` (border-box). Inline murni:
   rect fragmen PERTAMA menggantikan border box dan
   padding/border/margin runtuh ke rect itu (aproksimasi
   terdokumentasi — fragmen Veyra tidak membawa
   padding/border per-fragmen). Atomic inline
   (`inline-block`/`inline-flex`/`inline-grid`) memakai own
   box seperti blok.
8. **`scrollIntoViewIfNeeded`**: no-op yang JUJUR — Veyra
   tidak punya scrolling, jadi semuanya sudah dalam view:
   sukses `{}` bila node punya layout box; error yang sama
   persis seperti quads bila tidak. Param `rect`
   diterima-diabaikan.
9. **Diskriminator inline vs blok**: own box elemen inline
   adalah UNION fragmen-fragmennya (lihat `frag_insert` di
   veyra-layout) — jadi `find_own_box` mengembalikan
   `(BoxModel, Display)` dan cabang inline dipilih dari
   `display == Display::Inline` + fragmen non-kosong, BUKAN
   dari "ada fragmen" (div blok dengan teks juga punya
   fragmen — fragmen kata-katanya sendiri — dan harus
   mendapat SATU quad content box).

## 3. Tes Rust (15 baru, `crates/veyra-devtools/tests/integration.rs`)

Fixture (`dom_fixture_html`): `#target` anak pertama `#app`
(width 200, height 100, padding 10, border 5, margin 20) →
margin (0,20,270,150 — lihat §4 butir 3), border
(20,20,230,130), padding (25,25,220,120), content
(35,35,200,100); `header#hdr`, `ul#list > li` ×3,
`div#hidden` display:none, `<p>Some <span class="inline">`
60× "word " `</span> tail.</p>`.

1. `dom_get_document_default_depth` — depth default 1: root
   nodeType 9, childNodeCount 2 (doctype + html — doctype
   adalah anak dokumen yang nyata), html tanpa grandchildren,
   tanpa `frameId`, `documentURL` = URL fixture.
2. `dom_get_document_depth_minus_one` — depth -1: seluruh
   subtree; `#target` ditemukan dengan attributes flat
   (`["id","target","style","width:200px;…"]` — teks sumber
   literal); text node "Target text" nodeType 3;
   `#hidden` tetap ada di tree DOM.
3. `dom_get_document_depth_two` — tepat 2 level (head/body
   ada, anak body tidak).
4. `dom_request_node_set_child_nodes` — nodeId sama dengan
   yang ditetapkan `getDocument`; 4 event `setChildNodes`
   sepanjang jalur ancestor (dokumen → html → body → #app),
   nama node pertama per event `["html", "HEAD", "DIV",
   "DIV"]` ("html" kecil = doctype); `#target` ada di antara
   anak #app dengan nodeId yang sama dengan respons.
5. `dom_describe_node_all_three_ids` — ketiga id mengembalikan
   `backendNodeId` yang sama; tanpa `frameId`; tanpa children
   bila depth tidak diminta; id tak dikenal → `"no node with
   id 99999"`; nol id → error.
6. `dom_resolve_node_round_trip` — backendNodeId →
   objectId → `Runtime.callFunctionOn` `this.tagName` →
   `"DIV"` (handle-nya benar-benar node itu).
7. `dom_get_content_quads_target_hidden_and_inline` —
   `#target` SATU quad `[35,35,235,35,235,135,35,135]`;
   `#hidden` → `"Node does not have a layout object"`; span
   inline → **60 quad** (satu per kata), per-baris
   [19, 20, 20, 1], semua setinggi 19.2px dan selebar 32px,
   fragmen pertama x=40 (sesudah "Some " = 5 × 8px),
   fragmen terakhir (baris 3) x=0.
8. `dom_get_box_model_target` — width/height 230/130;
   content/padding/border sesuai hitungan tangan; margin
   `[0,20,270,20,270,170,0,170]` (lihat §4 butir 3).
9. `dom_scroll_into_view` — `#target` sukses `{}`;
   `#hidden` → layout-object error; node lepas
   (`document.createElement` tanpa append) → detached error
   — untuk `scrollIntoViewIfNeeded` DAN `getContentQuads`
   (cek lepas berjalan sebelum lookup layout).
10. `dom_enable_disable` — `{}` / `{}`.
11. `dom_out_of_scope_methods_unknown` — `DOM.getFrameOwner`,
    `DOM.setFileInputFiles`, `DOM.setAttributeValue`,
    `DOM.getFlattenedDocument` → -32601.
12. `runtime_subtype_node_on_evaluate` — hasil node membawa
    `subtype: "node"` (termasuk node lepas); primitif `1+1`
    tanpa subtype.
13. `runtime_get_properties_array` — `querySelectorAll('li')`
    → properti `0`/`1`/`2` masing-masing subtype node,
    `length` = 3; id basi → error.
14. `runtime_release_object` — sesudah release, `getProperties`
    pada id itu error; release id tak dikenal = sukses no-op.
15. `dom_stack_regression_deep_literal` — literal objek
    kedalaman 100 dievaluasi; `callFunctionOn` dengan argumen
    bersarang kedalaman 100 (bentuk persis panggilan
    Playwright id 34 yang crash di baseline) mengembalikan 1.

## 4. Deviasi + batas (dicatat, bukan disembunyikan)

1. **`nodeId == backendNodeId`** — penyederhanaan
   terdokumentasi (§2.3 butir 1).
2. **Tanpa iframe** — `frameId`/`contentDocument` absen;
   `DOM.getFrameOwner` → unknown method.
3. **Margin quad memakai margin pasca-collapse.** Layout
   Veyra mentransfer margin atas anak pertama yang collapse
   ke parent (`set_style_length(..., MarginTop, 0.0)` di
   `veyra-layout/src/layout.rs:563`) — jadi
   `BoxModel.margin.top` `#target` yang tersimpan adalah 0
   dan 20px-nya hidup di margin html/body/#app (margin.top
   tersimpan mereka = 20). Quad margin `#target` adalah
   (0,20,270,150), bukan (0,0,270,170) seperti Chrome
   (Chrome memakai margin elemen sendiri pra-collapse).
   Border/content/padding tidak terpengaruh, dan
   `boundingBox()` Playwright memakai border box — jadi
   deviasi ini tidak memblokir gate. Memperbaikinya butuh
   rekonstruksi margin sendiri dari computed style — di luar
   M27.
4. **Box model inline murni = aproksimasi fragmen pertama**
   (§2.3 butir 7).
5. **`describeNode` tanpa depth = tanpa children** (plan §3;
   default Chrome adalah 1).
6. **`scrollIntoViewIfNeeded` = no-op jujur** — tanpa
   scrolling, tanpa offset.
7. **`getProperties` tanpa enumerability** — Boa 0.22 tidak
   punya query deskriptor (§2.2B butir 2).
8. **Node lepas vs tanpa layout box**: urutan cek —
   detached dulu, baru layout (§2.3 butir 6).
9. **Doctype adalah anak dokumen** — `getDocument` dan
   `setChildNodes` menyertakannya (nodeType 10, nodeName
   "html" kecil). Chrome juga demikian.
10. **CLI `veyra js` tetap terbatas ~17 level** literal
    bersarang (thread utama 8 MiB) — hanya CLI, bukan
    server (§2.2A).

## 5. Real-client results

### Gate 1 — Playwright DOM (`playwright-dom-mo.mjs`): MERAH di gap bernama

```
FAIL flow: elementHandle.textContent: TypeError: not a callable function (<devtools>:1:52)
    at <main> (<devtools>:8208:32)
```

Jalur: `page.$('#target')` kini MENGEMBALIKAN handle (di
baseline pasca-stack-fix ia mengembalikan null — itu yang
diperbaiki M27 via `subtype: "node"`). Langkah berikutnya,
`target.textContent()`, memanggil `_markAsTargetElement`
lebih dulu → `injected.markTargetElements(new Set([node]))`
→ `element.dispatchEvent(markEvent)` (injected script baris
8208) → TypeError karena `Element.dispatchEvent` adalah
`undefined`. Dikonfirmasi langsung via raw CDP
(`probe-dispatch.mjs`): `typeof
document.getElementById('t').dispatchEvent` = `"undefined"`,
`typeof window.dispatchEvent` = `"function"` (M24),
`typeof document.dispatchEvent` = `"undefined"`,
`typeof element.addEventListener` = `"function"` (M7).
`$$`, `waitForSelector`, `locator`, dan `boundingBox` belum
terjangkau (skrip abort di `textContent`) — semuanya juga
melewati `_markAsTargetElement`, jadi SATU API yang hilang
ini memblokir seluruh gate. Gap berikutnya yang bernama
jelas: **`Node.dispatchEvent`** (kandidat M28). Per plan
§5.3, M27 tidak mengejarnya.

### Gate 2 — raw CDP (`cdp-dom.mjs`): HIJAU

```
{"ok":true,"targetBackendNodeId":8,"contentQuad":[35,35,235,35,235,135,35,135],"boxWidth":230,"boxHeight":130}
```

`DOM.getDocument` depth -1 → root nodeType 9, `#target`
ditemukan; `Runtime.evaluate` → objectId dengan subtype
node; `DOM.describeNode` → backendNodeId sama;
`DOM.resolveNode` → objectId kembali → `callFunctionOn`
`this.tagName` → `"DIV"`; `DOM.getContentQuads` → content
quad (35,35,200,100); `DOM.getBoxModel` → 230×130;
`#hidden` → `"Node does not have a layout object"`.

### Gate 3

Tidak ada (alasan dicatat): query read-only di atas layout
yang sudah dihitung; registry adalah insert HashMap; tidak
ada hot path baru — sama seperti M25/M26.

## 6. Baterai penuh (§6 plan) — semua run saya sendiri

- **Default** (`cargo test --offline`, log
  `~/workspace/m27-logs/test-default-full.txt`): **598/598,
  0 failed, 0 warning**, exit 0, 58 suite. M11 hash
  `m11_geometry_hashes_unchanged` + `m11_style_hashes_unchanged`
  byte-identik. (Satu run pertama terpotong di tengah suite
  terakhir (`veyra-layout` lib, 33/34 suite, 379 tes) karena
  proses background-nya mati sebelum selesai — bukan
  kegagalan tes; run ulang penuh di foreground: 598/598.)
  Perjalanan itu juga menemukan satu warning BARU di kode
  saya (`let mut server` di `dom_page()` yang tidak pernah
  dimutasi) — diperbaiki (hapus `mut`), run penuh sesudah
  perbaikan: 0 warning.
- **Real-text** (`cargo test --offline --features real-text`,
  log `test-real-text.txt`): **618/618, 0 failed**, exit 0,
  58 suite; M11 hash byte-identik. Satu warning
  PRE-EXISTING: `veyra-paint` tests/raster.rs:241
  (`unused_mut`) — sudah ada sebelum M27, bukan regresi.
- **No-default** (`cargo test --offline --no-default-features`,
  log `test-no-default.txt`): **598/598, 0 failed**, exit 0;
  M11 hash byte-identik. 15 warning PRE-EXISTING:
  dead-code fuzz-helper `veyra-cli` (file bertanggal
  2026-11-07) — bukan regresi. (Catatan M23 tetap berlaku:
  run workspace no-default TIDAK menguji stub build karena
  feature unification — cek stub yang benar di bawah.)
- **Paint real-text** (`cargo test -p veyra-paint --features
  real-text`, log `test-paint-real-text.txt`): **40/40**
  (9 lib + 17 + 14 raster), 0 failed.
- **BiDi 28/28** (13 lib + 15 integration) — di dalam run
  default dan real-text.
- **DevTools integration 44/44** (29 lama + 15 baru M27) —
  di dalam run default dan real-text.
- **Stub** (`cargo test -p veyra-js --no-default-features`,
  log `test-stub.txt`): **9/9** (7 lib + 2
  `stub_runtime_errors`); warning yang muncul semuanya
  pre-existing (import `RefCell`/`HashMap` tak terpakai,
  `SERIALIZE_MAX_DEPTH`/`SERIALIZE_MAX_NODES` tak terpakai,
  helper test262).
- **Fuzz release** (`./target/release/veyra layout-fuzz
  --iterations 2000`, log `fuzz-release.txt`): **2000/2000,
  0 panics**, slowest 3845 µs (#1509), exit 0.

## 7. Verifikasi mandiri parent (2026-11-08, run sendiri — bukan angka subagent)

Semua angka di bawah dari run parent sendiri (log `/tmp/m27-v-*.txt`).
Baterai: **default 598/598, 0 failed, 0 warning** (58 suite,
M11 hash byte-identik); **real-text 618/618, 0 failed**
(1 warning pre-existing: paint raster.rs:241 `unused_mut` —
satu warning + satu baris summary di log); **no-default
598/598, 0 failed** (15 warning pre-existing fuzz-helper
veyra-cli); **paint real-text 40/40**; **bidi 28/28, 0 warning**
(run `-p veyra-bidi` sendiri); **devtools integration 44/44**
(di dalam run default); **stub `-p veyra-js
--no-default-features` 9/9**; **fuzz release 2000/2000,
0 panics** (slowest 24.315 µs #0 — angka slowest ini varians
VM, hitungannya yang penting). `~/MEMORY.md` tidak disentuh
subagent (0 kemunculan "M27" sebelum edit parent).

Kode dibaca parent: `dom.rs` seluruhnya (548 baris) —
registry pointer-keyed counter dari 1, `node_json` satu
tempat, error string sebagai konstanta persis
(`ERR_NO_LAYOUT` / `ERR_DETACHED`), `find_own_box`
mengembalikan `(BoxModel, Display)` sehingga inline murni
dipilih dari display + fragmen (bukan "ada fragmen"),
`dom_geometry` layout dulu bila dirty, `dom_request_node`
membangun ancestor chain root→parent, `dom_scroll_into_view`
no-op jujur. Server: 9 arm DOM ada, `requestNode` emit
`setChildNodes` lewat extras vec, `describeNode` default
tanpa children, `resolveNode` cek `executionContextId`.
Thread engine 64 MiB di actor.rs:354 dengan komentar jujur
(CLI `veyra js` tetap 8 MiB); satu-satunya `stack_size` di
repo — BiDi memakai `EngineActor` yang sama, jadi ikut
terperbaiki. Geometri fixture dihitung tangan parent dan
cocok: content (35,35,200,100) = margin 20 + border 5 +
padding 10; border 230×130. 15 tes baru terkonfirmasi
(12 `dom_*` + 3 `runtime_*`; 2 `runtime_*` lama + helper
`dom_page()` bukan tes).

**Gate 2 HIJAU di run parent, byte-identik dengan laporan
subagent:** `{"ok":true,"targetBackendNodeId":8,"contentQuad":[35,35,235,35,235,135,35,135],"boxWidth":230,"boxHeight":130}`.

**Gate 1 MERAH di run parent, byte-identik:** exit 1,
`FAIL flow: elementHandle.textContent: TypeError: not a callable function (<devtools>:1:52)`,
stack `at <main> (<devtools>:8208:32)`.

**KOREKSI parent terhadap §5 subagent:** klaim "gagal di
`element.dispatchEvent(markEvent)`" TIDAK TEPAT. Probe
mentah parent (`/tmp/m27-v-probe-dispatch.mjs`, raw CDP):
`typeof document.dispatchEvent` = `"undefined"`,
`typeof element.dispatchEvent` = `"undefined"`,
`typeof window.dispatchEvent` = `"function"`, kedua panggilan
melempar `"not a callable function"`. Dan badan
`markTargetElements` (diekstrak parent dari
playwright-core 1.65.0 `coreBundle.js`) memanggil
`this.document.dispatchEvent(resetEvent)` SEBELUM loop
`element.dispatchEvent(markEvent)` — jadi lemparan PERTAMA
adalah di **document.dispatchEvent**, elemen tidak pernah
tercapai. Perbaikannya sama (Node.prototype.dispatchEvent
mencakup document + elemen), dan framing gap di §8 sudah
benar — yang dikoreksi hanya atribusi baris gagalnya.
Bukti kolom: `(<devtools>:8208:32)` — kolom 32 adalah posisi
`(` pada `    this.document.dispatchEvent(resetEvent);`
(4 spasi + `this.document.dispatchEvent` 27 kolom), bukan
pada baris elemen (`(` di kolom 28).

**Risiko terbuka (bukan kegagalan, belum teruji):**
`DOM.requestNode` Veyra mengemisikan `DOM.setChildNodes`
SESUDAH respons (extras vec); Chrome mengirimnya sebelum
respons. Apakah Playwright mentoleransi event yang datang
sesudah respons baru terbukti saat Gate 1 tidak lagi
terblokir dispatchEvent — dicatat di sini supaya tidak
dianggap sudah terverifikasi.

M27 DINYATAKAN SELESAI oleh parent: domain DOM dibuktikan
15 tes Rust + Gate 2 hijau; Gate 1 merah di gap bernama
berikutnya (`Node.dispatchEvent`), sesuai plan §5.3.

## 8. Gap analysis — apa selanjutnya

1. **`Node.dispatchEvent`** (Element/Document.prototype) —
   blocker Gate 1 yang bernama jelas. M24 hanya
   mengimplementasi `window.dispatchEvent`; node membutuhkan
   binding yang sama di `Node.prototype` lewat mesin dispatch
   yang sudah ada (`dispatch_js_event`). Sesudah ini,
   `page.$` + `textContent` + `$$` + `waitForSelector` +
   `locator` + `boundingBox` diharapkan hijau sekaligus
   (semuanya melewati `_markAsTargetElement`).
2. **BiDi `browsingContext.locateNodes`** (M28, jalur
   Puppeteer) — permukaan terpisah: locator css/xpath/
   innerText/accessibility, `startNodes`,
   `serializationOptions`, serialisasi node BiDi.
3. **Input** (click/fill/type/keyboard/mouse) — langkah
   Playwright berikutnya sesudah DOM; butuh event dispatch
   node juga (klik mensintesis event di target).
4. **Network events** (`page.on('request')`,
   `networkidle`), **`browser.createUserContext`**
   (`browser.newContext()`), **navigation history**
   (back/forward), **`captureBeyondViewport`**,
   **jpeg/webp**, **clip BiDi**, **full-page screenshot** —
   gap yang sudah bernama di M26 §8, tidak berubah.
5. **Margin quad pra-collapse** (§4 butir 3) — rekonstruksi
   dari computed style bila paritas Chrome dibutuhkan.
