# Evaluasi Milestone 31 — `Runtime.getProperties` melaporkan `enumerable`

## 1. Ringkasan

M31 menutup gap yang menghentikan Gate 1 Playwright DOM di M30
(`$$ li: expected 3, got 0`): CDP `Runtime.getProperties` kini
mengirim field `enumerable` yang JUJUR pada tiap properti —
sumber kebenarannya adalah `Object.keys` dari mesin JS sendiri
(Boa 0.22), bukan tebakan Rust. `$$` kini lolos; Gate 1
berhenti di langkah berikutnya yang bernama jelas
(`waitForSelector('#late')` timeout — timer JS tidak pernah
di-tick saat client CDP menunggu, §5 + §8).

**Yang berubah (hanya `veyra-js` + `veyra-devtools`, 0 perubahan
`dom`/`layout`/`css`/`bidi` — mtime-check):**
- `ObjectProperty` mendapat field `enumerable: bool`
  (runtime.rs:86); threading runtime → engine → actor → arm
  server tidak butuh perubahan signature (struct yang sama
  diangkut lewat `EngineCommand::GetProperties`).
- Helper baru `BoaRuntime::enumerable_keys` (runtime.rs): satu
  panggilan `Object.keys` native per objek (per link prototype
  bila `ownProperties: false`), lewat konstruktor `Object`
  INTRINSIK realm (bukan `globalThis.Object` yang bisa
  di-shadow page) — tanpa `eval`, tanpa memanggil getter.
- Arm server `Runtime.getProperties` kini mengirim
  `"enumerable"` per properti; komentar M27 yang lama
  ("Enumerability is NOT reported…") diperbarui.
- 2 unit test Rust baru (`enumerable_keys_*`, di
  `runtime.rs`), 7 tes integrasi baru
  (`get_properties_enumerable_*`), 1 tes lama diperluas
  (`runtime_get_properties_array`: indeks enumerable true,
  `length` false). Gate 2 baru
  `cdp-get-properties-enumerable.mjs`: HIJAU.

## 2. Desain + kontrak

### 2.1 Kenapa `Object.keys`, bukan query deskriptor

Boa 0.22 TIDAK punya query deskriptor publik — diverifikasi
dari source (bukan ingatan): `PropertyDescriptor` ada
(`src/property/mod.rs:52`, accessor `enumerable()` :132),
tapi satu-satunya jalan mendapatkannya dari sebuah `JsObject`
adalah `__get_own_property__`
(`src/object/internal_methods/mod.rs:198`), yang
dideklarasikan **`pub(crate)`** — tidak bisa diakses dari
crate Veyra. `ordinary_get_own_property` (:619) juga
`pub(crate)`. Fork/patch/vendor Boa ditolak (di luar scope).

`Object.keys` adalah jawaban mesinnya sendiri: ia
mengembalikan PERSIS enumerable string keys milik sebuah
objek — tanpa memanggil getter, tanpa butuh deskriptor
(Boa: `src/builtins/object/mod.rs:106`, static method
`keys`).

### 2.2 Mekanisme pemanggilan — (b) native call, via intrinsik

Dua kandidat di plan §1.4; yang dipilih adalah **(b)
panggil builtin secara native**, dengan satu penguatan:
bukan lewat `globalObject().get("Object")` (pola
`promise_static` di bindings.rs), melainkan lewat
konstruktor `Object` INTRINSIK realm —
`self.context.intrinsics().constructors().object().constructor()`
(`StandardConstructor::constructor()` mengembalikan
`JsObject`, intrinsics.rs:119). Alasan: page code bisa
menimpa `globalThis.Object` / `Object.keys`; intrinsik
tidak bisa di-shadow. Panggilannya plain native
(`JsObject::call`, operations.rs:429) — tanpa `eval`, tanpa
parsing source, tanpa menyentuh global page.

```rust
fn enumerable_keys(&mut self, obj: &JsObject)
    -> Result<HashSet<String>, JsError>
```

Hasil `Object.keys` (array JS string) dibaca dengan
mekanisme yang SUDAH ADA (pola `serialize_object_value`):
`JsArray::from_object` + `length` + `get(i)`. Nama Index
(`"0"`) vs String cocok dengan konversi nama di
`object_properties` (Index → desimal) — satu sumber
kebenaran untuk nama.

### 2.3 Di mana dipakai

Di dalam loop `object_properties` (runtime.rs:935), sekali
per link, SEBELUM loop key link itu:

```rust
let enumerable = self.enumerable_keys(&obj)?;
// ... per key:
enumerable: enumerable.contains(&name)
```

- Bila `Object.keys` gagal (misal Proxy yang `ownKeys`
  trap-nya throw) → seluruh call gagal dengan error yang
  sama polanya seperti getter yang throw — JANGAN fallback
  ke "semua true" (fallback diam-diam itu bohong).
- Getter TIDAK dipanggil oleh langkah ini (`Object.keys`
  tidak memanggil getter). Nilai properti tetap dibaca
  lewat `obj.get` seperti M27 — perilaku lama yang terpisah.
- `ownProperties: false` (walk prototype): enumerability
  dihitung PER LINK (`Object.keys` tiap link); own menang
  bila nama bentrok (aturan yang sama dengan walk sekarang).

### 2.4 Kenapa blanket-`true` ditolak

Menandai semua properti `enumerable: true` AKAN membuat
Gate 1 hijau — driver `queryAll` membuang hasil
`asElement() == null`, jadi `length` (number) yang lolos
filter pun akan di-dispose dan `$$` tetap mengembalikan
3 elemen — TAPI itu bohong (di JS asli `length`
non-enumerable) dan meracuni semua client yang membaca
enumerability dengan benar. **M31 yang blanket-true =
GAGAL, walau gate hijau.** Tes §3 membuktikan
kejujurannya, bukan cuma gate-nya: `length` → `false`,
`defineProperty` non-enumerable → `false`, inherited
non-enumerable → `false`.

### 2.5 Perilaku Chrome yang ditiru (dan yang tidak)

- `enumerable` dilaporkan per properti, sesuai semantik
  JS standar (indeks array true, `length` false,
  `defineProperty` sesuai flagnya, inherited sesuai
  prototypenya). Ini cocok dengan Chrome.
- `writable` / `configurable` TIDAK dilaporkan (Chrome
  mengirim ketiganya) — mendapatkannya butuh
  `getOwnPropertyDescriptor` per key, mekanisme kedua
  bukan `Object.keys`. Deviasi terdokumentasi; milestone
  terpisah bila ada client yang butuh.

## 3. Tes Rust (7 baru + 1 diperluas + 2 unit, `integration.rs` + `runtime.rs`)

### 3.1 Diperluas: `runtime_get_properties_array` (M27)

- Indeks `"0"`,`"1"`,`"2"` → `enumerable == true` +
  `subtype == "node"` (tetap).
- `"length"` → `enumerable == false` — asersi yang
  membedakan implementasi jujur dari blanket-true.

### 3.2 Baru: `get_properties_enumerable_*` (7, integration.rs)

1. **plain_object:** `({a: 1, b: "x"})` → `a`/`b`
   enumerable true.
2. **non_enumerable_define_property:** `visible` true,
   `hidden` (defineProperty enumerable:false) false —
   BUKTI bukan blanket-true.
3. **array:** `([10, 20])` → indeks true, `length` false.
4. **inherited_enumerable:** `F.prototype.inherited = 1`,
   `o.own = 2`; ownProperties:false → `own` true,
   `inherited` true; ownProperties:true → `inherited`
   TIDAK ADA.
5. **inherited_non_enumerable:** `Object.create(p)` dengan
   `secret` non-enumerable di `p`; ownProperties:false →
   `secret` false, `x` true — BUKTI per-link, bukan
   "semua inherited true".
6. **getter:** accessor `g` (enumerable:true) → enumerable
   true + nilai terbaca 1. Tes ini TIDAK meng-assert
   `called == false` sesudah getProperties — dan itu
   disengaja: LANGKAH PEMBACAAN NILAI (M27, `obj.get`)
   memanggil getter, jadi `called` menjadi true lewat
   jalur itu; asersi CDP-level `called == false` tidak
   akan pernah bisa memisahkan kedua langkah. Pemisahan
   itu dibuktikan di level Rust (§3.3). Tes ini
   meng-assert `called == true` sesudah call — mendokumentasi
   perilaku M27 dan membuktikan setup getter-nya tidak
   vakum (getter benar-benar ada dan terpanggil lewat
   jalur nilai).
7. **node_properties:** `document.body` ownProperties:true
   → call sukses, semua properti membawa `enumerable`
   bool (body tidak punya own properties — DOM wrapper
   tidak membawa own key); `querySelectorAll('li')`
   ownProperties:false → indeks tetap `subtype: "node"` +
   enumerable true, `length` false, inherited
   `Array.prototype.map` false.

### 3.3 Baru: unit test Rust (2, `runtime.rs` `mod tests`)

- **enumerable_keys_does_not_invoke_getters:** memanggil
  helper `enumerable_keys` LANGSUNG pada objek dengan
  getter penghitung (`called` flag via
  `globalThis.__m31_called`) — `g` + `plain` terdaftar,
  `hidden` (non-enumerable) tidak, dan `called` tetap
  `false` sesudahnya. Ini bukti pemisahan langkah
  enumerable vs langkah baca-nilai.
- **enumerable_keys_array_lists_indices_not_length:**
  `[10, 20, 30]` → `{"0","1","2"}`, tanpa `length`.

## 4. Deviasi + batas (dicatat, bukan disembunyikan)

- **`writable` / `configurable` TIDAK dilaporkan** (Chrome
  mengirim ketiganya). Butuh mekanisme kedua
  (`getOwnPropertyDescriptor` per key); milestone terpisah.
- **Inherited walk pada DOM node gagal (pre-existing M27,
  TIDAK diubah M31):** `document.body` getProperties
  dengan `ownProperties: false` → error
  `TypeError: method called on a non-DOM object (native)`.
  Penyebab: walk membaca nilai accessor prototype
  (`tagName`, dll.) dengan `this` = objek prototype —
  yang tidak punya `NodeData` — getter throw, dan seluruh
  call gagal (perilaku M27 yang terdokumentasi: "a throwing
  getter fails the whole call"). Langkah `enumerable_keys`
  TIDAK memanggil getter dan bukan penyebabnya
  (diveifikasi: `Object.keys` pada prototype object polos
  tidak throw; throw datang dari `obj.get` baca-nilai).
  `ownProperties: true` pada node bekerja (hasil `[]` —
  wrapper tidak punya own key). Bila ada client yang butuh
  inherited properties node, itu milestone terpisah.
- **`Object.keys` pada Proxy yang throw** → seluruh call
  gagal (bukan fallback). Belum ada tes untuk ini (Proxy
  belum dipakai di fixture manapun); perilaku dicatat.
- Perilaku lain `getProperties` tidak berubah: daftar
  nama, nilai, `subtype: "node"`, error objectId basi,
  `accessorPropertiesOnly` accepted-ignored.

## 5. Real-client results

### Baseline (sebelum implementasi)

Gate 1 (`playwright-dom-mo.mjs`, `timeout 90`, sesudah
`cargo build` penuh), log
`~/workspace/m31-logs/gate1-baseline.txt`:

```
[playwright-dom-mo] $ + textContent OK
FAIL $$ li: expected 3, got 0
```

Exit 1, ~6 detik — BUKAN hang (persis keadaan M30).
Tidak ada server tertinggal.

### Gate 1 — Playwright DOM (`playwright-dom-mo.mjs`): `$$` HIJAU, berhenti di `waitForSelector`

```
[playwright-dom-mo] $ + textContent OK
[playwright-dom-mo] $$ count OK
FAIL flow: page.waitForSelector: Timeout 5000ms exceeded.
Call log:
  - waiting for locator('#late') to be visible
```

Exit 1, ~9 detik. **`$$` RESMI TERTUTUP** — M31
membuktikan langkahnya. Gate 1 berhenti di langkah
berikutnya yang bernama jelas (per plan §4.3, M31 tetap
DONE — JANGAN dikejar di M31).

**Akar `waitForSelector` (diselidiki subagent dengan probe
raw CDP, log `/tmp/m31-v-probe-late.txt`, script probe
dihapus sesudahnya):**

1. Fixture menambahkan `#late` lewat
   `setTimeout(..., 300)`. Probe: sesudah `Page.navigate`,
   `document.getElementById('late')` → `false`; sesudah
   **1.500 ms wall-clock** (jauh lewat 300 ms) → **MASIH
   `false`**; evaluate tambahan pun tidak mengubahnya.
   **Timer JS tidak pernah di-tick saat client CDP
   menunggu.**
2. `Engine::tick_js` ADA (engine-api lib.rs:595) tapi
   TIDAK ADA SATU PUN pemanggil di `veyra-devtools`
   (grep `tick` di `crates/veyra-devtools/src/` → 0 hit)
   — dan evaluate pun tidak men-tick. Jadi callback
   `setTimeout` tidak pernah jalan, `#late` tidak pernah
   masuk DOM, dan driver Playwright me-retry selama 5
   detik lalu timeout.
3. Mekanisme polling Playwright sendiri BUKAN penyebabnya:
   `Frame.waitForSelector` memakai `retryWithProgressAndBackoff`
   driver-side (evaluasi ulang `callOnSelector` tiap
   retry) — bukan rAF in-page. `requestAnimationFrame`
   memang `undefined` di Veyra (probe:
   `typeof requestAnimationFrame` → `"undefined"`),
   tapi itu gap TERPISAH: ia memblokir `page.waitForFunction`
   polling default + stability check (`_checkElementIsStable`
   memakai rAF), bukan `waitForSelector` ini.
4. Visibility BUKAN penyebab kedua: `elementState(node,
   "visible")` → `isElementVisible` → `computeBox`, yang
   memanggil `getElementComputedStyle` — dan Veyra TIDAK
   punya `defaultView` (0 kemunculan di bindings.rs),
   sehingga style = `undefined` → `computeBox` early-return
   `{visible: true}` TANPA menyentuh `getBoundingClientRect`
   (juga 0 kemunculan — belum ada, tapi tidak terjangkau
   di jalur ini). Begitu `#late` ada, ia langsung dihitung
   visible. Jadi SATU-SATUNYA blocker `waitForSelector`
   adalah timer yang tidak di-tick.

**Gap berikutnya yang bernama (kandidat M32): server CDP
tidak pernah men-tick timer JS (`Engine::tick_js`) saat
client menunggu.** `requestAnimationFrame` yang belum ada
adalah gap berikutnya sesudah itu (atau digabung bila
desain M32 membutuhkannya — keputusan parent).

### Gate 2 — raw CDP (`cdp-get-properties-enumerable.mjs`, baru): HIJAU

```
{"ok":true}
```
Exit 0 (log `~/workspace/m31-logs/gate2.txt`): qsa array
→ 4 properti own, `"0"`,`"1"`,`"2"` enumerable true +
subtype node, `"length"` false; plain object → `a` true;
defineProperty non-enumerable → `hidden` false.

### Gate 3

Tidak ada (alasan dicatat): bukan hot path (satu
`Object.keys` per objek per getProperties; tidak ada loop
panas) — sama seperti M25/M26/M27/M28/M29/M30.

## 6. Baterai penuh (§5 plan) — semua run saya sendiri

Baseline M30 → hasil M31 (tes baru: +7 integrasi
`get_properties_enumerable_*`, +2 unit `enumerable_keys_*`
= +9):

| Suite | M30 | M31 | Keterangan |
|---|---|---|---|
| Default (`cargo test --offline`) | 631/631, 0 warning | **640/640, exit 0, 0 warning** | log `~/workspace/m31-logs/test-default.txt`; M11 hash 2/2 ok; devtools integrasi 60/60 di dalam run ini |
| Real-text (`--features real-text`) | 651/651 | **660/660, exit 0** (run penuh ke-3) | 2 baris warning = `paint` `raster.rs:241` pre-existing + summary; M11 hash 2/2 ok; log `test-real-text-rerun2.txt` |
| No-default (`--no-default-features`) | 631/631 | **640/640, exit 0** | 16 baris warning = fuzz-helper `veyra-cli` pre-existing + summary; M11 hash 2/2 ok; log `test-no-default.txt` |
| Paint real-text (`-p veyra-paint --features real-text`) | 40/40 | **40/40** | log `test-paint-real-text.txt` |
| BiDi (`-p veyra-bidi`) | 28/28 | **28/28** | log `test-bidi.txt` |
| DevTools (`-p veyra-devtools`) | 58/58 | **65/65** (5 lib + 60 integrasi) | log `test-devtools.txt`; 7 tes baru + 9 `return_by_value_*` (M30) semua hijau |
| Stub (`-p veyra-js --no-default-features`) | 9/9 | **9/9** | log `test-stub.txt` |
| `window_events` | 20/20 | **20/20** | log `test-window-events.txt` |
| `node_dispatch` | 12/12 | **12/12** | log `test-node-dispatch.txt` |
| `node_global` | 12/12 | **12/12** | log `test-node-global.txt` |
| Fuzz release (`./target/release/veyra fuzz --iterations 2000 --seed 42`) | 2000/2000, 0 panics | **2000/2000, 0 panics** (slowest 51,258 µs #1498) | log `fuzz-release.txt`; release binary di-build ulang dulu (`build-release.txt`, exit 0) |

Flake real-text (BUKAN regresi M31 — kedua tes ada di
`crates/veyra-layout/src/text.rs`, timing-sensitive,
tidak disentuh M31; M31 hanya menyentuh `veyra-js` +
`veyra-devtools`):

- Run penuh ke-1: `text::real::resolve_microbench::microbenchmark_split_sane`
  FAIL — `components + probe pairs 4881.6ns < half of full
  resolve 12604.4ns`. Run ini berjalan BERSAMAAN dengan
  `cargo build --release` + fuzz (4 core, CPU diperebutkan)
  — full-resolve terukur 3× lebih lambat dari normal.
  Isolasi 3× setelah mesin sepi: **3/3 lolos**.
- Run penuh ke-2 (mesin sepi): `text::tests::measurer_counters_add_up`
  FAIL — `counters sum 10320921ns exceeds wall 6731359ns`
  — ini flake probe-counter yang SUDAH tercatat di M28/M30.
  Isolasi 3×: **3/3 lolos**.
- Run penuh ke-3 (mesin sepi): **660/660, exit 0** —
  kedua tes flaky hijau di dalamnya. Flake
  `m12_probe_layouts_stay_out_of_phases` tidak muncul di
  run mana pun kali ini.

## 7. Verifikasi mandiri parent (2026-11-08, run sendiri — bukan angka subagent)

Semua angka di bawah adalah hasil run parent (log `/tmp/m31-v-*.txt`),
bukan angka subagent. Subagent TIDAK menyentuh `~/MEMORY.md`
dan TIDAK mengubah `M31_PLAN.md` (masih DIGAS sampai parent flip
di bawah).

**Baterai (semua exit 0, tanpa flake di run parent):**
- Default: **640/640, 0 failed, 0 warning** (631 + 9 baru).
- Real-text: **660/660, 0 failed**; 2 baris warning =
  pre-existing `veyra-paint` raster.rs:241 + ringkasan.
  (Flake real-text agent — `microbenchmark_split_sane` +
  `measurer_counters_add_up` di dua run penuhnya — TIDAK
  muncul di run parent; keduanya timing-sensitive dan ada
  di `veyra-layout/src/text.rs`, bukan file M31.)
- No-default: **640/640, 0 failed**; 16 baris warning = 15
  pre-existing dead-code fuzz-helper `veyra-cli` + ringkasan.
- Paint real-text: **40/40**. BiDi: **28/28**.
- DevTools (`-p veyra-devtools`): **65/65** (5 lib + 60
  integration); ke-7 tes `get_properties_enumerable_*`
  lolos di dalam default run (60/60 di binary integration
  devtools), begitu pula ke-2 unit test
  `enumerable_keys_array_lists_indices_not_length` +
  `enumerable_keys_does_not_invoke_getters`.
- Stub (`-p veyra-js --no-default-features`): **9/9**.
- `window_events`: **20/20**. `node_dispatch`: **12/12**.
- `node_global`: **12/12**.
- M11 hash byte-identik di ketiga run (6 baris `ok`).
- Fuzz release (`./target/release/veyra fuzz --iterations 2000
  --seed 42`): **2000/2000, 0 panics**, slowest 2.833 µs
  (#203) — angka agent 51.258 µs (#1498) = varians VM.

**Kode (dibaca parent):** helper `enumerable_keys`
(runtime.rs:942) — mekanisme (b) sesuai plan: konstruktor
`Object` INTRINSIK realm (`intrinsics().constructors().object()
.constructor()`), ambil `keys`, `call` dengan objek sebagai
argumen, baca array hasil via `JsArray` — tanpa eval source,
tanpa dependensi global page (tidak bisa di-shadow).
`object_properties` (:1010) memanggilnya sekali per link
prototype; `is_enumerable = enumerable.contains(&name)`.
Throw dari `Object.keys` (mis. Proxy `ownKeys` trap)
menggagalkan seluruh call — tidak ada fallback diam-diam.
Arm server (server.rs:2355) mengirim `"enumerable":
p.enumerable` per properti; komentar M27 diperbarui.
`ObjectProperty` mendapat field `enumerable: bool`
(runtime.rs:90); satu construction site (:1033). Scope
bersih: hanya 3 file berubah di jendela M31 (mtime-check) —
`veyra-js/src/runtime.rs`, `veyra-devtools/src/server.rs`,
`veyra-devtools/tests/integration.rs`; tidak ada perubahan
`veyra-dom`/`layout`/`css`/`bidi`.

**Gate 2 (parent, `cdp-get-properties-enumerable.mjs`): HIJAU,
exit 0, `{"ok":true}`** — byte-identik dengan output agent.

**Gate 1 (parent, `playwright-dom-mo.mjs`): `$$` TERTUTUP —
`[playwright-dom-mo] $ + textContent OK`,
`[playwright-dom-mo] $$ count OK`, lalu `FAIL flow:
page.waitForSelector: Timeout 5000ms exceeded. Call log:
- waiting for locator('#late') to be visible`, exit 1,
~19 detik.** Byte-identik dengan laporan agent.

**Akar `waitForSelector` DIBUKTIKAN parent dengan probe raw
CDP sendiri** (`/tmp/m31-v-probe-tick.mjs`, output
`/tmp/m31-v-probe-tick.txt`, script dihapus sesudahnya) —
hasilnya sama persis dengan probe agent
(`/tmp/m31-v-probe-late.txt`, dibaca parent):
- `typeof setTimeout` → `"function"` (ADA),
  `typeof requestAnimationFrame` → `"undefined"`.
- `document.getElementById('late')` → `false` di 200 ms DAN
  **masih `false` di 1.500 ms wall-clock** (timer jatuh tempo
  300 ms) — dua `Runtime.evaluate` tambahan pun tidak
  mengubahnya. **Timer JS tidak pernah di-tick saat client
  CDP menunggu.**
- `tick_js`: grep parent — pemanggil HANYA di tests
  (`engine-api/tests/resources.rs`) dan bench
  (`veyra-cli/src/bench.rs`); **0 hit di
  `crates/veyra-devtools/src/`** (dan 0 di `veyra-bidi`).
  `Engine::tick_js` ada tapi tidak ada yang memanggilnya
  di server automation.
- Visibilitas BUKAN blocker kedua (klaim agent dicek parent):
  `defaultView` 0 kemunculan di bindings.rs,
  `getBoundingClientRect` 0 kemunculan — `computeBox`
  early-return `{visible: true}` tanpa menyentuh keduanya,
  jadi begitu `#late` ada ia langsung dihitung visible.
  SATU-SATUNYA blocker `waitForSelector` adalah timer yang
  tidak di-tick.
**M31 tetap DONE per plan §4.3** (`$$` terbukti tes Rust +
Gate 2 + Gate 1; `waitForSelector` adalah gap berikutnya,
di luar scope). Gap berikutnya yang bernama:
**server CDP tidak pernah men-tick timer JS**
(kandidat M32, §8.1) — `requestAnimationFrame` yang belum
ada adalah gap sesudahnya (atau digabung bila desain M32
membutuhkannya).

## 8. Gap berikutnya (kandidat M32)

1. **CDP server tidak men-tick timer JS** — `Engine::tick_js`
   ada tapi tidak pernah dipanggil saat client menunggu;
   `setTimeout` page tidak pernah jalan → `waitForSelector`
   timeout. Kandidat M32 utama.
2. **`requestAnimationFrame` belum ada** (`typeof` →
   `"undefined"`) — memblokir `page.waitForFunction`
   polling default + stability check actionability.
   Kandidat sesudah timer (atau digabung M32 bila desainnya
   menuntut).
3. **Inherited `getProperties` pada DOM node gagal**
   (pre-existing M27, §4) — walk prototype memanggil
   accessor getter dengan `this` = prototype → throw →
   seluruh call gagal.
4. **`writable`/`configurable` tidak dilaporkan** (§4).
5. Global `Element`/`HTML*`, BiDi `locateNodes`, Input,
   network events, `createUserContext`, navigation history
   (daftar dari M30 §8, belum dikerjakan).

## 9. Referensi

- Plan: `docs/M31_PLAN.md`
- M30: `docs/RETURN_BY_VALUE_EVALUATION.md` §5 + §7 + §8
  (bukti `$$`, probe enumerable parent)
- Boa 0.22: `__get_own_property__` `pub(crate)`
  (`src/object/internal_methods/mod.rs:198`),
  `Object.keys` static method
  (`src/builtins/object/mod.rs:106`), `JsObject::call`
  (`src/object/operations.rs:429`),
  `StandardConstructor::constructor()`
  (`src/context/intrinsics.rs:119`)
- Playwright 1.65.0 `coreBundle.js`: `Frame.waitForSelector`
  (driver-side `retryWithProgressAndBackoff`),
  `waitForFunctionExpression` (rAF vs interval polling),
  injected script `computeBox` / `getElementComputedStyle` /
  `elementState`
