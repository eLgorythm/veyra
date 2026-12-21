# Konstruktor global `Node` + accessor traversal (M29)

## 1. Ringkasan

M29 mengimplementasi konstruktor global `Node` (12 konstanta
statik 1–12, `Node.prototype` = objek `node_proto` yang sama,
`new Node()` dan `Node()` selalu throw TypeError `"Illegal
constructor"`) + accessor traversal yang dibaca jalur Gate 1
tapi belum ada: `nodeValue`, `firstChild` / `lastChild` /
`nextSibling` / `previousSibling`, `ownerDocument`,
`attributes` (NamedNodeMap minimal). Semua perubahan di
`crates/veyra-js/src/bindings.rs` saja — `veyra-dom`,
`veyra-layout`, `veyra-css`, `veyra-devtools`, `veyra-bidi`
tidak disentuh.

Gate 1 Playwright DOM (`playwright-dom-mo.mjs`) **bergerak
maju melewati `Node is not defined`** — `$` kini
mengembalikan handle, dan hang terjadi di
`target.textContent()`. Akar masalahnya BUKAN di M29: CDP
`Runtime.callFunctionOn` Veyra **mengabaikan
`returnByValue: true` untuk hasil objek** (selalu
mengembalikan `{type: 'object', objectId}` tanpa `value`),
sementara driver Playwright membaca `remoteObject.value`
(`evaluateWithArguments`, `coreBundle.js`) — hasilnya
`undefined` → `continuePolling` → retry selamanya.
Itu gap protokol CDP bernama jelas (kandidat M30), di luar
scope M29 (plan §2.3: `veyra-devtools` TIDAK disentuh;
plan §4.3: MERAH di API bernama jelas = gap berikutnya,
M29 tetap DONE). Dibuktikan 12 tes Rust + Gate 2 (HIJAU).

## 2. Desain

### 2.1 Jalur kode

- **`build_node_constructor` (`bindings.rs:2721`)** —
  mengikuti pola `build_event_constructor` (M24) tapi
  DENGAN sengaja tidak memakai `this_is_constructed`:
  closure native SELALU `Err(type_error("Illegal
  constructor"))`, baik dipanggil dengan `new` maupun
  tanpa `new` (spesifikasi: `Node` adalah interface
  abstrak, tidak bisa dikonstruksi). `FunctionObjectBuilder`
  `.name("Node").length(0).constructor(true)`;
  `ctor.prototype = node_proto` (objek yang sama, bukan
  salinan), `node_proto.constructor = ctor`; 12 konstanta
  statik `ELEMENT_NODE=1` … `NOTATION_NODE=12` (nilai
  persis per DOM spec).
- **Wiring (`install_globals`, `bindings.rs:2960`)** —
  `build_node_constructor` dipanggil SEBELUM `node_proto`
  dipindah ke `__veyra_refs` (konstruktor memegang objek
  yang sama sebagai `prototype`); diinstal di global di
  samping `Event` (`:3053`). Daftar global-surface di
  komentar `install_globals` diperbarui (mencantumkan
  `Node`, M29).
- **`set_character_data` (`bindings.rs:653`)** — helper baru:
  set in-place untuk Text|Comment + SATU record
  `characterData` yang di-merge bila nilai berubah; no-op
  bila sama. Setter `data` M23 direfaktor memakai helper
  ini (guard text-only dipertahankan — perilaku tidak
  berubah).
- **Accessor di `build_node_proto`** (sesudah `data`):
  `nodeValue` (`:1185` — Text/Comment → data, lainnya
  `null`; setter = `set_character_data`, no-op diam untuk
  jenis lain), `firstChild` / `lastChild` (`:1201`,
  `:1211` — named-borrow fix: `children.first().cloned()`
  dulu untuk menghindari E0597), `nextSibling` /
  `previousSibling` (`:1220`, `:1229` — memakai
  `next_sibling` / `previous_sibling` dari `veyra_dom`),
  `ownerDocument` (`:1244` — Document → `null`, lainnya
  `HostState.document_root` yang di-wrap).
- **`attributes` di `build_element_proto` (`:1500`)** —
  snapshot NamedNodeMap-minimal: `length` + indeks `[i]` →
  objek `{name, value}` + `getNamedItem(name)` (linear scan
  snapshot); elemen tanpa atribut → `length === 0`;
  non-elemen tidak pernah mencapai element proto →
  `undefined`. Dibangun dengan `ObjectInitializer` (item
  dibangun dulu, lalu map — initializer meminjam `ctx`
  secara mutable).
- **Tidak disentuh:** `veyra-dom`, `veyra-layout`,
  `veyra-css`, `veyra-devtools`, `veyra-bidi`, `~/MEMORY.md`.
  Tidak ada `EngineCommand` baru, tidak ada metode `Engine`
  baru, tidak ada perubahan protokol. `className` sudah ada
  (ditemukan saat audit — bukan bagian M29).
  `createDocumentFragment` TIDAK ditambahkan (bukan scope).

### 2.2 Kontrak (plan §2 — semua terpenuhi)

1. `Node` global ada, `typeof Node === "function"`,
   `Node.name === "Node"`.
2. 12 konstanta bernilai 1–12 persis.
3. `Node.prototype` adalah objek `node_proto` yang sama
   (bukan salinan) — `instanceof Node` jalan untuk elemen,
   document, text, dan comment.
4. `new Node()` DAN `Node()` throw TypeError `"Illegal
   constructor"`.
5. `nodeValue`: text/comment → data; elemen/document →
   `null`; setter no-op diam untuk elemen/document.
6. Traversal: `firstChild`/`lastChild`/`nextSibling`/
   `previousSibling` mengembalikan wrapper node yang sama
   (identitas `===` dipertahankan lewat `wrap_node`).
7. `ownerDocument`: node → document; document → `null`.
8. `attributes`: NamedNodeMap minimal (`length`, indeks,
   `getNamedItem`); elemen tanpa atribut → `length 0`;
   text node → `undefined`.

### 2.3 Koreksi plan §2.1.3 (ditemukan saat implementasi)

Aserti literal plan "`Object.getPrototypeOf(
document.createElement('div')) === Node.prototype`" adalah
**SALAH menurut konstruksi** — wrapper elemen berprototipe
LANGSUNG `element_proto`, yang rantai-nya mengarah ke
`node_proto`. Klaim identitas yang benar (Node.prototype
ADALAH objek node_proto) dibuktikan lewat: proto langsung
text node === Node.prototype; double-hop elemen
`Object.getPrototypeOf(Object.getPrototypeOf(el)) ===
Node.prototype`; `Node.prototype.isPrototypeOf(el)`;
`Node.prototype.constructor === Node`. Tes 3
(`node_prototype_identity`) ditulis dengan asersi yang
dikoreksi + komentar penjelas. Plan §2.1.3 TIDAK diubah
diam-diam — koreksi ini dicatat di sini untuk parent.

## 3. Tes Rust (12 baru, `crates/veyra-js/tests/node_global.rs`, 366 baris)

Fixture: `#app > #target` (+ `#two` dengan 3 atribut
`id`/`data-a`/`data-b` untuk tes attributes).

1. `node_constants` — 12 konstanta bernilai 1–12 persis.
2. `node_typeof_name` — `typeof Node === "function"`,
   `Node.name === "Node"`.
3. `node_prototype_identity` — asersi dikoreksi (lihat
   §2.3): proto langsung text === Node.prototype;
   double-hop elemen === Node.prototype;
   `isPrototypeOf(el)`; `constructor === Node`.
4. `node_instanceof_element` — elemen `instanceof Node`
   true; `instanceof` lewat rantai proto.
5. `node_instanceof_text_comment` — text + comment
   `instanceof Node` true.
6. `node_instanceof_negative` — `{}` dan `new Event('x')`
   BUKAN `instanceof Node`.
7. `node_new_throws` — `new Node()` dan `Node()` throw
   TypeError `"Illegal constructor"`.
8. `node_value_text` — text nodeValue `"hello"` → setter
   `"bye"` → textContent ikut `"bye"`; record
   `characterData` (M23) tetap jalan.
9. `node_value_null` — elemen/document nodeValue `null`;
   setter no-op diam (tetap `null`, tidak throw).
10. `node_traversal` — firstChild/lastChild/nextSibling/
    previousSibling + identitas wrapper (`===`).
11. `node_owner_document` — node → document (`===`
    document); document → `null`.
12. `node_attributes` — length 3 (`id` ikut dihitung! —
    ekspektasi awal tes salah 2, implementasi benar; tes
    diperbaiki), `[i].name`/`.value` urut, `getNamedItem`,
    text node → `undefined`.

Jalankan pertama: **11/12** — hanya `node_attributes`
gagal karena ekspektasi tes (2) salah, bukan implementasi
(`#two` punya 3 atribut termasuk `id`). Sesudah perbaikan
ekspektasi: **12/12, exit 0** (log
`~/workspace/m29-logs/test-node-global.txt`).

## 4. Deviasi + batas (dicatat, bukan disembunyikan)

1. **`attributes` adalah snapshot, bukan live
   NamedNodeMap** — membaca ulang sesudah `setAttribute`
   perlu accessor baru (snapshot lama tidak berubah).
   Playwright hanya membaca (length, indeks, name/value) —
   cukup untuk Gate 1.
2. **`attributes[i]` hanya `{name, value}`** — tanpa
   `nodeType`/`nodeValue`/`ownerElement`/metode lain
   (`setNamedItem`, `removeNamedItem`, `item()`).
3. **`nodeValue` setter tidak memicu `characterData` untuk
   Comment secara terpisah** — memakai helper yang sama
   dengan `data` (M23); perilaku record identik.
4. **Tanpa `className` baru / `classList` / `innerText` /
   `contains` / `document.head` / `shadowRoot` /
   `createDocumentFragment`** — bukan scope M29 (kandidat
   M30 bila Gate 1 berhenti di salah satunya).
5. **Tanpa global `Element` / `HTML*` / `Touch`** — bukan
   scope M29 (kandidat M30).

## 5. Real-client results

### Baseline (sebelum implementasi)

Gate 1 terhadap tree TANPA M29 — tetap MERAH dengan FAIL
line M28 yang sama (log
`~/workspace/m29-logs/gate1-baseline.txt`, `cargo build`
penuh dulu — jebakan M28 diingat):
```
FAIL flow: elementHandle.textContent: ReferenceError: Node is not defined (<devtools>:1:52)
    at <main> (<devtools>:8045:32)
```

### Gate 1 — Playwright DOM (`playwright-dom-mo.mjs`): HANG di `textContent()`, akar di CDP `returnByValue`

Sesudah implementasi + `cargo build` penuh, Gate 1 TIDAK
lagi gagal di `Node is not defined` — `$` mengembalikan
handle, lalu **`target.textContent()` tidak pernah kembali**
(run >6,5 menit, node + `veyra devtools` idle ~0,5–0,8%
CPU; baseline Gate 1 ~4 detik, jadi hang ini BARU
sesudah M29 membuka jalur melewati `Node`). Log
`~/workspace/m29-logs/gate1.txt` KOSONG (0 byte) karena
run yang hang tidak pernah selesai/men-flush output —
bukti hang adalah: probe + `ps` (kedua proses hidup,
CPU ~0) + kill manual. Baseline Gate 1 tersimpan di
`gate1-baseline.txt`.

Probe langkah-demi-langkah (log di
`~/workspace/m29-logs/`, script probe sementara sudah
dihapus dari `tests/client`): `connected`, `newPage ok`,
`goto ok`, `title: Veyra DOM Fixture`, `$ ok, handle?
true`, lalu **watchdog 45 detik menembak di dalam
`target.textContent()`**.

Penyelidikan (driver `coreBundle.js` + probe raw CDP):

1. `textContent()` = `_waitForFunctionOnSelector` →
   `selectors.callOnSelector(..., returnByValue: true)` →
   `injected.evaluate` → CDP `Runtime.callFunctionOn`
   dengan `returnByValue: true`.
2. Driver membaca hasil lewat `evaluateWithArguments`
   (`coreBundle.js`): `return returnByValue ?
   parseEvaluationResultValue(remoteObject.value) :
   createHandle(...)` — **ia membaca
   `remoteObject.value`**.
3. Probe raw CDP (log `~/workspace/m29-logs/probe3.txt`):
   `Runtime.callFunctionOn` dengan `returnByValue: true`
   pada fungsi yang mengembalikan objek
   `{log, success, value}` → Veyra menjawab
   `{"description":"Object","objectId":"4","type":"object"}`
   — **tanpa field `value`**. Veyra mengabaikan
   `returnByValue` untuk hasil objek.
4. Kode server (`crates/veyra-devtools/src/server.rs:2134`,
   arm `Runtime.callFunctionOn`): komentar eksplisit
   *"`returnByValue` needs no stripping here either …
   primitives always carry `value`, objects never do in
   this mapping"* — `returnByValue` bahkan tidak dibaca.
   Arm `Runtime.evaluate` (:1954) punya komentar yang
   sama — gap yang sama ada di sana untuk hasil objek.
5. Akibatnya `remoteObject.value === undefined` →
   `evalResult2 === undefined` → `_callOnSelectorInternal`
   mengembalikan undefined → `_waitForFunctionOnSelector`
   melihat `resolved` falsy → `continuePolling` → retry
   selamanya (tiap iterasi sukses di dalam halaman, tapi
   hasilnya hilang di transport).

Yang TERBUKTI lolos oleh pergerakan ini: `_markAsTargetElement`
(sudah M28) + `Node` global + semua accessor M29 yang
dipakai `previewNode` (`nodeValue`, `attributes`,
`childNodes`, `textContent`, `nodeName`, `nodeType`) —
diverifikasi satu-per-satu lewat probe raw CDP
(`textContent` → `"Target text"`, `attributes.length` →
2, loop attributes → `"id=target;style=…"`,
`firstChild.nextSibling` → null, objek `{result:
el.textContent}` → objectId). Hang BUKAN di engine JS —
di serialisasi hasil CDP.

**Gap berikutnya yang bernama (kandidat M30): CDP
`Runtime.callFunctionOn` (dan `Runtime.evaluate`) harus
menghormati `returnByValue: true` untuk hasil objek —
serialisasi objek JS ke JSON `value` (mesinnya sudah ada:
`Engine::serialize_object` dari M23 untuk BiDi; yang
kurang adalah pemakaian di arm CDP).** Per plan §4.3,
M29 TIDAK mengejarnya — ini di luar scope M29
(`veyra-devtools` TIDAK disentuh).

### Gate 2 — raw CDP (`cdp-node-global.mjs`, baru): HIJAU

```
{"ok":true,"constants":[1,2,3,4,5,6,7,8,9,10,11,12,"function","Node"],"instanceofChecks":{"document":true,"body":true,"element":true,"text":true,"comment":true,"plainObject":false,"protoIsNodeProto":true},"traversal":{"firstText":"Target text","elementValue":null,"ownerDoc":true,"docOwnerNull":true,"firstIsText":true,"nextIsSibling":true,"prevNull":true,"attrLength":2,"attrName":"data-kind","attrValue":"main"},"throws":{"constructed":"Illegal constructor","called":"Illegal constructor"}}
```
Exit 0, ~0,5 detik (log `~/workspace/m29-logs/gate2.txt`).

### Gate 3

Tidak ada (alasan dicatat): konstruktor + accessor adalah
pemasangan binding sekali jalan; tidak ada hot path baru,
tidak ada alokasi per-frame — sama seperti M25/M26/M27/M28.

## 6. Baterai penuh (§5 plan) — semua run saya sendiri

- **Default** (`cargo test --offline`, log
  `~/workspace/m29-logs/test-default.txt`): **622/622,
  0 failed, 0 warning**, exit 0 (610 + 12 baru M29).
  M11 hash `m11_geometry_hashes_unchanged` +
  `m11_style_hashes_unchanged` byte-identik. 12 tes
  `node_global` + 12 tes `node_dispatch` lolos di dalam
  run ini.
- **Real-text** (`cargo test --offline --features real-text`,
  log `test-real-text.txt`): **642/642, 0 failed**,
  exit 0; M11 hash byte-identik. 2 baris warning =
  1 pre-existing (`veyra-paint` tests/raster.rs:241
  `unused_mut`) + baris ringkasannya.
- **No-default** (`cargo test --offline --no-default-features`,
  log `test-no-default.txt`): **622/622, 0 failed**,
  exit 0; M11 hash byte-identik. 16 baris warning =
  15 pre-existing dead-code fuzz-helper `veyra-cli` +
  ringkasan. (Catatan M23 tetap berlaku: run workspace
  no-default TIDAK menguji stub build karena feature
  unification — cek stub yang benar di bawah.)
- **Paint real-text** (`cargo test -p veyra-paint --features
  real-text`, log `test-paint-real-text.txt`): **40/40**,
  0 failed, 2 baris warning (raster.rs:241 + ringkasan).
- **BiDi** (`cargo test -p veyra-bidi`, log `test-bidi.txt`):
  **28/28**, 0 failed, 0 warning.
- **DevTools** (`cargo test -p veyra-devtools`, log
  `test-devtools.txt`): **49 total = 5 lib + 44
  integration** — integration tetap 44/44, tidak ada tes
  devtools baru (sesuai ekspektasi plan §5: M29 tidak
  menyentuh devtools).
- **Stub** (`cargo test -p veyra-js --no-default-features`,
  log `test-stub.txt`): **9/9**, 16 baris warning
  pre-existing stub-build (pola M23).
- **window_events** (`cargo test -p veyra-js --test
  window_events`, log `test-window-events.txt`):
  **20/20**, 0 warning.
- **node_dispatch** (`cargo test -p veyra-js --test
  node_dispatch`, log `test-node-dispatch.txt`):
  **12/12**, 0 warning.
- **Fuzz release** (`./target/release/veyra layout-fuzz
  --iterations 2000`, log `fuzz-release.txt`):
  **2000/2000, 0 panics**, slowest 24.566 µs (#1195),
  exit 0. Binary release di-build ulang sesudah semua
  perubahan M29 (`build-release.txt`, exit 0).
- **Flake M28 tidak muncul**: `m12_probe_layouts_stay_out_of_phases`
  lolos di semua run (default, real-text, no-default) —
  tidak ada re-run yang dibutuhkan.

## 7. Verifikasi mandiri parent (2026-11-08, run sendiri — bukan angka subagent)

Semua angka di bawah adalah hasil run parent (log `/tmp/m29-v-*.txt`),
bukan angka subagent. Subagent TIDAK menyentuh `~/MEMORY.md`
(mtime 17:30, sebelum M29 dimulai) dan TIDAK mengubah
`M29_PLAN.md` (masih DIGAS sampai parent flip di bawah).

**Baterai (semua exit 0):**
- Default: **622/622, 0 failed, 0 warning** (610 + 12 baru).
- Real-text: **642/642, 0 failed**; 2 baris warning =
  pre-existing `veyra-paint` raster.rs:241 + ringkasan.
- No-default: **622/622, 0 failed**; 16 baris warning =
  15 pre-existing dead-code fuzz-helper `veyra-cli` + ringkasan.
- Paint real-text: **40/40**. BiDi: **28/28**.
- DevTools integration: **44/44** di dalam default run
  (dua binary `integration.rs` di log — 15 tes milik crate lain,
  44 tes milik devtools; jangan salah baca).
- Stub (`-p veyra-js --no-default-features`): **9/9**.
- `window_events`: **20/20**. `node_dispatch`: **12/12**.
- `node_global`: **12/12** di dalam default run maupun run
  `-p veyra-js --test node_global` sendiri (nama tes tanpa
  prefix modul di output — `grep "node_global::"` kosong
  bukan berarti tes tidak jalan).
- M11 hash byte-identik di ketiga run (style + geometry).
- Fuzz release (`./target/release/veyra fuzz --iterations 2000
  --seed 42`): **2000/2000, 0 panics**, slowest 44.540 µs
  (#742) — angka agent 24.566 µs (#1195) = varians VM.
  Flake M28 tidak muncul.

**Kode (dibaca parent):** `build_node_constructor`
(bindings.rs:2721) — 12 konstanta 1–12 persis,
`prototype` = objek `node_proto` yang sama (bukan salinan),
`constructor` di-set balik, native function selalu throw
TypeError `"Illegal constructor"` di kedua jalur (tanpa pola
`this_is_constructed` M24 — benar untuk `Node`). Accessor
`nodeValue` (Text/Comment → data, lain `null`; setter via
`set_character_data`, no-op diam untuk non-character-data),
`firstChild`/`lastChild` (named borrow — fix E0597),
`nextSibling`/`previousSibling` (API `veyra_dom`),
`ownerDocument` (document → `null`, lain →
`HostState::document_root`), `attributes` snapshot
NamedNodeMap (`length` + indeks `{name, value}` +
`getNamedItem`, urutan = urutan atribut). Scope bersih:
hanya `veyra-js/src/bindings.rs` yang berubah di jendela
M29 (mtime-check) + file tes baru + script Gate 2 baru +
eval doc ini; tidak ada perubahan `veyra-dom`/`layout`/
`css`/`devtools`/`bidi`.

**Koreksi plan §2.1.3 (§2.3) DITERIMA:** asersi literal plan
`getPrototypeOf(el) === Node.prototype` memang salah —
proto langsung elemen adalah `element_proto`; identitas
`Node.prototype === node_proto` dibuktikan lewat text node
+ double-hop + `isPrototypeOf` + `constructor`. Plan TIDAK
diubah diam-diam; koreksi dicatat di §2.3. Klaim §8.3
"`className` sudah ada" juga diverifikasi parent
(bindings.rs:1433).

**Gate 2 (parent, `cdp-node-global.mjs`): HIJAU, exit 0,
byte-identik dengan output agent** —
`{"ok":true,"constants":[1,…,12,"function","Node"],
"instanceofChecks":{"document":true,"body":true,"element":true,
"text":true,"comment":true,"plainObject":false,
"protoIsNodeProto":true},…,"throws":{"constructed":"Illegal
constructor","called":"Illegal constructor"}}`.

**Gate 1 (parent, `playwright-dom-mo.mjs`): HANG — dikonfirmasi,
bukan sekadar klaim agent.** Run dengan `timeout 90`:
exit 124, file output 0 byte (tidak ada baris progres
maupun FAIL — script tidak pernah sampai `textContent()`).
Server `veyra devtools` dari run itu dibersihkan manual
(catatan: `pkill -f "veyra devtools"` juga membunuh shell
parent sendiri karena pattern cocok dengan command line
shell — jangan ulangi pola itu; pakai `grep "[v]eyra"`).

**Akar hang DIBUKTIKAN parent dengan probe raw CDP sendiri**
(`/tmp/m29-v-probe-rbv.mjs`, output `/tmp/m29-v-probe-rbv.txt`,
script dihapus sesudahnya):
- `Runtime.evaluate '1+1'` returnByValue → `{"type":"number","value":2}` ✓
- `Runtime.evaluate '({a:1,b:"x"})'` returnByValue →
  `{"description":"Object","objectId":"2","type":"object"}` — **tanpa `value`** ✗
- `Runtime.callFunctionOn` returnByValue, return objek →
  `{"description":"Object","objectId":"3","type":"object"}` — **tanpa `value`** ✗
- `Runtime.callFunctionOn` returnByValue, return string
  `document.getElementById("target").textContent` →
  `{"type":"string","value":"Target text"}` ✓ (sisi JS sehat)
- `Runtime.callFunctionOn` returnByValue, return node →
  objectId + `subtype:"node"`, tanpa `value` ✗
- Kontrol tanpa returnByValue → handle, seperti diharapkan.
Kode server mengonfirmasi (server.rs:2134, komentar eksplisit
"`returnByValue` needs no stripping here either … so it is
not read"; arm `evaluate` :1954 komentar sama; branch `Ok`
membangun RemoteObject via `js_value_to_remote_object`
tanpa penanganan returnByValue). Jadi: Playwright membaca
`remoteObject.value` → `undefined` → polling selamanya.
**M29 tetap DONE per plan §4.3** (Node + accessor terbukti
tes Rust + Gate 2; hang adalah gap CDP berikutnya, di luar
scope — `veyra-devtools` tidak disentuh). Gap berikutnya
yang bernama: **CDP `returnByValue` untuk hasil objek**
(kandidat M30, §8.1).

## 8. Gap berikutnya (kandidat M30)

1. **CDP `returnByValue` untuk hasil objek** (paling
   mendesak — memblokir SEMUA jalur Playwright yang
   memakai `callOnSelector` returnByValue: `textContent`,
   `$$`, `waitForSelector`, `locator`, `boundingBox`):
   `Runtime.callFunctionOn` + `Runtime.evaluate` harus
   mengembalikan JSON `value` bila `returnByValue: true`
   (pakai `Engine::serialize_object` M23). Tanpa ini Gate 1
   tidak bisa hijau.
2. Global `Element` / `HTMLInputElement` /
   `HTMLFormElement` / `HTMLTextAreaElement` /
   `instanceof` untuk semuanya (pemakaian di
   `coreBundle.js` sudah dipetakan di plan §2.3).
3. `className` sudah ada; `classList`, `innerText`,
   `contains`, `document.head`, `shadowRoot`,
   `createDocumentFragment` — kandidat bila Gate 1
   berhenti di salah satunya.
4. BiDi `browsingContext.locateNodes` (jalur Puppeteer —
   milestone terpisah, bukan M30 otomatis).

## 9. Referensi

- Plan: `docs/M29_PLAN.md` (status: DIGAS El 2026-11-08
  17:35 WIB; koreksi §2.1.3 dicatat di §2.3 dokumen ini).
- Tes: `crates/veyra-js/tests/node_global.rs` (12 tes).
- Gate 2: `crates/veyra-devtools/tests/client/cdp-node-global.mjs`.
- Gate 1: `crates/veyra-devtools/tests/client/playwright-dom-mo.mjs`
  (tidak diubah).
- Driver Playwright 1.65.0 `coreBundle.js`:
  `_waitForFunctionOnSelector`, `_callOnSelectorInternal`,
  `evaluateWithArguments` (membaca `remoteObject.value`),
  `previewNode` (baris ~8055–8083).
- Server CDP: `crates/veyra-devtools/src/server.rs:2068`
  (arm `callFunctionOn`, `returnByValue` tidak dibaca),
  `:1954` (arm `evaluate`, komentar yang sama).
- Log: `~/workspace/m29-logs/` (`gate1-baseline.txt`,
  `build-js.txt`, `test-node-global.txt`, `gate2.txt`,
  `probe3.txt`, `test-default.txt`, `test-real-text.txt`,
  `test-no-default.txt`, `test-paint-real-text.txt`,
  `test-bidi.txt`, `test-devtools.txt`, `test-stub.txt`,
  `test-window-events.txt`, `test-node-dispatch.txt`,
  `fuzz-release.txt`).
