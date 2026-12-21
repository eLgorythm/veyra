# Milestone 31 — `Runtime.getProperties` melaporkan `enumerable`

Status: DONE — terverifikasi mandiri parent 2026-11-08 20:04 WIB
(subagent selesai 19:53 WIB; baterai 640/640 default, 660/660
real-text, no-default 640/640; Gate 2 HIJAU; Gate 1 `$$ count
OK`, lalu FAIL `waitForSelector: Timeout 5000ms` karena server
CDP tidak pernah men-tick timer JS — gap berikutnya, kandidat
M32; `docs/GET_PROPERTIES_ENUMERABLE_EVALUATION.md` §7).

## 0. Kenapa milestone ini

Gate 1 Playwright DOM (`playwright-dom-mo.mjs`) sesudah M30:
`$ + textContent OK`, lalu FAIL `$$ li: expected 3, got 0`.
Akarnya DIBUKTIKAN parent di M30 (`RETURN_BY_VALUE_EVALUATION.md`
§7, probe raw CDP sendiri):
- `Runtime.getProperties` dengan `ownProperties: true`
  mengembalikan 4 properti (`"0"`, `"1"`, `"2"`, `"length"`),
  semuanya membawa `value`, TIDAK SATU PUN membawa
  `enumerable`.
- Driver Playwright (`coreBundle.js`, diverifikasi parent)
  mengirim `Runtime.getProperties {objectId, ownProperties:
  true}`, lalu membuang semua properti dengan
  `!property.enumerable || !property.value` — jadi 0 properti
  lolos → `$$` → `[]`.
- Kontrol: `querySelectorAll("li").length` lewat jalur value
  → `3` — array-nya BENAR, hanya flag-nya yang hilang.

M31 adalah unblocker `$$` — dan `$$` dipakai hampir semua
skrip Playwright (`page.$$('li')`, `locator`, `waitForSelector`
di beberapa jalur). Tanpa ini Gate 1 DOM tidak akan hijau.

## 1. Audit — keadaan sekarang

Sumber: `crates/veyra-js/src/runtime.rs`,
`crates/veyra-devtools/src/server.rs`,
`crates/veyra-devtools/src/actor.rs`,
`crates/veyra-devtools/tests/integration.rs`,
Boa 0.22.0 di `~/.cargo/registry/src/*/boa_engine-0.22.0/`.

### 1.1 Rantai `getProperties` sekarang

- Server arm `"Runtime.getProperties"` (server.rs:2316, M27):
  membangun `{"name", "value"}` per properti (+ `subtype:
  "node"` bila node). Komentar M27: "Enumerability is NOT
  reported: Boa 0.22 exposes no descriptor query, and
  fabricating it would be a lie." — klaim ini BENAR untuk
  jalur langsung (lihat §1.2), dan M31 HARUS menghormati
  semangatnya: enumerability harus datang dari mesin JS,
  bukan ditebak.
- `EngineCommand::GetProperties` → `EngineActor::get_properties`
  (actor.rs:640) → `Engine::get_properties` → `BoaRuntime::
  object_properties(id, own_only)` (runtime.rs:935).
- `ObjectProperty` (runtime.rs:86): `{name: String, value:
  JsValue, is_node: bool}` — TIDAK ada field enumerable.
  Stub (runtime.rs:1465) mengembalikan error "JavaScript is
  disabled" — tidak ada logika enumerasi di sana.

### 1.2 `object_properties` (runtime.rs:935) — cara enumerasi hari ini

- Key diambil dari `obj.own_property_keys(&mut self.context)`
  — SEMUA own key (enumerable + non-enumerable). Nama:
  `PropertyKey::String` → string, `PropertyKey::Index` →
  desimal (`"0"`, `"1"`), Symbol dilewati.
- Nilai dibaca lewat `obj.get(key, ...)` — BISA memanggil
  getter; getter yang throw menggagalkan seluruh call
  (terdokumentasi M27, jangan diubah).
- Bila `own_only == false`, rantai prototype di-walk lewat
  `__proto__`, cap 32 link; own menang bila nama bentrok.
- `querySelectorAll` mengembalikan array JS asli (Vec<NodeRef>
  dari `select_descendants` dibungkus jadi array) — jadi
  semantik JS standar berlaku: indeks enumerable, `length`
  non-enumerable.

### 1.3 Boa 0.22 TIDAK punya query deskriptor publik — diverifikasi dari source

- `PropertyDescriptor` ADA (`src/property/mod.rs:52`) dengan
  accessor `enumerable() -> Option<bool>` (:132),
  `configurable()` (:140), `writable()` (:148).
- TAPI satu-satunya cara mendapatkannya dari sebuah `JsObject`
  adalah `__get_own_property__`
  (`src/object/internal_methods/mod.rs:198`), yang dideklarasikan
  **`pub(crate)`** — TIDAK bisa diakses dari crate Veyra.
  `ordinary_get_own_property` (:619) juga `pub(crate)`.
  Jadi klaim M27 benar: tidak ada query deskriptor Rust
  yang bisa dipakai langsung. **JANGAN coba mengakses
  internal Boa** (fork/patch/vendor Boa = di luar scope,
  laporkan bila kamu pikir itu satu-satunya jalan — bukan).

### 1.4 Jalan yang jujur: tanya mesin JS-nya sendiri — `Object.keys`

- Boa mengimplementasikan `Object.keys`
  (`src/builtins/object/mod.rs:106`, static method `keys`).
  `Object.keys(o)` mengembalikan PERSIS enumerable string keys
  milik `o` — tanpa memanggil getter, tanpa butuh deskriptor.
- Untuk array `querySelectorAll`: `Object.keys` → `["0","1","2"]`
  (indeks enumerable), `length` TIDAK termasuk (non-enumerable)
  — persis semantik Chrome yang dibutuhkan driver.
- Untuk `own_only == false`: tiap link prototype dicek dengan
  `Object.keys(link)`-nya sendiri; own menang bila nama bentrok
  (aturan yang sama dengan walk sekarang).
- **Mekanisme pemanggilan** (subagent putuskan sesudah membaca
  runtime — dua kandidat, catat alasan pilihanmu):
  (a) evaluasi source `Object.keys(__veyra_refs.__obj_{id})`
  lewat `BoaRuntime::eval` (:557) — `__veyra_refs` adalah
  properti global (runtime.rs:344, objek berisi `__obj_{id}`);
  verifikasi dulu apakah global itu bisa dibaca dari evaluasi
  internal (bukan dari skrip halaman); ATAU
  (b) panggil builtin `Object.keys` secara native (ambil
  `Object` dari global, ambil `keys`, `call` dengan objek
  hasil `resolve_object(id)` sebagai argumen — pola
  `call_function_on` (:650)).
  Keduanya sah; yang penting **enumerability berasal dari
  mesin JS, bukan dari tebakan Rust**.
- Alternatif yang DITOLAK: menandai semua properti
  `enumerable: true`. Itu AKAN membuat Gate 1 hijau —
  driver `queryAll` membuang hasil `asElement() == null`,
  jadi `length` (number) yang lolos filter pun akan
  di-dispose dan `$$` tetap mengembalikan 3 elemen — TAPI
  itu bohong (di JS asli `length` non-enumerable) dan
  meracuni semua client yang membaca enumerability dengan
  benar. **M31 yang blanket-true = GAGAL, walau gate hijau.**
  Tes §4.2 membuktikan kebenarannya, bukan cuma gate-nya.

### 1.5 Yang TIDAK masuk scope M31

- `writable` / `configurable`: driver tidak membacanya;
  mendapatkannya butuh `getOwnPropertyDescriptor` per key
  (mekanisme kedua, bukan `Object.keys`). Catat sebagai
  deviasi terdokumentasi (Chrome mengirim ketiganya);
  milestone terpisah bila ada client yang butuh.
- BiDi: tidak disentuh. `Runtime.getProperties` di CDP saja.
- Tidak ada perubahan `veyra-dom` / `veyra-layout` /
  `veyra-css` / `veyra-bidi` (kecuali kompilasi memaksa —
  laporkan).

### 1.6 Tes yang ada (akan diperluas)

`runtime_get_properties_array` (integration.rs:2285, M27):
meng-assert indeks 0–2 adalah node + `length` bernilai 3,
TANPA assert enumerable. M31 memperluasnya + menambah tes
baru (§4.2). `runtime_release_object` (:2341) dan
`runtime_subtype_node_on_evaluate` (:2229) tidak berubah.

## 2. Kontrak

1. **`ObjectProperty` mendapat field `enumerable: bool`**
   (runtime.rs:86). Threading: `BoaRuntime::object_properties`
   → `Engine::get_properties` → `EngineCommand::GetProperties`
   → `EngineActor::get_properties` → arm server. Bila ada
   lapisan yang meng-clone/membangun `ObjectProperty` secara
   manual, perbarui semuanya (grep `ObjectProperty {`).
2. **Sumber kebenaran enumerability = `Object.keys`** (satu
   panggilan per objek; per link prototype bila
   `own_only == false`). Himpunan enumerable = hasil
   `Object.keys`; semua key dari `own_property_keys` yang
   TIDAK ada di himpunan itu → `enumerable: false`.
   JANGAN hardcode `true` untuk indeks / `false` untuk
   `length` — mesin yang memutuskan.
3. **Getter TIDAK boleh dipanggil oleh mekanisme ini.**
   `Object.keys` tidak memanggil getter; bila mekanisme
   pilihanmu memanggil getter (misal `obj.get` untuk
   mengecek), itu SALAH — pilih mekanisme lain.
4. **Arm server** (server.rs:2316): tiap properti kini
   membawa `"enumerable": <bool>` di samping `name` dan
   `value`. Urutan field tidak penting (JSON object).
   Komentar M27 yang lama ("Enumerability is NOT reported…")
   HARUS diperbarui — jangan biarkan komentar menyesatkan.
5. **`ownProperties: false` (walk prototype):** enumerability
   dihitung PER LINK (Object.keys tiap link). Properti
   inherited yang enumerable di prototypenya → `true`;
   yang non-enumerable di sana → `false`.
6. **Perilaku lain tidak berubah:** daftar nama properti,
   nilai, `subtype: "node"`, error untuk objectId basi,
   `accessorPropertiesOnly` accepted-ignored — semua tetap.
   `returnByValue` (M30) tidak disentuh.

## 3. Desain implementasi

### 3.1 Satu helper di runtime

Fungsi baru di `BoaRuntime` (atau di samping
`object_properties`):

```rust
// Himpunan enumerable string keys dari `obj`, menurut mesin
// JS sendiri (`Object.keys`). Tidak memanggil getter.
fn enumerable_keys(&mut self, obj: &JsObject) -> Result<HashSet<String>, JsError>
```

Dipanggil sekali per link di dalam loop `object_properties`
(sebelum loop key link itu), lalu `enumerable =
enumerable_set.contains(&name)` saat membangun tiap
`ObjectProperty`. Bila `Object.keys` gagal (objek aneh /
Proxy yang throw) → gagalkan seluruh call dengan error
yang sama polanya seperti getter yang throw (jangan
fallback ke "semua true" — fallback yang diam-diam itu
bohong).

### 3.2 Hasil `Object.keys` dibaca bagaimana

`Object.keys` mengembalikan array JS string. Baca dengan
mekanisme serialisasi yang SUDAH ADA (`serialize_object`,
M23) atau iterasi array Boa yang sudah dipakai di tempat
lain — subagent pilih dari bacaan kode; jangan tulis
parser array baru bila sudah ada jalurnya. Nama Index
(`"0"`) vs String harus cocok dengan konversi nama di
`object_properties` (Index → desimal) — satu sumber
kebenaran untuk nama.

## 4. Tes

### 4.1 Baseline (WAJIB, sebelum implementasi)

Jalankan Gate 1 (§4.3) terhadap tree TANPA M31 dengan
`timeout 90`. Harus FAIL persis seperti M30 (`FAIL $$ li:
expected 3, got 0`, exit 1, ~9 detik — BUKAN hang).
Simpan (`~/workspace/m31-logs/gate1-baseline.txt`).
Matikan server yang tertinggal (hati-hati `pkill`:
JANGAN `pkill -f "veyra devtools"` — pakai pattern
`target/debug/veyra devtools` atau kill PID spesifik).

### 4.2 Tes Rust (perluas + baru, `crates/veyra-devtools/tests/integration.rs`)

Perluas `runtime_get_properties_array`:
- indeks `"0"`,`"1"`,`"2"` → `enumerable == true`.
- `"length"` → `enumerable == false` (ini asersi yang
  membedakan implementasi jujur dari blanket-true).

Tes baru (minimal 6, nama `get_properties_enumerable_*`):

1. **plain_object:** `({a: 1, b: "x"})` returnByValue:false
   → handle → getProperties own → `a`/`b` enumerable true.
2. **non_enumerable_define_property:** `(() => { const o =
   {visible: 1}; Object.defineProperty(o, "hidden",
   {value: 2, enumerable: false}); return o; })()` →
   `visible` true, `hidden` false (BUKTI bukan blanket-true).
3. **array:** `([10, 20])` → indeks true, `length` false.
4. **inherited_enumerable:** `(() => { function F(){}
   F.prototype.inherited = 1; const o = new F(); o.own = 2;
   return o; })()` dengan `ownProperties: false` →
   `own` true, `inherited` true (enumerable di prototype);
   dengan `ownProperties: true` → `inherited` TIDAK ADA.
5. **inherited_non_enumerable:** `(() => { const p = {};
   Object.defineProperty(p, "secret", {value: 1,
   enumerable: false}); const o = Object.create(p); o.x = 1;
   return o; })()` ownProperties:false → `secret`
   enumerable false (BUKTI per-link, bukan "semua inherited
   true").
6. **getter_not_invoked:** `(() => { const o = {}; let
   called = false; Object.defineProperty(o, "g", {get() {
   called = true; return 1; }, enumerable: true});
   globalThis.__m31_called = () => called; return o; })()`
   → getProperties → properti `g` enumerable true DAN
   evaluasi `__m31_called()` → `false` (getter TIDAK
   dipanggil oleh mekanisme enumerability). Bila getter
   dipanggil oleh `obj.get` yang sudah ada (M27, nilai
   properti dibaca) — itu perilaku lama yang terpisah;
   tes ini membuktikan LANGKAH ENUMERABLE-nya tidak
   memanggil getter. Catat bila desainmu membuat pemisahan
   ini tidak bisa diuji persis seperti ini — jelaskan
   alternatif pembuktiannya di eval doc, jangan pura-pura
   tesnya lolos.
7. **node_properties:** `document.body` getProperties →
   properti yang ada tetap membawa `subtype: "node"` di
   mana berlaku + `enumerable` hadir (regresi guard M27).

### 4.3 Gate 1 (PRIMER)

Script yang SUDAH ADA
`crates/veyra-devtools/tests/client/playwright-dom-mo.mjs`
(jangan tulis ulang):

- `page.$('#target')` → `textContent()` == `"Target text"`;
  `page.$$('li')` → 3; `waitForSelector('#late')` →
  `"Late text"`; `locator('#target').textContent()` ==
  `"Target text"`; `boundingBox()` → `{x:0, y:0, width:200,
  height:100}` (±1px); `#hidden` → `boundingBox()` → `null`.
- **Ekspektasi M31: HIJAU, exit 0 — Gate 1 DOM Playwright
  pertama yang hijau.** Bila MASIH MERAH/HANG di method/API
  yang bernama jelas (kandidat yang sudah diketahui dari
  audit M29: global `Element`/`HTMLInputElement`/
  `HTMLFormElement` — `elementText` mengecek `root
  instanceof HTMLInputElement` sebelum loop; atau
  `classList`/`innerText`), itu gap berikutnya (M32),
  M31 tetap DONE — JANGAN kejar di M31.
- Bila `$$` masih mengembalikan 0: JANGAN tunggu lama —
  `timeout 90`, lalu selidiki DENGAN probe raw CDP
  (seperti M30) apakah `enumerable` kini ada; bila ada
  tapi `$$` tetap 0, akarnya BUKAN enumerable — laporkan
  bukti probe-nya, jangan menebak.

### 4.4 Gate 2 (smoke CDP mentah)

Script Node baru
`crates/veyra-devtools/tests/client/cdp-get-properties-enumerable.mjs`
(pola `cdp-return-by-value.mjs` M30):

- Spawn `veyra devtools --port 0`, WS, `Page.enable`,
  `Page.navigate` ke fixture kecil, tunggu load.
- `Runtime.evaluate` `document.querySelectorAll("li")`
  returnByValue:false → handle → `Runtime.getProperties`
  ownProperties:true → 4 properti; `"0"`,`"1"`,`"2"`
  enumerable true, `"length"` enumerable false.
- `Runtime.evaluate` `({a:1})` → `a` enumerable true.
- `Runtime.evaluate` objek dengan `defineProperty`
  non-enumerable → false.
- Exit 0, output `{"ok":true, ...}`.

### 4.5 Gate 3 — tidak ada

Bukan hot path (satu `Object.keys` per objek per
getProperties; tidak ada loop panas). Alasan dicatat,
bukan diukur.

## 5. Baterai penuh (baseline pasca-M30 — harus hijau semua)

- `cargo test --offline` (default): 631 + baru, 0 warning.
- `cargo test --offline --features real-text`: 651 + baru.
- `cargo test --offline --no-default-features`: 631 + baru.
- `cargo test --offline --features real-text -p veyra-paint`: 40/40.
- `cargo test --offline -p veyra-bidi`: 28/28.
- `cargo test --offline -p veyra-devtools`: 58 + baru.
- `cargo test --offline -p veyra-js --no-default-features`: 9/9
  (cek stub yang BENAR — temuan M23).
- `cargo test --offline -p veyra-js --test window_events`: 20/20.
- `cargo test --offline -p veyra-js --test node_dispatch`: 12/12.
- `cargo test --offline -p veyra-js --test node_global`: 12/12.
- `cargo test --offline -p veyra-js --test return_by_value` — TIDAK ADA
  (tes M30 tinggal di devtools integration; jangan cari di
  veyra-js).
- M11 hash byte-identik (`m11_style_hashes_unchanged`,
  `m11_geometry_hashes_unchanged` — bila hash bergerak,
  perubahan SALAH, revert).
- Layout-fuzz release 2000 iterasi, 0 panic.
- Warning baru di file yang disentuh = 0 (warning pre-existing
  BOLEH tetap — catat, jangan klaim sebagai milikmu).
- Catatan: flake lama `m12_probe_layouts_stay_out_of_phases`
  bisa muncul — re-run dulu sebelum menyimpulkan regresi
  (isolasi 3× + re-run penuh, pola M28/M30).

## 6. Dokumen

- Baru: `docs/GET_PROPERTIES_ENUMERABLE_EVALUATION.md` — §1
  ringkasan, §2 desain + kontrak (termasuk §1.4: kenapa
  blanket-true ditolak), §3 hasil Gate 1/2 + baseline,
  §4 deviasi + batasan (`writable`/`configurable` TIDAK
  dilaporkan; perilaku Chrome di titik itu TIDAK diklaim
  tanpa bukti), §5–§6 seperti pola M30,
  **§7 Verifikasi mandiri parent — DIKOSONGKAN
  untuk parent**.
- Update: `DEVTOOLS_EVALUATION.md` §3.11 + §4 (hapus klaim
  lama "Enumerability is NOT reported" di bagian manapun
  yang masih menyatakannya — cari dengan grep, jangan
  biarkan dokumen bertentangan), `COMPATIBILITY.md` (baris
  getProperties + Playwright DOM gate), `ARCHITECTURE.md`
  §3.35, `ROADMAP.md` (M31 DONE), `ENGINE_DECISIONS.md` §40.
  `BIDI_EVALUATION.md` TIDAK disentuh (tidak ada perubahan
  BiDi).
- `M31_PLAN.md` ini → DONE (status line di atas diperbarui
  setelah verifikasi parent, bukan oleh subagent).
- **JANGAN sentuh `~/MEMORY.md`.** Itu urusan parent.
- Jangan ubah ekspektasi tes lama tanpa komentar yang
  menjelaskan alasannya (pola M23).

## 7. Catatan untuk subagent

- Baca `crates/veyra-js/src/runtime.rs` `object_properties`
  (:935) + `ObjectProperty` (:86) + `BoaRuntime::eval`
  (:557) + `call_function_on` (:650) + `serialize_object`
  (:740) SEBELUM menulis kode. Baca juga
  `docs/RETURN_BY_VALUE_EVALUATION.md` §5 + §7 (bukti
  `$$` M30 + probe enumerable parent) dan §8 (gap list).
- Verifikasi dari source Boa 0.22 (bukan dari ingatan):
  `__get_own_property__` adalah `pub(crate)` — jangan
  buang waktu mencoba memanggilnya dari crate Veyra.
- Jalankan Gate 1 SEBELUM implementasi (baseline §4.1,
  `timeout 90`) dan catat exit code + output.
  Ingat jebakan M28: harness TIDAK me-rebuild binary —
  jalankan `cargo build` penuh sebelum gate.
- Perhatian `pkill`: JANGAN `pkill -f "veyra devtools"`
  (membunuh shell sendiri) — pakai pattern
  `target/debug/veyra devtools` atau kill PID spesifik.
- Log lengkap (stdout+stderr) tiap command verifikasi ke
  `~/workspace/m31-logs/` (buat direktorinya bila belum ada).
