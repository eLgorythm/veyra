# Milestone 30 — CDP `returnByValue` untuk hasil objek

Status: DONE — terverifikasi mandiri parent 2026-11-08 19:12 WIB
(subagent selesai 18:58 WIB; baterai 631/631 default, 651/651
real-text, no-default re-run 631/631 sesudah flake lama;
Gate 2 HIJAU; Gate 1 tidak lagi hang — `$ + textContent OK`,
lalu FAIL `$$ li: expected 3, got 0` karena getProperties
tanpa `enumerable` — gap berikutnya, kandidat M31;
`docs/RETURN_BY_VALUE_EVALUATION.md` §7).

## 0. Kenapa milestone ini

Gate 1 Playwright DOM (`playwright-dom-mo.mjs`) sesudah M29
BUKAN merah — HANG di `textContent()` (timeout 90 detik,
output 0 byte, CPU idle). Akarnya DIBUKTIKAN parent (M29,
`NODE_GLOBAL_EVALUATION.md` §7, probe raw CDP sendiri):
CDP `Runtime.callFunctionOn` / `Runtime.evaluate`
MENGABAIKAN `returnByValue: true` untuk hasil objek —
primitif/string membawa `value` (`1+1` → `value: 2`,
`textContent` string → `value: "Target text"`), objek hanya
membawa `objectId` tanpa `value`.

Mekanisme hang (driver `playwright-core 1.65.0`
`coreBundle.js`, diverifikasi parent): `textContent()` →
`_waitForFunctionOnSelector` → `callOnSelector(returnByValue:
true)` → `Runtime.callFunctionOn`. Driver membaca
`remoteObject.value` lewat `parseEvaluationResultValue`
— dan fungsi itu mengembalikan `undefined` bila
`value2 === undefined` (baris pertama: `Object.is(value2,
void 0)` → `return void 0`). Hasil `undefined` → polling
diulang selamanya (tiap iterasi sukses di dalam halaman,
tapi hasilnya hilang di transport).

Ini memblokir SEMUA jalur Playwright yang memakai
`callOnSelector` returnByValue: `textContent`, `$$`,
`waitForSelector`, `locator`, `boundingBox` — jadi M30
adalah unblocker Gate 1 DOM, bukan sekadar kepatuhan
protokol.

## 1. Audit — keadaan sekarang

Sumber: `crates/veyra-devtools/src/server.rs`,
`protocol.rs`, `actor.rs`, `crates/veyra-bidi/src/dispatch.rs`,
`crates/veyra-engine-api/src/lib.rs`.

### 1.1 Dua arm yang harus diubah

- **`Runtime.evaluate`** (server.rs:1954): TIDAK membaca
  `returnByValue` sama sekali (hanya `includeCommandLineAPI`
  + `awaitPromise`). Branch `Ok` membangun RemoteObject
  lewat `js_value_to_remote_object(&value)` + `subtype:
  "node"` bila node (M27). Komentar di branch: "No
  `returnByValue` stripping: primitives always carry
  `value` … and objects never carry one in this mapping
  (no object serialization yet — see
  DEVTOOLS_EVALUATION.md), so there is nothing to strip."
- **`Runtime.callFunctionOn`** (server.rs:2134): sama —
  komentar eksplisit "`returnByValue` needs no stripping
  here either (see the `Ok` branch below), so it is not
  read." Branch `Ok` (server.rs:2152): `js_value_to_remote_object`
  + `subtype: "node"` bila node.

### 1.2 Mapping dasar (JANGAN diubah bentuknya)

`js_value_to_remote_object` (protocol.rs:264):
- Primitif → `value` (kecuali NaN/±Infinity/-0 →
  `unserializableValue`). SUDAH BENAR, jangan sentuh.
- `JsValue::Object(id)` → `{type:"object",
  description:"Object", objectId}` — tanpa `value`, tanpa
  preview. Komentar: "No `value` (CDP omits it for
  objects)" — asumsi M21 ini yang SALAH bila
  `returnByValue: true`.

Perubahan M30 ada di KEDUA arm (tambah `value` bila
returnByValue + serialisasi berhasil), BUKAN di fungsi
mapping dasar — mapping dasar tetap dipakai untuk
`returnByValue: false` (handle form) dan untuk hasil yang
tidak bisa diserialisasi.

### 1.3 Mesin serialisasi SUDAH ADA (M23, BiDi)

- `Engine::serialize_object(id, max_depth) ->
  Option<serde_json::Value>` (engine-api lib.rs:670):
  `None` = tidak ada runtime ATAU nilai bukan JSON-shaped
  (function, DOM node, date, …). Membaca getters; dirty
  chain di-cek ulang sesudahnya.
- `EngineActor::serialize_object(target_id, id, max_depth)
  -> Option<Option<Value>>` (devtools actor.rs:481) via
  `EngineCommand::SerializeObject` (actor.rs:162, :844).
  CDP server memakai EngineActor yang SAMA dengan BiDi —
  jadi CDP bisa memanggilnya langsung, TIDAK perlu
  EngineCommand baru.
- Pola BiDi `maybe_serialize_result` (bidi dispatch.rs:455):
  `max_depth: None` (absen) → `u32::MAX` (runtime cap
  efektif: depth 512 + node budget 100k, jadi nilai siklik
  / hostile berakhir di fallback, bukan hang thread engine);
  `Some(0)` → handle-only; `None` hasil → fallback
  handle-only (perilaku M22).
- `parse_serialization_options` (BiDi, M23): `maxObjectDepth`
  dari client. CDP TIDAK punya parameter itu — M30 memakai
  `u32::MAX` (default tak terbatas dari sisi client, cap
  runtime yang bekerja).

### 1.4 Tes yang ada (akan berubah ekspektasinya)

`runtime_evaluate_mapping` (integration.rs:372): untuk
`({v: 7})` dengan `returnByValue: true` saat ini meng-assert
"object result has no fabricated value" (`object.get("value").is_none()`).
Aserti ini HARUS diperbarui di M30 (pola M23 saat
`script_evaluate_mapping` diperbarui): `({v: 7})` dengan
returnByValue:true kini membawa `value: {"v": 7}` — dengan
komentar penjelas, jangan diam-diam.

`runtime_call_function_on` (integration.rs:458): hanya
primitif (`x*2` → 42, `this.v` → 7) + stale objectId → error.
Tidak ada tes objek returnByValue — M30 menambahkannya.

### 1.5 Perilaku Chrome yang ditiru (dan yang tidak)

- `returnByValue: true` + hasil serializable → RemoteObject
  membawa `value` (JSON) — dan `objectId` TETAP ADA (objek
  tetap bisa di-address; Playwright hanya membaca `.value`,
  jadi ini aman untuk gate DAN lebih Chrome-like).
- `returnByValue: true` + hasil TIDAK serializable
  (function, node, date, circular, getter-throws) →
  handle-only TANPA `value` (perilaku sekarang — jujur,
  bukan error, bukan nilai palsu). Catat sebagai deviasi
  terdokumentasi bila Chrome di titik ini berbeda (tidak
  ada Chrome di sandbox untuk membuktikan — JANGAN klaim
  yang tidak bisa dibuktikan).
- `returnByValue: false` / absen → perilaku SEKARANG
  tidak berubah (handle form). Default CDP bila param
  absen adalah `false`.

## 2. Kontrak

1. **Baca `returnByValue`** di kedua arm (`params.get("returnByValue").and_then(as_bool).unwrap_or(false)`).
   Bila `false`/absen → jalur lama, byte-identik.
2. **Bila `returnByValue: true` DAN hasil `JsValue::Object(id)`**:
   panggil `actor.serialize_object(target_id, id, u32::MAX)`.
   - `Some(json)` → sisipkan `"value": json` ke RemoteObject
     (objectId + description + subtype tetap dipertahankan).
     Bila `json` adalah array → sisipkan juga
     `"subtype": "array"` (satu-satunya subtype baru; ini
     diturunkan langsung dari nilai serialisasi, bukan
     tebakan — dan cocok dengan Chrome).
   - `None` (tidak serializable / id basi / tanpa runtime)
     → handle-only seperti sekarang, tanpa `value`.
     JANGAN error, JANGAN nilai palsu.
3. **Primitif tidak berubah**: `value`/`unserializableValue`
   seperti sekarang (sudah benar).
4. **Node**: `serialize_object` mengembalikan `None` untuk
   node (bukan JSON-shaped) → handle-only + `subtype:
   "node"` seperti sekarang. JANGAN coba serialisasi node
   jadi JSON.
5. **Tidak ada perubahan protokol lain**: `Runtime.getProperties`,
   `Runtime.releaseObject`, BiDi — TIDAK disentuh. Tidak ada
   EngineCommand baru. Tidak ada perubahan `veyra-js` /
   `veyra-dom` / `veyra-layout` / `veyra-css` /
   `veyra-bidi` (kecuali bila kompilasi memaksa — laporkan).
6. **Komentar lama yang salah HARUS diperbarui** di kedua
   arm + protocol.rs: hapus/ubah klaim "objects never carry
   value" — ganti dengan penjelasan returnByValue yang benar.
   Jangan biarkan komentar menyesatkan di kode.

## 3. Desain implementasi

### 3.1 Satu helper, dua arm

Fungsi baru di `server.rs` (atau `protocol.rs` bila lebih
cocok — subagent putuskan dari bacaan kode, catat alasannya):

```rust
// Bila returnByValue dan hasilnya objek yang bisa
// diserialisasi, sisipkan `value` (JSON) ke RemoteObject.
// Gagal serialisasi (function/node/date/siklik/getter-throws)
// -> handle-only, tanpa `value`. Tidak pernah error.
async fn maybe_add_return_value(
    &self,
    target_id: u64,
    object: &mut serde_json::Map<String, Value>,
    value: &JsValue,
    return_by_value: bool,
)
```

Dipanggil di branch `Ok` kedua arm, SETELAH `subtype:
"node"` disisipkan (urutan: mapping dasar → subtype node
→ value). Alasan urutan: node tidak pernah dapat `value`
(serialize mengembalikan None), jadi subtype node tidak
pernah tertimpa.

### 3.2 Depth

`u32::MAX` (pola BiDi default) — runtime cap 512 + 100k node
yang bekerja. JANGAN tambah parameter depth ke CDP (tidak
ada di protokol).

## 4. Tes

### 4.1 Baseline (WAJIB, sebelum implementasi)

Jalankan Gate 1 (§4.3) terhadap tree TANPA M30 dengan
`timeout 90`. Harus HANG persis seperti M29 (exit 124,
output 0 byte). Simpan (`~/workspace/m30-logs/gate1-baseline.txt`
— cukup catat exit code + ukuran file; tidak perlu menunggu
6 menit). JANGAN biarkan server `veyra devtools` dari run
baseline tertinggal — matikan prosesnya (hati-hati:
`pkill -f "veyra devtools"` JUGA membunuh shell yang
menjalankannya karena pattern cocok dengan command line
shell — pakai `pkill -f "target/debug/veyra devtools"` atau
`kill` PID spesifik dari `ps`).

### 4.2 Tes Rust (baru + perbarui, `crates/veyra-devtools/tests/integration.rs`)

Perbarui `runtime_evaluate_mapping`:
- `({v: 7})` returnByValue:true kini `value == {"v": 7}`
  (objectId tetap ada). Komentar penjelas wajib.

Tes baru (minimal 8, nama `return_by_value_*`):

1. **evaluate_object_value:** `({v: 7, s: "x"})`
   returnByValue:true → `value == {"v":7,"s":"x"}` +
   objectId ada + type object.
2. **evaluate_nested_array:** `({a: [1, 2, {b: 3}]})`
   returnByValue:true → `value` nested utuh; `([1,2])`
   → `value == [1,2]` + `subtype == "array"`.
3. **evaluate_no_value_when_false:** `({v: 7})`
   returnByValue:false → handle-only, `value` absen,
   objectId ada (perilaku lama dipertahankan).
4. **evaluate_function_no_value:** `(function(){})`
   returnByValue:true → handle-only, `value` absen
   (function tidak serializable).
5. **evaluate_node_no_value:** `document.body`
   returnByValue:true → handle-only + `subtype == "node"`,
   `value` absen.
6. **evaluate_circular_no_value:** `(() => { const o = {};
   o.self = o; return o; })()` returnByValue:true →
   handle-only, `value` absen (tidak hang, tidak error).
7. **call_function_on_object_value:** `(function(){ return
   {log: "hi", success: true, value: 42}; })`
   returnByValue:true → `value == {"log":"hi","success":true,"value":42}`
   (ini PERSIS bentuk hasil yang Playwright baca di
   `callOnSelector` — bentuk hasil `textContent`).
8. **call_function_on_no_value_when_false:** fungsi yang
   sama, returnByValue:false → handle-only, `value` absen.
9. **evaluate_primitive_unchanged:** `1+1` → `value: 2.0`,
   `"abc"` → string value, `0/0` → `unserializableValue:
   "NaN"` (regresi guard — perilaku lama).

### 4.3 Gate 1 (PRIMER)

Script yang SUDAH ADA
`crates/veyra-devtools/tests/client/playwright-dom-mo.mjs`
(jangan tulis ulang):

- `page.$('#target')` → `textContent()` == `"Target text"`;
  `page.$$('li')` → 3; `waitForSelector('#late')` →
  `"Late text"`; `locator('#target').textContent()` ==
  `"Target text"`; `boundingBox()` → `{x:0, y:0, width:200,
  height:100}` (±1px); `#hidden` → `boundingBox()` → `null`.
- **Ekspektasi M30: HIJAU, exit 0 — Gate 1 DOM Playwright
  pertama yang hijau.** Bila MASIH MERAH/HANG di method/API
  yang bernama jelas (kandidat yang sudah diketahui dari
  audit M29: global `Element`/`HTMLInputElement`/
  `HTMLFormElement` — `elementText` mengecek `root
  instanceof HTMLInputElement` sebelum loop; atau
  `classList`/`innerText`), itu gap berikutnya (M31),
  M30 tetap DONE — JANGAN kejar di M30.
- Bila Gate 1 HANG lagi: JANGAN tunggu 6 menit — `timeout
  90`, lalu selidiki DENGAN probe raw CDP (seperti M29)
  apakah `value` kini ada; bila `value` ada tapi tetap
  hang, akar masalahnya BUKAN returnByValue — laporkan
  bukti probe-nya, jangan menebak.

### 4.4 Gate 2 (smoke CDP mentah)

Script Node baru
`crates/veyra-devtools/tests/client/cdp-return-by-value.mjs`
(pola `cdp-node-global.mjs` M29):

- Spawn `veyra devtools --port 0`, WS, `Page.enable`,
  `Page.navigate` ke fixture kecil, tunggu load.
- `Runtime.evaluate` returnByValue:true: `({a:1})` →
  `value == {a:1}` + objectId; `([1,2])` → `value == [1,2]`
  + subtype array; `document.body` → tanpa `value` +
  subtype node; `(function(){})` → tanpa `value`;
  `1+1` → `value == 2`.
- `Runtime.callFunctionOn` returnByValue:true:
  `function(){ return {log:"hi",success:true,value:42}; }`
  → `value` utuh.
- Exit 0, output `{"ok":true, ...}`.

### 4.5 Gate 3 — tidak ada

Bukan hot path (satu serialisasi per hasil objek; cap
runtime sudah ada). Alasan dicatat, bukan diukur.

## 5. Baterai penuh (baseline pasca-M29 — harus hijau semua)

- `cargo test --offline` (default): 622 + baru, 0 warning.
- `cargo test --offline --features real-text`: 642 + baru.
- `cargo test --offline --no-default-features`: 622 + baru.
- `cargo test --offline --features real-text -p veyra-paint`: 40/40.
- `cargo test --offline -p veyra-bidi`: 28/28.
- `cargo test --offline -p veyra-devtools`: 49 + baru
  (5 lib + 44 integration + tes baru §4.2).
- `cargo test --offline -p veyra-js --no-default-features`: 9/9
  (cek stub yang BENAR — temuan M23).
- `cargo test --offline -p veyra-js --test window_events`: 20/20.
- `cargo test --offline -p veyra-js --test node_dispatch`: 12/12.
- `cargo test --offline -p veyra-js --test node_global`: 12/12.
- M11 hash byte-identik (`m11_style_hashes_unchanged`,
  `m11_geometry_hashes_unchanged` — bila hash bergerak,
  perubahan SALAH, revert).
- Layout-fuzz release 2000 iterasi, 0 panic.
- Warning baru di file yang disentuh = 0 (warning pre-existing
  BOLEH tetap — catat, jangan klaim sebagai milikmu).
- Catatan: flake lama `m12_probe_layouts_stay_out_of_phases`
  bisa muncul — re-run dulu sebelum menyimpulkan regresi.

## 6. Dokumen

- Baru: `docs/RETURN_BY_VALUE_EVALUATION.md` — §1 ringkasan,
  §2 desain + kontrak, §3 hasil Gate 1/2 + baseline,
  §4 deviasi + batasan (function/node/date/circular →
  handle-only; perilaku Chrome di titik itu TIDAK
  diklaim tanpa bukti; `subtype: "array"` hanya di jalur
  returnByValue), §5–§6 seperti pola M29,
  **§7 Verifikasi mandiri parent — DIKOSONGKAN
  untuk parent**.
- Update: `DEVTOOLS_EVALUATION.md` §3.10 + §4 (hapus klaim
  lama "objects never carry value" di bagian manapun yang
  masih menyatakannya — cari dengan grep, jangan biarkan
  dokumen bertentangan), `COMPATIBILITY.md` (baris
  returnByValue + Playwright DOM gate), `ARCHITECTURE.md`
  §3.34, `ROADMAP.md` (M30 DONE), `ENGINE_DECISIONS.md` §39.
  `BIDI_EVALUATION.md` TIDAK disentuh (tidak ada perubahan
  BiDi).
- `M30_PLAN.md` ini → DONE (status line di atas diperbarui
  setelah verifikasi parent, bukan oleh subagent).
- **JANGAN sentuh `~/MEMORY.md`.** Itu urusan parent.
- Jangan ubah ekspektasi tes lama tanpa komentar yang
  menjelaskan alasannya (pola M23).

## 7. Catatan untuk subagent

- Baca `crates/veyra-devtools/src/server.rs` arm
  `Runtime.evaluate` (~1954) dan `Runtime.callFunctionOn`
  (~2134) + `protocol.rs:264` (`js_value_to_remote_object`)
  + `actor.rs:481` (`serialize_object`) + BiDi
  `maybe_serialize_result` (dispatch.rs:455) SEBELUM
  menulis kode.
- Baca `docs/NODE_GLOBAL_EVALUATION.md` §5 + §7 (bukti
  hang M29 + probe returnByValue parent) + §8 (gap list).
- Jalankan Gate 1 SEBELUM implementasi (baseline §4.1,
  `timeout 90`) dan catat exit code + ukuran output.
  Ingat jebakan M28: harness TIDAK me-rebuild binary —
  jalankan `cargo build` penuh sebelum gate.
- Perhatian `pkill`: JANGAN `pkill -f "veyra devtools"`
  (membunuh shell sendiri) — pakai pattern
  `target/debug/veyra devtools` atau kill PID spesifik.
- Log lengkap (stdout+stderr) tiap command verifikasi ke
  `~/workspace/m30-logs/` (buat direktorinya bila belum ada).
