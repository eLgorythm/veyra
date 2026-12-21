# MutationObserver Evaluation (M23)

Status: IN PROGRESS (implementasi + tes §4 + Gate 1/2/3 selesai;
baterai penuh ulang jalan — lihat §7).

El: "Gas M23 — MutationObserver" 05:40 WIB. Tujuan: `MutationObserver`
di engine supaya injected script Playwright bisa terpasang (ia
mengonstruksi `new MutationObserver(...)` saat startup — terbukti dari
`playwright-core` 1.65.0 `lib/coreBundle.js`) dan auto-waiting /
`page.screenshot()` tidak lagi gagal di titik itu.

## 1. Design

- **Modul baru `crates/veyra-js/src/observer.rs`** (Boa-free Rust):
  tipe record + registry + logika merging/filtering. `MutationKind`
  (`ChildList` | `Attributes` | `CharacterData`), `MutationRecord`,
  `ObserverOptions`, `ObserverState`, `MutationEvent`.
- **State di `HostState`** (`runtime.rs`): `observers:
  BTreeMap<u64, ObserverState>` (BTreeMap = urutan delivery
  deterministik menaik per id) + `next_observer_id` (mulai 1).
  Callback disimpan sebagai ref id di `__veyra_refs` (disiplin yang
  sama seperti listener/timer: JANGAN PERNAH simpan `JsValue` di
  `HostState` — hanya ref id / primitif). Objek observer juga
  disimpan di `__veyra_refs` di bawah `__mo_<id>` (tetap hidup +
  terjangkau argumen ke-2 callback); callback di `__cb_<ref_id>`.
- **Binding di `bindings.rs`**: constructor + `MutationRecord`
  construction + delivery. `ObserverData { id: u64 }` sebagai native
  data (seperti `NodeData`/`EventData`, `Trace` kosong). Method
  `observe`/`disconnect`/`takeRecords` di satu prototype bersama
  (`__mutation_observer_proto` di `__veyra_refs`), juga dipasang
  sebagai `MutationObserver.prototype` (dengan `constructor` menunjuk
  balik). Constructor dibangun dengan `FunctionObjectBuilder`
  (`.name("MutationObserver").length(1).constructor(true)`,
  meniru pola constructor `URL`).
- **Opsi `observe(target, options)`**: `childList`, `attributes`,
  `characterData`, `subtree`, `attributeOldValue`,
  `characterDataOldValue`, `attributeFilter` (array string).
  Validasi (spec): minimal satu dari `childList`/`attributes`/
  `characterData` harus true, kalau tidak → `TypeError`.
  `attributeOldValue`/`characterDataOldValue` tanpa tipe yang cocok
  → oldValue tidak direkam (bukan error). `attributeFilter` tanpa
  `attributes: true` → diabaikan. Target bukan Node → `TypeError`.
  Callback bukan callable → `TypeError` di konstruksi.
  Entri `attributeFilter` di-lower-case agar cocok dengan nama
  atribut Veyra yang tersimpan lower-case.
- **API**: `new MutationObserver(callback)`, `observe(target,
  options)`, `disconnect()` (mengosongkan antrean record + membuang
  semua registrasi — per spec), `takeRecords()` (mengembalikan
  record yang tertunda, mengosongkan antrean). Di build stub tanpa
  `js`, constructor ABSEN → `ReferenceError`, jujur.
- **Transient observer (WAJIB, bukan edge)**: node yang dilepas dari
  subtree yang diobservasi tetap diobservasi secara transient sampai
  record-nya terkirim (spec). Tanpanya, `removedNodes` pada observasi
  subtree salah.
- **Record merging (spec, observable)**: `queue a mutation record`
  menggabung — childList pada target yang sama dalam satu checkpoint:
  SATU record, `addedNodes`/`removedNodes` diakumulasi,
  `previousSibling`/`nextSibling` diperbarui ke yang terbaru;
  attributes pada target + nama yang sama: SATU record, `oldValue`
  = PERTAMA; characterData pada target yang sama: SATU record,
  `oldValue` pertama.
- **Delivery (microtask, TIDAK PERNAH sinkron)**: ketika record
  pertama masuk antrean observer tanpa delivery tertunda, enqueue
  SATU job (flag `delivery_scheduled`). Job jalan di `drain_jobs()`
  berikutnya (setelah script / timer selesai) — callback TIDAK
  PERNAH dipanggil sinkron di tengah mutasi. Job mengambil record
  observer + membersihkan transient + membersihkan flag SEBELUM
  memanggil callback (mutasi di dalam callback masuk ke delivery
  BERIKUTNYA, dan job baru di-enqueue kalau record baru datang
  setelah job jalan). Callback dipanggil sebagai
  `callback(records, observer)` dengan `this` = objek observer.
  Callback yang throw → dicatat sebagai script error (disiplin
  `drain_jobs` yang sudah ada), observer lain tetap terkirim (tiap
  observer punya job sendiri).

### Penyimpangan dari rencana: GenericJob, bukan NativeJob

Rencana (§1) berkata "delivery lewat `NativeJob` di `runtime.rs`".
Diverifikasi dari source Boa 0.22 (`boa_engine-0.22.0/src/job.rs`):
**TIDAK ADA `From<NativeJob> for Job`** — hanya `GenericJob`
(baris 784), `PromiseJob`, `TimeoutJob`, `IntervalJob`,
`NativeAsyncJob` yang mengonversi ke `Job`. Jadi delivery memakai
`GenericJob::new(closure, realm).into()` yang di-enqueue via
`ctx.enqueue_job(...)`, persis seperti implementasi `queueMicrotask`
yang sudah ada (bindings.rs:2017). Enqueue terjadi dari
`record_dom_mutation` di `bindings.rs` (yang memegang `&mut
Context`), bukan dari `runtime.rs`.

### Semantik `run_jobs` Boa 0.22 — diverifikasi dari source

`SimpleJobExecutor::run_jobs_async` (job.rs:945+) mengulang sampai
SEMUA antrean job kosong, jadi job yang di-enqueue selama callback
TETAP jalan dalam panggilan `drain_jobs()` yang sama (cocok dengan
semantik drain-until-empty microtask checkpoint HTML).
**Kritis:** kalau sebuah job mengembalikan `Err`, `run_jobs`
MENGOSONGKAN antrean dan langsung mengembalikan Err — job
berikutnya tidak pernah jalan. Jadi job delivery TIDAK BOLEH
mengembalikan `Err` (error callback ditangkap di dalam dan
didorong ke `errors_staging`, mengembalikan `Ok` — sama seperti
pola `queueMicrotask`). Konsekuensi untuk tes §4.16 (reentrancy):
asersi yang jujur adalah setelah SATU `drain_jobs()`, callback
dipanggil DUA KALI dengan record set yang DISJOINT (pertama = mutasi
awal, kedua = mutasi reentrant saja) — "checkpoint berikutnya" dalam
rencana berarti pemisahan record set, bukan panggilan drain kedua.

### Nuansa urutan single-await vs double-await

`SimpleJobExecutor` Boa menjalankan promise job SEBELUM generic job
dalam tiap iterasi, jadi dengan SATU await callback observer jalan
dalam drain yang sama TAPI SETELAH continuation await menyelesaikan
promise; dengan await KEDUA, callback sudah jalan sebelum fungsi
kembali. Dibuktikan tes §4.2b (`callback_runs_during_eval_awaited`):
script single-await settle `'done'` dan `__calls == 1` sesudahnya;
script double-await settle `1` (callback jalan sebelum fungsi
kembali). `evaluate_js` (tanpa await) TIDAK men-drain — delivery
observer terjadi di drain BERIKUTNYA (tick / evaluate berikutnya);
ini limitasi yang didokumentasikan, bukan klaim sinkron.

## 2. Tabel cakupan

| Fitur | Status | Catatan |
|---|---|---|
| `new MutationObserver(cb)` | ✅ | TypeError kalau cb bukan callable |
| `observe(target, options)` | ✅ | childList/attributes/characterData/subtree/attributeOldValue/characterDataOldValue/attributeFilter; validasi TypeError |
| `disconnect()` | ✅ | buang antrean + semua registrasi |
| `takeRecords()` | ✅ | kembalikan antrean, kosongkan |
| `MutationRecord` (plain object) | ✅ | type/target/addedNodes/removedNodes/previousSibling/nextSibling/attributeName/attributeNamespace/oldValue; `addedNodes`/`removedNodes` = JS Array (pakai `wrap_node_list`) |
| Record merging | ✅ | childList / attributes (oldValue pertama) / characterData |
| Transient observer | ✅ | node terlepas tetap diobservasi sampai delivery |
| Delivery microtask | ✅ | via GenericJob; tidak pernah sinkron |
| `CharacterData.data` setter | ✅ | text node saja (lihat §3) |
| `MutationObserver.prototype` + `instanceof` | ✅ | |
| Shadow DOM / `attachShadow` | ❌ | follow-up (lihat §8) |
| `document.createTreeWalker` / `NodeFilter` | ❌ | follow-up — yang dibutuhkan `MutationPoller` Puppeteer untuk shadow roots |
| `requestAnimationFrame` | ❌ | milestone sendiri |
| Attribute namespace | ❌ | `attributeNamespace` selalu `null` (Veyra tidak punya namespace) |
| `MutationRecord` sebagai constructor | ❌ | spec: interface, bukan constructor — record adalah plain object |

## 3. Sumber mutasi (§2 rencana — SATU-SATUNYA tempat perekaman)

`appendChild`, `insertBefore`, `removeChild`, `replaceChild`,
setter `textContent`, setter `innerHTML`, `setAttribute`,
`removeAttribute`, setter `document.title` (via `set_text_content`),
setter `CharacterData.data` (BARU). Parse awal TIDAK direkam (tidak
ada observer yang bisa ada sebelum script jalan). `Engine::navigate`
me-re-parse dokumen baru (runtime baru, observer mati). `cloneNode`
tidak direkam (salinan terlepas, bukan perubahan tree).

Aturan sibling di tiap call site: sibling SEBELUM removal / SESUDAH
insertion (spec). `appendChild`/`insertBefore` menangkap parent lama
+ sibling lama sebelum operasi (veyra-dom `append_child` detach dulu),
merekam removal dari parent lama bila ada (pindah dalam parent yang
sama = reorder → removal + addition merge jadi satu record), lalu
merekam addition dengan sibling pasca-insert (via
`veyra_dom::{previous_sibling, next_sibling}`). `removeChild`:
sibling sebelum removal. `replaceChild`: satu record merge
(added=[new], removed=[old]); child baru mengambil slot lama jadi
sibling dihitung ulang dari child baru setelah operasi; kasus
degenerate `new === old` (node berakhir terlepas) → `added` kosong,
record removal murni. Setter `textContent`/`innerHTML`: SATU record
merge, removed = semua child lama (urutan dokumen), added = text node
baru / child fragment, prev/next = null. `setAttribute`: old value
dibaca sebelum set; tidak ada record bila new == old (spec); nama
record adalah nama tersimpan (lower-case). `removeAttribute`: tidak
ada record bila atribut tidak ada. Setter `data` (text saja): tidak
ada record bila data tidak berubah.

Perubahan tanda tangan: `set_text_content` kini menerima
`state: &Rc<RefCell<HostState>>, ctx: &mut Context` dan merekam di
dalam (pemanggil: setter textContent, `set_document_title` — yang
tanda tangannya juga berubah jadi state+ctx). `clear_children`
mem-bypass `remove_child`, jadi perekaman harus eksplisit di
`set_text_content` (tangkap child lama sebelum clear).

**Deviasi yang didokumentasikan:**
- Setter `document.title` yang MEMBUAT `<title>` yang belum ada
  (membuat `<head>`/`<title>` via operasi DOM) TIDAK direkam.
- Accessor `data` hanya untuk text node: getter mengembalikan teks
  untuk `NodeKind::Text`, `undefined` untuk yang lain; setter no-op
  untuk non-text node. Comment mendapat `undefined` (spec akan
  memberi teks comment — deviasi terdokumentasi; rencana membatasi
  ke text node saja: "HANYA `data`").
- Bila beberapa registrasi satu observer cocok, registrasi PERTAMA
  yang memutuskan oldValue/filter.
- State observer tidak pernah di-GC sebelum dokumen mati (dokumen
  berumur pendek; dicatat sebagai limitasi).

## 4. Serialisasi hasil object BiDi (perbaikan lapisan BiDi, M23)

Gate 1 awalnya GAGAL: `evaluate returned a non-array: undefined`.
Akar masalah (diverifikasi dari puppeteer-core 25.16.0
`lib/puppeteer/bidi/Realm.js:120-175`): `page.evaluate(fn)` Puppeteer
memakai `script.callFunction` dengan `resultOwnership: 'none'` +
`serializationOptions: {}` dan men-deserialisasi `result.result`
secara inline. Lapisan BiDi Veyra memetakan SETIAP object ke
RemoteObject handle-only (`{"type":"object"}` / +handle), tidak pernah
`value` inline — jadi Puppeteer membaca `undefined`. M22 tidak pernah
kena ini: semua gate-nya hanya mengembalikan primitif (`1+1`, title).
**Klaim evaluasi M22 "no object introspection" kini DIGANTIKAN untuk
BiDi** (lihat juga `BIDI_EVALUATION.md` §8).

Perbaikan (lapisan BiDi saja — CDP tidak disentuh):
- `veyra-js`: `serde_json = "1"` ditambahkan ke deps;
  `BoaRuntime::serialize_object(id, max_depth) ->
  Option<serde_json::Value>` + privat `serialize_value` /
  `serialize_object_value` (runtime.rs). Aturan walk: hanya nilai
  berbentuk JSON yang ter-serialisasi — `undefined`/angka non-finite
  → `null` (seperti `JSON.stringify`); boolean/angka/string; array
  (via `JsArray::from_object` + `length`, baca per indeks); object
  BIASA SAJA (prototype adalah `Object.prototype` realm via
  `context.intrinsics().constructors().object().prototype()`, atau
  null untuk `Object.create(null)` — Date/RegExp/Map/Set/Error/
  wrapper DOM gagal walk alih-alih ter-serialisasi sebagai `{}`
  yang menyesatkan); callable gagal; semua own string key disertakan
  (key `Index` numerik → string desimal; key symbol dilewati;
  **enumerabilitas TIDAK difilter** — Boa 0.22 tidak mengekspos
  query descriptor publik; untuk object literal ini sama persis
  dengan `JSON.stringify`); getter yang throw menggagalkan seluruh
  walk. Batas: depth efektif = `min(diminta, 512)`
  (`SERIALIZE_MAX_DEPTH`), budget node 100.000
  (`SERIALIZE_MAX_NODES`) — menghentikan cycle dan sparse array
  yang hostile (sparse array panjang 4-miliar berhenti di budget
  alih-alih men-walk hole).
  Trait: `JsRuntime::serialize_object` default mengembalikan `None`;
  override js mendelegasikan ke method inherent dengan override
  trait-impl yang di-gate `#[cfg(feature = "js")]` (menghindari
  jebakan rekursi laten yang sama seperti `call_function_on` —
  lihat §6 butir 3).
- `veyra-engine-api`: `serde_json = "1"` ditambahkan;
  `Engine::serialize_object(id, max_depth) ->
  Option<serde_json::Value>` (meniru `call_function_on`, memanggil
  `self.after_js()` sesudahnya karena getter bisa bermutasi).
- `veyra-devtools` (actor, aditif saja — CDP tidak pernah
  mengirimnya): `EngineCommand::SerializeObject { target_id, id,
  max_depth, reply: oneshot::Sender<Option<serde_json::Value>> }`,
  `EngineActor::serialize_object(...) -> Option<Option<Value>>`,
  arm dispatch, helper `serialize_object_tab` (pindah tab,
  mengembalikan None bila target hilang).
- `veyra-bidi` dispatch.rs: `check_serialization_options` DIGANTI
  `parse_serialization_options(params) -> Result<Option<u32>,
  BidiError>` (mem-parse `maxObjectDepth` yang nyata; menerima +
  mengabaikan `maxDomDepth`/`includeShadowTree` — Veyra tidak pernah
  men-serialisasi node DOM inline; tetap menolak field `serialization`
  yang bukan `"idOnly"` dengan `unsupported operation`, pesan
  diperbaiki kata-katanya); `json_to_remote_value` baru (tree JSON →
  BiDi RemoteValue: array `{"type":"array","value":[...]}`,
  object `{"type":"object","value":[[key, value],...]}`);
  `maybe_serialize_result` baru (async: depth `Some(0)` → None,
  alias handle-only — benar untuk `evaluateHandle` Puppeteer yang
  mengirim `maxObjectDepth: 0`; `None` = default tak berbatas per
  spec; menempelkan `handle` saat `ownership_root`);
  `js_value_to_remote_value` dan `evaluate_outcome_to_result` kini
  menerima `serialized: Option<Value>`; di-wire ke `script_evaluate`
  DAN `script_call_function` (serialisasi hanya bila outcome adalah
  `JsValue::Object`). Fallback bila serialisasi mengembalikan None =
  perilaku handle-only M22, tidak berubah. Primitif byte-identik.

Tes baru `crates/veyra-js/tests/object_serialization.rs`, **11/11
LOLOS** (`#![cfg(feature = "js")]`): round-trip object/array biasa;
undefined/non-finite → null; key numerik sebagai string; nilai
function gagal; node DOM gagal; Date/RegExp/Map/Set gagal; depth 0
→ None; batas depth memotong nilai bersarang; object siklik
berhenti (mengembalikan None); getter yang throw gagal; id basi →
None. Run pertama 9/11 — 2 kegagalan hanya ekspektasi tes
(`serde_json::Number::from_f64(1.0)` adalah `Number(1.0)`, TIDAK
sama dengan `Number(1)` dari `json!(1)`; ekspektasi diubah ke
literal `1.0` dengan komentar).

**Tes integrasi raw-WS** (`crates/veyra-bidi/tests/integration.rs`,
sesuai rencana langkah 2): `script_evaluate_mapping` diperbarui —
asersi lama M22 "object result has no fabricated value" DIGANTI
asersi nilai ter-serialisasi (perubahan perilaku yang disengaja +
terdokumentasi, bukan regresi yang disembunyikan: perilaku lama
adalah limitasi jujur M22, kini digantikan serialisasi nyata).
`script_call_function_round_trips_a_handle` diperluas dengan kasus
fungsi yang mengembalikan object (`{a: 1, b: [true, 'x']}`) →
`value` inline diassert. Kedua tes lolos.

## 5. Hasil klien nyata (Fase 3)

### 5.1 Gate 1 — Puppeteer-core 25.16.0 ✅ PASS

`crates/veyra-bidi/tests/client/puppeteer-test-mo.mjs` (pola
`puppeteer-test-bidi.mjs`: spawn debug `veyra bidi --port 0`, parse
ws URL, fixture HTTP lokal). Evaluate async memasang observer,
bermutasi (appendChild div#new, setAttribute id a→a2, setAttribute
data-x pada #b, textContent pada #b), await dua microtask, dan
mengembalikan **4 record** dengan bentuk yang diassert (childList/
BODY/DIV, attributes id old 'a', attributes data-x old null,
childList/P added #text removed 1).
Hasil: **`{"ok":true,"records":4}` exit 0.**
Run pertama GAGAL (`evaluate returned a non-array: undefined`) —
diperbaiki oleh serialisasi object BiDi §4 (bukan oleh perubahan
observer).

### 5.2 Gate 2 — Playwright-core 1.65.0 `page.screenshot()` 🔴 RED (gap berikutnya bernama)

`crates/veyra-devtools/tests/client/playwright-screenshot-mo.mjs`
(pola `playwright-test.mjs`: connectOverCDP, goto fixture,
`page.screenshot()`, PNG magic + length > 1000).
Hasil: `FAIL flow: page.screenshot: TypeError: not a callable
function (<devtools>:8640:11)` dengan stack
`at <main> (<devtools>:8221:33)` /
`at InjectedScript (<devtools>:7143:47)` /
`at <main> (<devtools>:8639:16)` /
`at <main> (<devtools>:8640:11)`.

**Ini BUKAN lagi error MutationObserver** — injected script sudah
melewati konstruksi `new MutationObserver(...)` (tidak ada
ReferenceError). Per rencana §5 ini dapat diterima BILA error
menyebut API berikutnya yang jelas hilang — dan itu teridentifikasi:

**Gap berikutnya: `window.addEventListener` /
`window.removeEventListener` TIDAK diimplementasikan.**
`document.addEventListener` ada (function), tapi
`window.addEventListener` = `undefined` (diverifikasi langsung
via `veyra js`: `addEventListener:undefined`,
`document.addEventListener:function`,
`removeEventListener:undefined`).

Bukti ujung-ke-ujung: sumber injected script persis yang dievaluasi
Playwright dirakit (library `source5` = 8.634 baris dari
`coreBundle.js` + wrapper `` `(() => { ${globalsSnapshot} const
module = {}; ${source5} return new
(module.exports.InjectedScript())(globalThis, {...});})();` `` —
`globalsSnapshot` kosong untuk Chromium/CDP karena
`noUtilityWorld()` falsy) dan dijalankan lewat `veyra js`:
error IDENTIK, geser tepat 1 baris (wrapper `<script>`):
`script error: script:0: TypeError: not a callable function
(script:0:8641:11)` / `at <main> (script:0:8222:33)` /
`at InjectedScript (script:0:7144:47)` — baris 8221/8222 adalah
`this.window.addEventListener(customEventName, handleCustomEvent);`
di dalam constructor InjectedScript. Jadi observer bekerja di dalam
script Playwright asli; yang mati adalah pemanggilan
`window.addEventListener` pertama.

Mekanisme permukaan error: `page.screenshot()` memanggil
`injectedScript()` yang secara lazy mengevaluasi seluruh source
injected script via `rawEvaluateHandle` — constructor throw di sana
yang dilaporkan sebagai error screenshot.

Setelah `window.addEventListener` ada, blocker berikutnya dalam
antrean adalah `Page.getLayoutMetrics` (gap M21 yang diketahui —
`takeScreenshot` memanggilnya sebelum `captureScreenshot`).
Keduanya dicatat sebagai gap berikutnya (lihat §8); M23 TIDAK
diperluas untuk mengejarnya — M23 tetap DONE atas Gate 1 + §4.

### 5.3 Gate 3 — overhead delivery (pengukuran, bukan gate)

1000×… sebenarnya 10.000× `appendChild` dengan observer aktif vs
tanpa, median 7, binary release, runtime fresh per run (tes
sementara `mo_bench_tmp.rs`, dihapus sesudah pengukuran):
**tanpa observer 2071,59 ms vs dengan observer 2101,57 ms —
rasio 1,01×.** Overhead observer ~1,4% (~3 µs/append), jauh di
bawah ambang catatan 2×. (Angka absolut didominasi loop JS +
operasi DOM sendiri.) 10.000 append menghasilkan tepat 1 delivery
— merging bekerja pada skala.

## 6. Bugs found & fixed

1. **E0308 bindings.rs:2171** — `observe_option_bool` memetakan
   error get via `boa_error_to_js` (host JsError) ke slot BoaError;
   perbaikan = `type_error(format!(...))`.
2. **E0599 bindings.rs:2430** — `JsFunction` tidak punya
   `as_object`; perbaikan = `BoaValue::from(ctor.clone()).as_object()`
   dalam `if let Some`.
3. **(3)(4) E0382 removeChild/replaceChild** — `removed` dipindah
   ke `vec![removed]` lalu dipakai di `wrap_node`; perbaikan =
   `vec![removed.clone()]` di keduanya.
4. **(5) E0597 getter `data`** — `node.borrow()` sementara di
   posisi tail match; perbaikan = `let borrowed = node.borrow();`
   (pola biasa file ini).
5. **(6)(7) E0716 observer.rs:194,222** —
   `state.borrow_mut().observers.get_mut(&id)` sementara ter-drop
   saat masih dipinjam; perbaikan = bind borrow dulu
   (`let mut borrowed = state.borrow_mut();`).
6. **Warning build stub (no-`js`)**: `observer.rs` dead code saat
   `js` mati (satu-satunya pemanggil ada di `bindings.rs` yang
   di-gate js). Perbaikan: `mod observer;` di-gate
   `#[cfg(feature = "js")]` di `lib.rs`, dan dua field `HostState`
   (`observers`, `next_observer_id`) di-gate `#[cfg(feature =
   "js")]` di `runtime.rs` (struct + impl `Default`, mengikuti pola
   `refs` yang sudah ada). Sesudah perbaikan: build stub = 4
   warning, semuanya pre-existing (loader.rs unused import ×2,
   runtime.rs stub `unconditional_recursion` ×2 untuk
   `eval_awaited`/`call_function_on`); build default = 0 warning;
   tes MO tetap 29/29.
7. **BUG LATEN PRE-EXISTING, TIDAK DIPERBAIKI (flag untuk
   keputusan parent)**: di build stub (no-`js`), trait impl
   `BoaRuntime::call_function_on(self,...)` (runtime.rs:1297)
   tidak punya inherent stub method untuk di-resolve (hanya trait
   default di :190 dan inherent js di :621), jadi ia me-resolve ke
   method trait itu sendiri → **rekursi tak berujung → stack
   overflow bila pernah dipanggil** di build no-js (mis. CDP
   `Runtime.callFunctionOn` dengan runtime stub). Delegasi
   `serialize_object` M23 ditulis untuk MENGHINDARI jebakan yang
   sama: override trait-impl-nya di-gate `#[cfg(feature = "js")]`,
   jadi build stub memakai trait default (`None`). Perbaikan yang
   sama (satu baris cfg-gate; perubahan perilaku hanya di build
   no-js, yang hari ini crash) diserahkan ke parent.
8. **Gate 1 — object result tanpa `value` inline** (lihat §4):
   Puppeteer `page.evaluate` butuh serialisasi object; diperbaiki
   di lapisan BiDi (bukan observer).
9. **Tes `script_evaluate_mapping` (M22) — ekspektasi diperbarui
   dengan sengaja** (lihat §4): asersi "no fabricated value"
   mengunci limitasi M22; perilaku baru adalah serialisasi nyata
   per spec.

## 7. Tests & verifikasi

Tes Rust baru (§4 rencana), `crates/veyra-js/tests/mutation_observer.rs`,
**29/29 LOLOS** (`#![cfg(feature = "js")]`; memakai
`BoaRuntime::new(&parse_document(HTML).document)`, pola dari
`crates/veyra-cli/src/js_fuzz.rs:270`; tidak butuh dev-dependency
baru — `veyra-html` sudah dependency reguler veyra-js):
(1) record childList appendChild (type/target/addedNodes/prev/next/
null); (2) callback TIDAK sinkron, jalan setelah `drain_jobs`;
(2b) **`callback_runs_during_eval_awaited` — bukti §1**: script
single-await settle `'done'` dan `__calls == 1` sesudahnya;
script double-await settle `1` (callback jalan sebelum fungsi
kembali); (3) record removeChild; (4a) record merge replaceChild;
(4b) posisi insertBefore; (5) record merge setter textContent +
perubahan teks nyata; (5b) nilai kosong + tanpa child lama → tanpa
record; (6) record merge setter innerHTML (2 span masuk, 2 child
lama keluar); (7a) setAttribute tanpa oldValue → null; (7b) dengan
attributeOldValue → old value; (7c) nilai sama → tanpa record;
(7d) removeAttribute + oldValue; (7e) attributeFilter; (7f)
attributes:false → tanpa record; (8) characterData via setter
`data` + oldValue, dan `textContent` mencerminkan perubahan; (8b)
characterData tanpa opsi oldValue → null; (9a) subtree mencapai
descendant; (9b) tanpa subtree mengabaikan descendant; (10)
takeRecords mengembalikan pending + mengosongkan antrean, callback
kemudian tidak mendapat apa-apa; (11) disconnect membuang antrean
+ menghentikan delivery berikutnya; (12) dua observer target sama
keduanya terkirim; satu observer dua target → SATU delivery dengan
2 record; (13) transient observer setelah detach (record removal +
record inner keduanya terkirim); (14) TypeError validasi (callback
non-callable, callback tanpa arg, opsi `{}`, target non-Node, opsi
non-object); (15) callback yang throw → script error tercatat
(`rt.script_errors()` mengandung "boom"), observer lain tetap
terkirim; (16) reentrancy — SATU `drain_jobs()` → pemanggilan
`[1,1]` (record set disjoint, Boa drain sampai kosong); (17a)
merging dua appendChild → SATU record dengan 2 added; (17b) merging
dua setAttribute → SATU record, oldValue = PERTAMA (`"a"`); plus
tes wiring prototype (`typeof MutationObserver === 'function'`,
method prototype ada, `instanceof` true, `MutationRecord`
undefined sebagai constructor). Run pertama 28/29 — satu kegagalan
adalah BUG TES (observer script pertama masih terdaftar di runtime
yang sama menghitung mutasi script kedua; diperbaiki dengan runtime
fresh untuk bagian double-await). Final: **29/29**.
`cargo test -p veyra-js`: 56 lib + 29 MO + 1 test262 = 86, semua lolos
(sebelum serialisasi; sesudahnya 97 incl. 11 tes serialisasi).

## 7. Tests & verifikasi (baterai penuh, 2026-11-08, run subagent)

- **Default: 546/546, exit 0, 0 warning** (baseline 506 + 29 tes MO +
  11 tes serialisasi). Log `~/workspace/m23-logs/default3.log`.
- **Real-text: 566/566, exit 0** (526 + 40); 2 baris warning = 1
  pre-existing `unused_mut` paint `tests/raster.rs:241` (sama
  seperti M21/M22). Log `realtext4.log`.
- **No-default (invokasi workspace): 546/546, exit 0**; 16 baris
  warning = pre-existing dead code helper fuzz `veyra-cli`
  (`image_fuzz.rs`, `resource_fuzz.rs`), sama seperti M22.
  Invokasi ini TIDAK benar-benar mematikan `js` (feature unification
  lewat dependen) — tes MO 29 ikut jalan di dalamnya. Log
  `nodefault2.log`. Check stub per-package
  (`cargo test -p veyra-js --no-default-features`): exit 0, lib 7
  stub test lolos, binary MO 0 tes (gate `cfg(feature = "js")`
  bekerja); sesudah gating §6 butir 6: 4 warning, semua
  pre-existing.
- **Paint real-text: 40/40.** Log `paint3.log`.
- **`veyra-bidi`: 13 unit + 15 integrasi = 28/28.**
  **`veyra-devtools`: 5 unit + 12 integrasi = 17/17** (CDP M21
  tidak berubah).
- **M11 hash byte-identik**: `m11_style_hashes_unchanged` +
  `m11_geometry_hashes_unchanged` ok.
- **Layout-fuzz release: 2000/2000, 0 panic**, iterasi terlambat
  8116 µs (#985). Log `fuzz3.log`.
- **Gate 1 (Puppeteer) diulang dengan binary final:
  `{"ok":true,"records":4}` exit 0. Gate 2 (Playwright screenshot)
  diulang dengan binary final: RED yang sama,
  `TypeError: not a callable function (<devtools>:8640:11)`.**

## 8. Gap analysis — sesudah M23

M23 menutup baris "no `MutationObserver`" di `JS_EVALUATION.md` §8.
Jalan menuju kompatibilitas penuh dengan skrip Playwright
standar/umum (target jangka panjang El, 04:33 WIB 2026-11-08)
kini terblokir oleh, berurutan:

1. **`window.addEventListener` / `window.removeEventListener`**
   (EventTarget pada window) — blocker langsung `page.screenshot()`
   via InjectedScript (Gate 2 §5.2). `document.addEventListener`
   sudah ada; window belum. Milestone kecil, terisolasi.
2. **`Page.getLayoutMetrics`** (CDP) — `takeScreenshot` memanggilnya
   sebelum `captureScreenshot`; gap M21 yang diketahui.
3. **`document.createTreeWalker` / `NodeFilter`** — yang dibutuhkan
   `MutationPoller` Puppeteer untuk shadow roots; kandidat
   milestone berikutnya (Gate 1 M23 sengaja memakai direct
   `evaluate`, BUKAN `waitForFunction` `polling: 'mutation'`).
4. **`requestAnimationFrame`** — polling default
   `waitForSelector` Puppeteer/Playwright adalah `'raf'`.
5. **Input** (click/fill/type/keyboard/mouse), **network events**,
   **`browser.createUserContext`** — dari analisis gap M22 §9,
   belum berubah.

## 9. Verifikasi mandiri parent + drive-by fix (2026-11-08)

Baterai penuh diulang sendiri (bukan angka subagent): default
**546/546** exit 0, 0 warning; real-text **566/566**; no-default
**546/546**; paint real-text **40/40**; bidi **28/28**; M11 hash
byte-identik (kedua tes ok). Gate 1 diulang sendiri:
`{"ok":true,"records":4}` exit 0. Gate 2 diulang sendiri: RED,
`FAIL flow: page.screenshot: TypeError: not a callable function
(<devtools>:8640:11)` exit 1 — sama persis. Layout-fuzz release
diulang sendiri: **2000/2000, 0 panic** (terlambat 617 µs #1381).
Smoke CDP sendiri (raw-WS, `Runtime.evaluate` awaitPromise):
observer + mutasi + drain → callback terpanggil,
`1|childList,attributes` (pola double-await, sama seperti Gate 1).
Dua nuansa delivery terkonfirmasi empiris, bukan bug: (a) single
`await Promise.resolve()` membaca stale — job promise jalan
sebelum job observer per iterasi Boa, jadi callback belum jalan
saat continuation membaca; (b) tanpa `subtree:true`, perubahan
atribut pada turunan benar tidak dilaporkan (smoke tanpa subtree
mengembalikan `1|childList` — sesuai spek).

**Drive-by fix (di luar M23, ditemukan saat verifikasi):** di build
stub (no-`js`), delegasi `eval_awaited` / `call_function_on` di
`impl JsRuntime for BoaRuntime` (runtime.rs) merekursi tanpa batas
→ stack overflow bila dipanggil (tidak ada inherent stub method,
path me-resolve ke trait method itu sendiri). Dibuktikan dulu
dengan tes baru (`tests/stub_runtime_errors.rs`):
`thread ... has overflowed its stack, fatal runtime error: stack
overflow, aborting`. Diperbaiki dengan 2 cfg-gate
`#[cfg(feature = "js")]` (pola sama seperti `serialize_object`
M23) + tes regresi **2/2** lolos; suite stub veyra-js penuh
**9/9**; default workspace diulang pasca-fix **546/546**, 0
warning, M11 hash utuh (build `js` tidak berubah).

**Temuan tentang run no-default:** run workspace
`--no-default-features` TIDAK menguji build stub — unifikasi
fitur Cargo menyalakan `veyra-js/js` lagi lewat dependensi path
polos `veyra-bidi` / `veyra-devtools` → `veyra-engine-api`
(default features). Angka "no-default 546/546" adalah build `js`
dengan default features lain dimatikan, bukan stub. Cek stub yang
benar: `cargo test -p veyra-js --no-default-features` (9/9
pasca-fix). Jangan klaim run no-default workspace sebagai
verifikasi stub.

**Catatan M32 (bukan tulis ulang sejarah §9 di atas):**
nuansa delivery di §9 — "callback MO hanya terlihat sesudah
double-await di evaluate berikutnya" — TIDAK LAGI BERLAKU
di bawah server automation sesudah M32. Loop engine thread
kini memanggil `engine.tick_js` tiap 10 ms (`recv_timeout`),
dan `BoaRuntime::tick` memanggil `drain_jobs()`, jadi
callback MutationObserver jalan dalam ~1 interval tick
sesudah mutasi, TANPA client mengirim evaluate. Di luar
server (CLI `veyra js`, tests) perilaku lama tetap berlaku:
waktu didorong manual. Lihat
`docs/TIMER_TICK_EVALUATION.md` §2.3.
