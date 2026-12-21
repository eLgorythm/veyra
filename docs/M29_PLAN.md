# Milestone 29 — Konstruktor global `Node` + accessor traversal prasyarat

Status: DONE — terverifikasi mandiri parent 2026-11-08 18:20 WIB
(subagent selesai 18:12 WIB; baterai 622/622 default, 642/642
real-text, Gate 2 HIJAU; Gate 1 HANG di textContent() karena CDP
`returnByValue` diabaikan untuk hasil objek — gap berikutnya,
kandidat M30; `docs/NODE_GLOBAL_EVALUATION.md` §7).

## 0. Kenapa milestone ini

Gate 1 Playwright DOM (`playwright-dom-mo.mjs`) sesudah M28
gagal di `ReferenceError: Node is not defined
(<devtools>:1:52)`, stack `at <main> (<devtools>:8045:32)`
— di dalam `previewNode` injected script (`Node.TEXT_NODE` /
`Node.ELEMENT_NODE`). `Node` global tidak ada sama sekali di
Veyra (grep parent: tidak ada `"Node"` di `veyra-js` di luar
`nodeType`/`NodeData`/`NodeRef`).

Audit parent (2026-11-08, dari `coreBundle.js` `source5` +
`crates/veyra-js/src/bindings.rs`) menemukan, SELAIN `Node`
global, accessor-accessor yang DIBACA di jalur Gate 1 tapi
BELUM ADA di Veyra — jadi M29 mencakup keduanya. Tanpa
accessor ini, Gate 1 akan gagal tepat sesudah `Node`
diperbaiki (nilai salah atau throw berikutnya), jadi
memisahkannya ke milestone lain hanya membuang satu putaran.

## 1. Audit — apa yang dibutuhkan jalur Gate 1

Sumber: `playwright-core 1.65.0` `lib/coreBundle.js`
(`source5`, injected script) + `crates/veyra-js/src/`.

### 1.1 `Node.*` di injected script (19 pemakaian)

Konstanta yang dipakai: `Node.TEXT_NODE`,
`Node.ELEMENT_NODE`, `Node.COMMENT_NODE`,
`Node.DOCUMENT_NODE`. Plus `instanceof Node` ×1 (jalur
select/Input, `optionToSelect instanceof Node` — BUKAN jalur
Gate 1, tapi `instanceof` yang sama harus jalan).

Pemakaian di jalur Gate 1:
- `previewNode(node)` — `node.nodeType === Node.TEXT_NODE`
  (lalu `node.nodeValue`), `!== Node.ELEMENT_NODE`,
  `element.attributes` (panjang + iterasi + `name`/`value`).
  Dipanggil dari `_generateSelectors` (bersama
  `generateSelectorSimple`).
- `elementText(cache, root)` — `child.nodeType ===
  Node.TEXT_NODE` (lalu `child.nodeValue`), `===
  Node.COMMENT_NODE` (skip), `=== Node.ELEMENT_NODE`
  (rekursi). Dipanggil dari jalur `to.have.text` (expect)
  dan fungsi-fungsi teks lain; `textContent()` Playwright
  membaca teks lewat jalur ini / `element.textContent`.

### 1.2 Accessor yang HILANG (grep parent di `bindings.rs`)

| Accessor | Dipakai di | Status Veyra |
|---|---|---|
| `nodeValue` | `previewNode`, `elementText` (teks node) | **TIDAK ADA** (0 hit di `veyra-js/src/`) |
| `firstChild` / `lastChild` | `elementText` (`root.firstChild`, jalan `nextSibling`) | **TIDAK ADA** |
| `nextSibling` / `previousSibling` | `elementText` | **TIDAK ADA** (hit yang ada hanya di kode MutationObserver, bukan accessor) |
| `ownerDocument` | `shouldSkipForTextMatching` (`element.ownerDocument`) | **TIDAK ADA** |
| `attributes` | `previewNode` (`element.attributes.length`, `[i].name`/`.value`) | **TIDAK ADA** (hit yang ada hanya opsi MutationObserver) |

Yang SUDAH ADA (jangan diimplementasi ulang): `nodeType`
(994), `nodeName` (1011), `childNodes` (1038), `parentNode`
(1020), `parentElement` (1031), `children` (1051),
`tagName` (1299), `id` (1317), `textContent` (1064),
`querySelectorAll` (1279, 1444).

Yang TIDAK dibutuhkan (aman karena short-circuit / falsy):
- `document.head` — tidak ada, tapi guard
  `document.head && document.head.contains(element)` di
  `shouldSkipForTextMatching` short-circuit ke falsy.
- `contains` — hanya tercapai bila `head` ada.
- `element.shadowRoot` — tidak ada → `undefined` → falsy
  → dilewati `elementText`.
- `classList` / `className` — hanya di jalur expect
  (`to.contain.class`), bukan `textContent()`. JANGAN
  implementasi di M29; bila Gate 1 ternyata gagal di
  sini, itu gap berikutnya.
- `innerText` — hanya bila `useInnerText: true` (expect);
  default `textContent()` tidak memakainya.

### 1.3 `instanceof Node` — rantai proto sudah siap

`wrap_node` (`bindings.rs:523`) memakai `prototype_for`
(`:506`): Document → `__document_proto`, Element →
`__element_proto`, sisanya (text, comment, …) →
`__node_proto`. `build_element_proto` (`:1158`) dan
`build_document_proto` (`:1382`) sama-sama membuat proto
dengan `from_proto_and_data(Some(node_proto.clone()), …)`
— jadi rantai wrapper adalah `element_proto →
node_proto → Object.prototype` (dan seterusnya). Maka:
**bila `Node.prototype` DISET ke objek `node_proto` yang
sama** (yang sudah tersimpan di `__veyra_refs` sebagai
`__node_proto`, `:2743`), `instanceof Node` jalan untuk
SEMUA jenis node tanpa perubahan rantai. Tidak ada
perubahan `wrap_node` / `prototype_for` yang dibutuhkan.

### 1.4 Pola global yang diikuti

`Event`/`CustomEvent` (M24, `bindings.rs:2543` dst):
`build_*_constructor` → `JsFunction` `.name("Event")` →
`ctor_obj.set("prototype", event_proto)` →
`global.set("Event", ctor)`. `Node` mengikuti pola yang
sama, dengan proto diambil dari `__node_proto` via
`get_from_refs` (persis cara konstruktor Event mengambil
`__event_proto`).

## 2. Kontrak

### 2.1 Konstruktor global `Node`

1. `typeof Node === "function"`; `Node.name === "Node"`.
2. Konstanta statik (angka persis spec): `ELEMENT_NODE = 1`,
   `ATTRIBUTE_NODE = 2`, `TEXT_NODE = 3`,
   `CDATA_SECTION_NODE = 4`, `ENTITY_REFERENCE_NODE = 5`,
   `ENTITY_NODE = 6`, `PROCESSING_INSTRUCTION_NODE = 7`,
   `COMMENT_NODE = 8`, `DOCUMENT_NODE = 9`,
   `DOCUMENT_TYPE_NODE = 10`, `DOCUMENT_FRAGMENT_NODE = 11`,
   `NOTATION_NODE = 12`. (Yang dipakai Playwright hanya 4
   — tapi 12 konstanta adalah satu tabel, jangan
   setengah-setengah.)
3. `Node.prototype` adalah objek `node_proto` yang sama
   (bukan salinan): `Object.getPrototypeOf(document.createElement('div'))
   === Node.prototype` harus `true` lewat rantai
   (element_proto → node_proto). Dan
   `Node.prototype.constructor === Node`.
4. `instanceof Node` benar untuk: elemen, document, text
   node (`document.createTextNode`), comment node,
   document fragment (bila `createDocumentFragment` ada —
   cek; bila tidak ada, jangan tambahkan di M29).
5. `new Node()` → TypeError (`"Illegal constructor"` —
   pesan persis ini; `Node()` tanpa `new` juga TypeError
   yang sama). Perhatian: pola `this_is_constructed`
   (M24) membedakan `new` vs panggil biasa lewat
   "apakah `this` sebuah function" — untuk `Node` KEDUA
   jalur harus throw, jadi jangan pakai pola itu apa
   adanya; konstruktor `Node` selalu throw.
6. Konstanta juga terbaca lewat instance? TIDAK — spec
   tidak mendefinisikannya (`element.ELEMENT_NODE` adalah
   `undefined` di browser). Jangan tambahkan.

### 2.2 Accessor prasyarat (di `build_node_proto`, kecuali `attributes` di element proto)

7. `nodeValue`: text/comment node → datanya (string);
   elemen/document/dll → `null`. Setter: text/comment
   mengubah data (pola setter `textContent` yang ada);
   elemen/document → no-op diam (spec: setter no-op untuk
   node yang nodeValue-nya null — JANGAN throw).
8. `firstChild` / `lastChild` / `nextSibling` /
   `previousSibling`: node bersangkutan atau `null`.
   (Empat sekaligus — satu keluarga, satu pola; jangan
   hanya dua yang dipakai `elementText`.)
9. `ownerDocument`: document pemilik untuk semua node di
   dalam dokumen; `document.ownerDocument === null`.
   (Dokumen mana yang dipakai: dokumen tempat node itu
   berada — Veyra satu dokumen per engine; subagent cek
   bagaimana `document` diakses dari `HostState`/
   `wrap_node` — jangan buat dokumen baru.)
10. `attributes` (element saja): objek mirip NamedNodeMap
    minimal — `.length` + akses indeks `[i]` mengembalikan
    objek `{name, value}` + (bila murah) `.getNamedItem(name)`
    / `.length` saja sudah cukup untuk `previewNode`.
    Bila elemen TIDAK punya atribut → `length === 0`
    (bukan `undefined` — `previewNode` membaca
    `.length` tanpa guard). Di node non-elemen,
    `attributes` adalah `undefined` (akses accessor di
    node proto untuk non-elemen → `undefined`, bukan
    throw — cek pola accessor yang sudah ada).
    Audit dulu API atribut di `veyra-dom` (iterasi atribut
    elemen) sebelum menulis kode; jangan reka struktur
    data baru bila sudah ada.

### 2.3 Yang TIDAK dilakukan

- Tidak ada global `Element` / `HTMLElement` /
  `HTMLInputElement` / `HTMLFormElement` /
  `HTMLTextAreaElement` / `Touch` — belum terbukti di
  jalur `textContent()` (lemparan pertama adalah `Node`,
  bukan mereka). Bila Gate 1 berhenti di salah satunya,
  itu M30 (HTML element globals), bukan M29.
- Tidak ada `className` / `classList` / `innerText` /
  `contains` / `document.head` / `shadowRoot`.
- Tidak ada `Document` / `Element` constructor.
- Tidak ada perubahan `veyra-dom` kecuali BILA API
  atribut/traversal yang dibutuhkan tidak ada di sana —
  bila begitu, tambahkan accessor Rust minimal + catat
  di eval doc. `veyra-devtools` / `veyra-bidi` TIDAK
  disentuh (tidak ada perubahan protokol).

## 3. Desain implementasi

### 3.1 `bindings.rs` — konstruktor `Node`

- Fungsi baru `build_node_constructor(ctx, state)` (pola
  `build_event_constructor` `:2545`): native function
  bernama `"Node"`, selalu throw TypeError `"Illegal
  constructor"` (kedua jalur `new` maupun panggil biasa).
- Di `install_globals` (sekitar `:2733`, sesudah
  `node_proto` dibuat): ambil `node_proto` dari
  `__node_proto`, set `prototype` + `constructor` di
  atasnya (pola `:2832` Event), set 12 konstanta statik
  sebagai properti angka di konstruktor, lalu
  `global.set("Node", node_ctor)`.
- Verifikasi rantai: `instanceof` Boa memakai rantai
  proto — karena `Node.prototype === node_proto` dan
  semua wrapper node merantai ke sana, tidak ada
  perubahan `wrap_node`/`prototype_for`.

### 3.2 `bindings.rs` — accessor

- `nodeValue`, `firstChild`, `lastChild`, `nextSibling`,
  `previousSibling`, `ownerDocument` di `build_node_proto`
  (di samping `nodeType`/`nodeName`/`childNodes`).
- `attributes` di `build_element_proto` (atau node proto
  dengan guard jenis — pilih yang polanya sudah ada;
  subagent putuskan dari bacaan kode, dan catat
  alasannya di eval doc).
- Nilai kembalian memakai `wrap_node` yang sudah ada
  (identitas wrapper terjaga — `firstChild ===
  childNodes[0]` harus `true`).

## 4. Tes

### 4.1 Baseline (WAJIB, sebelum implementasi)

Jalankan Gate 1 (§4.3) terhadap tree TANPA M29. Harus tetap
MERAH dengan FAIL line M28 yang sama:
`FAIL flow: elementHandle.textContent: ReferenceError: Node is not defined (<devtools>:1:52)`,
stack `at <main> (<devtools>:8045:32)`. Simpan outputnya
(`gate1-baseline.txt` di `~/workspace/m29-logs/`).

### 4.2 Tes Rust (baru, `crates/veyra-js/tests/node_global.rs`)

Minimal 12 tes:

1. **node_constants:** 12 konstanta bernilai 1–12 persis.
2. **node_typeof_name:** `typeof Node === "function"`,
   `Node.name === "Node"`.
3. **node_prototype_identity:** `Node.prototype` adalah
   proto node (cek via `Object.getPrototypeOf(el) ===
   Node.prototype` untuk elemen — rantai element_proto →
   node_proto; dan `document.createTextNode('x')` yang
   proto-nya node_proto langsung).
4. **node_instanceof_element:** `document.createElement('div')
   instanceof Node === true`; `document instanceof Node`.
5. **node_instanceof_text_comment:** text + comment node
   `instanceof Node === true`.
6. **node_instanceof_negative:** `{}` / `[]` / `new Event('x')`
   `instanceof Node === false`.
7. **node_new_throws:** `new Node()` → TypeError
   `Illegal constructor`; `Node()` → TypeError yang sama.
8. **node_value_text:** text node `nodeValue === "abc"`;
   setter mengubahnya; `childNodes[0].nodeValue` sama.
9. **node_value_null:** elemen + document `nodeValue ===
   null`; setter di elemen no-op diam (tidak throw,
   nilai tetap null).
10. **node_traversal:** fixture `#a > #b + #c`: `firstChild`,
    `lastChild`, `nextSibling`, `previousSibling`,
    `parentNode` konsisten; `firstChild === childNodes[0]`
    (identitas wrapper); ujung-ujung `null`.
11. **node_owner_document:** elemen + text node
    `ownerDocument === document`; `document.ownerDocument
    === null`.
12. **node_attributes:** elemen tanpa atribut `length === 0`;
    elemen dengan 2 atribut: `length === 2`,
    `[0].name`/`[0].value` benar; `previewNode`-style loop
    (`for i < attributes.length`) jalan; non-elemen
    `attributes === undefined`.

### 4.3 Gate 1 (PRIMER)

Script yang SUDAH ADA
`crates/veyra-devtools/tests/client/playwright-dom-mo.mjs`
(jangan tulis ulang):

- `page.$('#target')` → `textContent()` == `"Target text"`;
  `page.$$('li')` → 3; `waitForSelector('#late')` →
  `"Late text"`; `locator('#target').textContent()` ==
  `"Target text"`; `boundingBox()` → `{x:0, y:0, width:200,
  height:100}` (±1px); `#hidden` → `boundingBox()` → `null`.
- **Ekspektasi M29: HIJAU, exit 0 — bila tidak ada gap
  bernama lain sesudah `Node`.** Bila MASIH MERAH di
  method/API yang bernama jelas (kandidat yang sudah
  diketahui: global `Element`/`HTMLInputElement`/
  `HTMLFormElement`, `className`, `generateSelectorSimple`),
  itu gap berikutnya (M30), M29 tetap DONE — JANGAN kejar
  di M29.

### 4.4 Gate 2 (smoke CDP mentah)

Script Node baru
`crates/veyra-devtools/tests/client/cdp-node-global.mjs`
(pola `cdp-node-dispatch.mjs` M28):

- Spawn `veyra devtools --port 0`, WS, `Page.enable`,
  `Page.navigate` ke fixture kecil, tunggu load.
- `Runtime.evaluate`: `Node.ELEMENT_NODE === 1 &&
  Node.TEXT_NODE === 3 && Node.DOCUMENT_NODE === 9`,
  `document instanceof Node`, `document.body instanceof
  Node`, `document.createTextNode('x') instanceof Node`,
  `document.body.firstChild.nodeValue` (teks pertama),
  `document.body.ownerDocument === document`,
  `document.getElementById('target').attributes.length`,
  `new Node()` throws `Illegal constructor`.
- Exit 0, output `{"ok":true, ...}`.

### 4.5 Gate 3 — tidak ada

Konstruktor global + accessor traversal bukan hot path.
Alasan dicatat, bukan diukur.

## 5. Baterai penuh (baseline pasca-M28 — harus hijau semua)

- `cargo test --offline` (default): 610 + baru, 0 warning.
- `cargo test --offline --features real-text`: 630 + baru.
- `cargo test --offline --no-default-features`: 610 + baru.
- `cargo test --offline --features real-text -p veyra-paint`: 40/40.
- `cargo test --offline -p veyra-bidi`: 28/28.
- `cargo test --offline -p veyra-devtools`: 44 + baru
  (tidak ada tes devtools baru yang diharapkan).
- `cargo test --offline -p veyra-js --no-default-features`: 9/9
  (cek stub yang BENAR — temuan M23).
- `cargo test --offline -p veyra-js --test window_events`: 20/20.
- `cargo test --offline -p veyra-js --test node_dispatch`: 12/12.
- M11 hash byte-identik (`m11_style_hashes_unchanged`,
  `m11_geometry_hashes_unchanged` — bila hash bergerak,
  perubahan SALAH, revert).
- Layout-fuzz release 2000 iterasi, 0 panic.
- Warning baru di file yang disentuh = 0 (warning pre-existing
  BOLEH tetap — catat, jangan klaim sebagai milikmu).
- Catatan: run pertama parent di M28 sempat exit 101 karena
  flake lama `m12_probe_layouts_stay_out_of_phases` — bila
  terulang, re-run dulu sebelum menyimpulkan regresi.

## 6. Dokumen

- Baru: `docs/NODE_GLOBAL_EVALUATION.md` — §1 ringkasan,
  §2 desain + kontrak, §3 hasil Gate 1/2 + baseline,
  §4 deviasi + batasan (tanpa `Element`/`HTML*` globals,
  tanpa `className`/`classList`/`innerText`/`contains`/
  `document.head`/`shadowRoot` — semua dengan alasan
  jalur, bukan sekadar "belum"), §5–§6 seperti pola M28,
  **§7 Verifikasi mandiri parent — DIKOSONGKAN
  untuk parent**.
- Update: `JS_EVALUATION.md` §8 (tambah Node global +
  accessor traversal), `COMPATIBILITY.md` (baris Node
  global + Playwright DOM gate), `ARCHITECTURE.md` §3.33,
  `ROADMAP.md` (M29 DONE), `ENGINE_DECISIONS.md` §38.
  `DEVTOOLS_EVALUATION.md` dan `BIDI_EVALUATION.md` TIDAK
  disentuh (tidak ada perubahan protokol).
- `M29_PLAN.md` ini → DONE (status line di atas diperbarui
  setelah verifikasi parent, bukan oleh subagent).
- **JANGAN sentuh `~/MEMORY.md`.** Itu urusan parent.
- Jangan ubah ekspektasi tes lama tanpa komentar yang
  menjelaskan alasannya (pola M23).

## 7. Catatan untuk subagent

- Baca `crates/veyra-js/src/bindings.rs` sekitar `:506`
  (`prototype_for`), `:523` (`wrap_node`), `:717`
  (`build_node_proto`), `:1158` (`build_element_proto`),
  `:1382` (`build_document_proto`), `:2543`–`:2840`
  (konstruktor Event/CustomEvent + `install_globals`)
  SEBELUM menulis kode.
- Baca `docs/NODE_DISPATCH_EVALUATION.md` §7 (verifikasi
  M28 + catatan nomor baris ekstraksi) + §8 (gap list).
- Jalankan Gate 1 SEBELUM implementasi (baseline §4.1)
  dan simpan outputnya. Ingat jebakan M28: harness TIDAK
  me-rebuild binary — jalankan `cargo build` penuh
  sebelum gate, bukan `cargo build -p veyra-js` saja.
- Audit API atribut/traversal di `veyra-dom` DULU
  (iterasi atribut elemen, parent/child/sibling) —
  implementasi accessor harus memakai API yang sudah ada
  di sana, jangan reka struktur data baru.
- Log lengkap (stdout+stderr) tiap command verifikasi ke
  `~/workspace/m29-logs/` (buat direktorinya bila belum ada).
