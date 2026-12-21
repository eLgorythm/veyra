# Evaluasi Milestone 30 — CDP `returnByValue` untuk hasil objek

## 1. Ringkasan

M30 membuat CDP `Runtime.evaluate` dan `Runtime.callFunctionOn`
menghormati `returnByValue: true` untuk hasil objek: bila
hasilnya objek JSON-shaped, RemoteObject kini membawa
`value` (JSON terserialisasi) DI SAMPING `objectId` yang
tetap ada. Sebelum M30 kedua arm mengabaikan `returnByValue`
sama sekali — objek hanya membawa `objectId` tanpa `value`
— sehingga Gate 1 Playwright DOM HANG di `textContent()`
(Playwright membaca `remoteObject.value` → `undefined` →
polling selamanya; bukti lengkap di
`docs/NODE_GLOBAL_EVALUATION.md` §5 + §7).

Sesudah M30, langkah `textContent()` Gate 1 HIJAU
(`[playwright-dom-mo] $ + textContent OK`) — hang M29
RESMI TERTUTUP. Gate 1 berhenti di langkah berikutnya yang
bernama jelas: `page.$$('li')` mengembalikan 0 item, karena
`Runtime.getProperties` TIDAK melaporkan `enumerable`
(deviasi M27 yang kini menjadi blocker — driver Playwright
melewati semua properti tanpa `enumerable: true`). Itu gap
berikutnya (kandidat M31), BUKAN M30 — lihat §8.

## 2. Desain + kontrak

### 2.1 Satu helper, dua arm

Fungsi baru `maybe_add_return_value` di `server.rs`
(sebelum `handle_message`):

```rust
async fn maybe_add_return_value(
    &self,
    target_id: u64,
    object: &mut serde_json::Map<String, Value>,
    value: &JsValue,
    return_by_value: bool,
)
```

Dipanggil di branch `Ok` kedua arm, SETELAH `subtype:
"node"` disisipkan. Bila `return_by_value` dan hasil
`JsValue::Object(id)`, panggil
`actor.serialize_object(target_id, id, u32::MAX)` (mesin
M23, dipakai BiDi lewat `maybe_serialize_result` —
CDP memakai `EngineActor` yang sama, TIDAK ada
EngineCommand baru):

- `Some(json)` → sisipkan `"value": json` (objectId +
  description + subtype dipertahankan). Bila `json`
  adalah array → sisipkan juga `"subtype": "array"`.
- `None` (tidak serializable / id basi / tanpa runtime)
  → handle-only seperti sebelumnya, tanpa `value`.
  JANGAN error, JANGAN nilai palsu.

Primitif tidak berubah (mapping dasar sudah benar).
Node → `serialize_object` mengembalikan `None` → handle-only
+ `subtype: "node"` seperti sebelumnya.

Depth `u32::MAX` (pola BiDi default) — runtime cap 512 +
node budget 100k yang bekerja; nilai siklik/hostile
berakhir di fallback, bukan hang thread engine.

### 2.2 Komentar lama yang salah — diperbarui

- `server.rs` arm `Runtime.evaluate`: komentar "objects
  never carry one in this mapping (no object serialization
  yet)" → diganti penjelasan returnByValue yang benar;
  komentar header "`returnByValue: false` strips
  `value`/`unserializableValue`" (tidak akurat — primitif
  selalu membawa value) juga diperbaiki.
- `server.rs` arm `Runtime.callFunctionOn`: komentar
  "`returnByValue` needs no stripping here either … so it
  is not read" → diganti dengan pembacaan param yang nyata.
- `protocol.rs` (`js_value_to_remote_object`): "NO `value`
  (CDP omits it for objects)" → "NO `value` HERE: a
  serialized `value` is added by the caller (M30) only
  when the client asked for `returnByValue: true`".
- Tidak ada perubahan `veyra-js` / `veyra-dom` /
  `veyra-layout` / `veyra-css` / `veyra-bidi`.

### 2.3 Perilaku Chrome yang ditiru (dan yang tidak)

- `returnByValue: true` + hasil serializable → `value`
  (JSON) + `objectId` TETAP ADA (lebih Chrome-like;
  Playwright hanya membaca `.value`).
- `returnByValue: true` + hasil TIDAK serializable
  (function, node, date, circular, getter-throws) →
  handle-only TANPA `value` (perilaku lama — jujur, bukan
  error, bukan nilai palsu). Apakah Chrome di titik ini
  berbeda TIDAK diklaim (tidak ada Chrome di sandbox
  untuk membuktikan).
- `returnByValue: false` / absen → perilaku lama,
  byte-identik (dijaga tes §3).

## 3. Tes Rust (9 baru + 1 diperbarui, `crates/veyra-devtools/tests/integration.rs`)

`runtime_evaluate_mapping` DIPERBARUI (pola M23, dengan
komentar penjelas): `({v: 7})` returnByValue:true kini
`value == {"v": 7.0}` (objectId tetap ada). Catatan:
serde_json mem-parse angka server sebagai float — bandingkan
dengan literal float (`7.0`, bukan `7`); tiga tes baru
sempat gagal pertama kali persis karena ini (implementasi
benar, ekspektasi tes salah — diperbaiki, lalu 9/9).

1. `return_by_value_evaluate_object_value` — `({v: 7, s:
   "x"})` → `value == {"v":7.0,"s":"x"}` + objectId.
2. `return_by_value_evaluate_nested_array` — nested utuh;
   `([1,2])` → `value == [1.0,2.0]` + `subtype == "array"`.
3. `return_by_value_evaluate_no_value_when_false` —
   handle-only, `value` absen, objectId ada.
4. `return_by_value_evaluate_function_no_value` —
   handle-only, `value` absen.
5. `return_by_value_evaluate_node_no_value` —
   handle-only + `subtype == "node"`, `value` absen
   (fixture dinavigasi dulu).
6. `return_by_value_evaluate_circular_no_value` —
   handle-only, `value` absen, tidak hang, tidak error.
7. `return_by_value_call_function_on_object_value` —
   bentuk PERSIS Playwright `{log:"hi",success:true,
   value:42}` → `value` utuh.
8. `return_by_value_call_function_on_no_value_when_false`
   — handle-only, `value` absen.
9. `return_by_value_evaluate_primitive_unchanged` —
   `1+1` → `value: 2.0`, `"abc"` → string, `0/0` →
   `unserializableValue: "NaN"` (regression guard).

Jalankan pertama: **6/9** — 3 gagal hanya karena literal
int vs float di ekspektasi tes; sesudah perbaikan: **9/9,
exit 0** (log `~/workspace/m30-logs/test-return-by-value.txt`).

## 4. Deviasi + batas (dicatat, bukan disembunyikan)

1. **Function/node/date/circular/getter-throws →
   handle-only tanpa `value`** — perilaku Chrome di titik
   ini tidak diklaim tanpa bukti (lihat §2.3).
2. **`subtype: "array"` hanya di jalur returnByValue** —
   handle form (returnByValue:false) tetap tanpa subtype
   array, seperti sebelumnya.
3. **Tidak ada `preview`** — tetap tidak ada (seperti M21).
4. **Tanpa `Runtime.getProperties` `enumerable`** — BUKAN
   bagian M30; itu gap berikutnya (§8.1). M27 mencatatnya
   sebagai deviasi ("Boa 0.22 exposes no descriptor query,
   and fabricating it would be a lie") — M31 harus
   memutuskan apakah enumerabilitas bisa diturunkan dari
   enumerasi key Boa (bukan fabrikasi) atau memang butuh
   query deskriptor.

## 5. Real-client results

### Baseline (sebelum implementasi)

Gate 1 terhadap tree TANPA M30 (log
`~/workspace/m30-logs/gate1-baseline.txt`, `timeout 90`,
`cargo build` penuh dulu — jebakan M28 diingat):
```
exit=124, output 0 bytes (hang, persis M29)
```

### Gate 1 — Playwright DOM (`playwright-dom-mo.mjs`): textContent HIJAU, berhenti di `$$`

Sesudah implementasi + `cargo build` penuh (log
`~/workspace/m30-logs/gate1.txt`):
```
[playwright-dom-mo] $ + textContent OK
FAIL $$ li: expected 3, got 0
```
Exit 1 — BUKAN hang (selesai dalam ~10 detik; baseline
~90 detik timeout). **Hang M29 RESMI TERTUTUP:**
`textContent()` kini mengembalikan `"Target text"`.

Akar `$$` (diselidiki subagent dengan probe raw CDP,
log `/tmp/m30-v-probe-qsa.txt` + `/tmp/m30-v-probe-enum.mjs`
— script probe dihapus sesudahnya, log tersimpan):

1. Driver `queryAll` (coreBundle.js:22269): `callOnSelectorHandle`
   (returnByValue:false → array handle) +
   `arrayHandle.internalGetProperties()` → `getProperties`
   (coreBundle.js:37350, CDP context): mengirim
   `Runtime.getProperties {objectId, ownProperties: true}`,
   lalu **melewati semua properti dengan
   `!property.enumerable || !property.value`**
   (coreBundle.js:37356-37358).
2. Veyra `Runtime.getProperties` (server.rs:2316, M27)
   membangun `{"name", "value"}` TANPA field
   `enumerable` — komentar M27: "Enumerability is NOT
   reported: Boa 0.22 exposes no descriptor query, and
   fabricating it would be a lie."
3. Probe dengan `ownProperties: true` persis seperti
   Playwright: array `querySelectorAll("li")` mengembalikan
   4 own properties (`"0"`, `"1"`, `"2"`, `"length"`) —
   TIDAK SATU PUN membawa `enumerable` → filter driver
   membuang semuanya → 0 element handle → `$$` → `[]`.
   (Koreksi parent: teks §5 ini awalnya menulis "3 own
   properties ('0','1','length')" — salah hitung, log probe
   sendiri menunjukkan 4: `"0"`, `"1"`, `"2"`, `"length"`.)
   (Probe kontrol: `getProperties` tanpa `ownProperties`
   mengembalikan indeks `"0"`,`"1"`,`"2"` dengan
   `subtype: "node"` + `length: 3` — isi propertinya
   BENAR, hanya flag-nya yang hilang.)
4. Jadi `$$` gagal BUKAN di returnByValue dan BUKAN di
   querySelectorAll (plain evaluate
   `document.querySelectorAll("li").length` → `value: 3`).

**Gap berikutnya yang bernama (kandidat M31):
`Runtime.getProperties` harus melaporkan `enumerable`.**
Per plan §4.3, M30 TIDAK mengejarnya — ini di luar
scope M30 (bukan returnByValue).

### Gate 2 — raw CDP (`cdp-return-by-value.mjs`, baru): HIJAU

```
{"ok":true}
```
Exit 0 (log `~/workspace/m30-logs/gate2.txt`): evaluate
objek → `value` + objectId; array → `value` + subtype
array; node → tanpa `value` + subtype node; function →
tanpa `value`; primitif → `value`; returnByValue:false →
tanpa `value`; callFunctionOn bentuk Playwright →
`value` utuh.

### Gate 3

Tidak ada (alasan dicatat): bukan hot path (satu
serialisasi per hasil objek; cap runtime sudah ada) —
sama seperti M25/M26/M27/M28/M29.

## 6. Baterai penuh (§5 plan) — semua run saya sendiri

- **Default** (`cargo test --offline`, log
  `~/workspace/m30-logs/test-default.txt`): **631/631,
  0 failed, 0 warning**, exit 0 (622 + 9 baru M30).
  M11 hash byte-identik.
- **Real-text** (`cargo test --offline --features real-text`,
  log `test-real-text.txt`): **651/651, 0 failed**,
  exit 0; M11 hash byte-identik. 2 baris warning =
  1 pre-existing (`veyra-paint` tests/raster.rs:241
  `unused_mut`) + baris ringkasannya. Run pertama sempat
  exit 101 di flake lama
  `m12_probe_layouts_stay_out_of_phases` (layout.rs:2537,
  "this fixture runs probe layouts" — flake yang sama
  seperti M28); tes itu lolos 3/3 di re-run isolasi, dan
  re-run PENUH real-text hijau 651/651 — bukan regresi.
- **No-default** (`cargo test --offline --no-default-features`,
  log `test-no-default.txt`): **631/631, 0 failed**,
  exit 0; M11 hash byte-identik. 16 baris warning =
  15 pre-existing dead-code fuzz-helper `veyra-cli` +
  ringkasan. (Catatan M23 tetap berlaku: run workspace
  no-default TIDAK menguji stub build karena feature
  unification — cek stub yang benar di bawah.)
- **Paint real-text** (`cargo test -p veyra-paint --features
  real-text`, log `test-paint-real-text.txt`): **40/40**,
  0 failed.
- **BiDi** (`cargo test -p veyra-bidi`, log `test-bidi.txt`):
  **28/28**, 0 failed, 0 warning.
- **DevTools** (`cargo test -p veyra-devtools`, log
  `test-devtools.txt`): **58 total = 5 lib + 53
  integration** — integration 44 + 9 baru M30.
- **Stub** (`cargo test -p veyra-js --no-default-features`,
  log `test-stub.txt`): **9/9**, 16 baris warning
  pre-existing stub-build (pola M23).
- **window_events** (`cargo test -p veyra-js --test
  window_events`, log `test-window-events.txt`):
  **20/20**, 0 warning.
- **node_dispatch** (`cargo test -p veyra-js --test
  node_dispatch`, log `test-node-dispatch.txt`):
  **12/12**, 0 warning.
- **node_global** (`cargo test -p veyra-js --test
  node_global`, log `test-node-global.txt`):
  **12/12**, 0 warning.
- **Fuzz release** (`./target/release/veyra fuzz
  --iterations 2000 --seed 42`, log `fuzz-release.txt`):
  **2000/2000, 0 panics**, slowest 9.155 µs (#909),
  exit 0. Binary release di-build ulang sesudah semua
  perubahan M30 (`build-release.txt`, exit 0).

## 7. Verifikasi mandiri parent (2026-11-08, run sendiri — bukan angka subagent)

Semua angka di bawah adalah hasil run parent (log `/tmp/m30-v-*.txt`),
bukan angka subagent. Subagent TIDAK menyentuh `~/MEMORY.md`
dan TIDAK mengubah `M30_PLAN.md` (masih DIGAS sampai parent flip
di bawah).

**Baterai (semua exit 0 kecuali flake yang dijelaskan di bawah):**
- Default: **631/631, 0 failed, 0 warning** (622 + 9 baru).
- Real-text: **651/651, 0 failed**; 2 baris warning =
  pre-existing `veyra-paint` raster.rs:241 + ringkasan.
- No-default: run pertama exit 101 — flake lama
  `m12_probe_layouts_stay_out_of_phases` (layout.rs:2537,
  "this fixture runs probe layouts", 520 passed + 1 failed,
  run berhenti di binary itu); tes itu lolos **3/3** di
  re-run isolasi, dan **re-run PENUH no-default hijau
  631/631, 0 failed**, 16 baris warning = 15 pre-existing
  dead-code fuzz-helper `veyra-cli` + ringkasan. Bukan regresi.
- Paint real-text: **40/40**. BiDi: **28/28**.
- DevTools (`-p veyra-devtools`): **58/58** (5 lib + 53
  integration); ke-9 tes `return_by_value_*` lolos di dalam
  default run (53/53 di binary integration devtools).
- Stub (`-p veyra-js --no-default-features`): **9/9**.
- `window_events`: **20/20**. `node_dispatch`: **12/12**.
- `node_global`: **12/12**.
- M11 hash byte-identik di ketiga run (style + geometry).
- Fuzz release (`./target/release/veyra fuzz --iterations 2000
  --seed 42`): **2000/2000, 0 panics**, slowest 32.045 µs
  (#1460) — angka agent 9.155 µs (#909) = varians VM.

**Kode (dibaca parent):** helper `maybe_add_return_value`
(server.rs:1059) — return dini bila bukan returnByValue /
bukan objek; `serialize_object(target_id, id, u32::MAX)`;
`None` → handle-only; array → `subtype: "array"`; sisipkan
`value`. Dipanggil di branch `Ok` KEDUA arm SETELAH
`subtype: "node"` disisipkan (evaluate ~2078, callFunctionOn
~2230) — node tidak pernah dapat `value` karena serialize
mengembalikan None. `returnByValue` dibaca di kedua arm
(default false). Komentar lama yang salah diperbarui di
kedua arm + protocol.rs:261 ("`returnByValue: true` and the
object is JSON-shaped"); grep akhir parent: tidak ada klaim
"objects never carry value" tersisa di src. Scope bersih:
hanya 3 file berubah di jendela M30 (mtime-check) — semua
di `veyra-devtools` (server.rs, protocol.rs, integration.rs);
tidak ada perubahan `veyra-js`/`dom`/`layout`/`css`/`bidi`.
Tes `runtime_evaluate_mapping` diperbarui dengan komentar
penjelas (pola M23).

**Gate 2 (parent, `cdp-return-by-value.mjs`): HIJAU, exit 0,
`{"ok":true}`** — byte-identik dengan output agent.

**Gate 1 (parent, `playwright-dom-mo.mjs`): TIDAK LAGI HANG —
`[playwright-dom-mo] $ + textContent OK`, lalu `FAIL $$ li:
expected 3, got 0`, exit 1, selesai ~9 detik.** Hang M29
RESMI TERTUTUP.

**Akar `$$` DIBUKTIKAN parent dengan probe raw CDP sendiri**
(`/tmp/m30-v-probe-enum.mjs`, output `/tmp/m30-v-probe-enum.txt`,
script dihapus sesudahnya):
- `document.querySelectorAll("li").length` lewat jalur value
  → `3` (array-nya BENAR).
- `Runtime.getProperties` dengan `ownProperties: true`
  (persis seperti driver Playwright) → 4 properti
  (`"0"`, `"1"`, `"2"`, `"length"`), semuanya membawa
  `value`, TIDAK SATU PUN membawa `enumerable`.
- Filter driver (`coreBundle.js`, diverifikasi parent:
  `if (!property.enumerable || !property.value) continue;`)
  → **0 properti lolos** → `$$` → `[]`. Persis FAIL Gate 1.
- Server mengonfirmasi (server.rs:2310): arm getProperties
  membangun `{"name", "value"}` tanpa `enumerable`, komentar
  M27: "Enumerability is NOT reported: Boa 0.22 exposes no
  descriptor query, and fabricating it would be a lie."
- Koreksi hitungan di §5: teks awal menulis "3 own
  properties ('0','1','length')" — salah hitung; log probe
  agent sendiri menunjukkan 4 (`"0"`, `"1"`, `"2"`,
  `"length"`), sama seperti probe parent. Sudah diperbaiki di §5.
**M30 tetap DONE per plan §4.3** (returnByValue terbukti
tes Rust + Gate 2 + textContent Gate 1; `$$` adalah gap
berikutnya, di luar scope). Gap berikutnya yang bernama:
**`Runtime.getProperties` harus melaporkan `enumerable`**
(kandidat M31, §8.1) — M31 harus memutuskan sumber
kebenarannya (apakah enumerasi key Boa sudah menyiratkan
enumerable, atau butuh query deskriptor), bukan sekadar
menandai semua `true`.

## 8. Gap berikutnya (kandidat M31)

1. **`Runtime.getProperties` `enumerable`** (paling
   mendesak — memblokir `page.$$`, `waitForSelector`,
   `locator`, dan semua jalur yang membaca array handle
   lewat `internalGetProperties`): tiap properti harus
   membawa `enumerable: true/false` yang benar. Desain
   M31 harus memutuskan sumber kebenarannya (apakah
   enumerasi key Boa sudah menyiratkan enumerable, atau
   butuh query deskriptor) — JANGAN sekadar menandai
   semua `true`.
2. Global `Element` / `HTMLInputElement` /
   `HTMLFormElement` / `HTMLTextAreaElement` /
   `instanceof` untuk semuanya (pemakaian di
   `coreBundle.js` sudah dipetakan di plan M29 §2.3).
3. `classList`, `innerText`, `contains`, `document.head`,
   `shadowRoot`, `createDocumentFragment` — kandidat bila
   Gate 1 berhenti di salah satunya.
4. BiDi `browsingContext.locateNodes` (jalur Puppeteer —
   milestone terpisah, bukan M31 otomatis).

## 9. Referensi

- Plan: `docs/M30_PLAN.md` (status: DIGAS El 2026-11-08
  18:30 WIB).
- Tes: `crates/veyra-devtools/tests/integration.rs`
  (9 tes `return_by_value_*` + `runtime_evaluate_mapping`
  diperbarui).
- Gate 2: `crates/veyra-devtools/tests/client/cdp-return-by-value.mjs`.
- Gate 1: `crates/veyra-devtools/tests/client/playwright-dom-mo.mjs`
  (tidak diubah).
- Driver Playwright 1.65.0 `coreBundle.js`:
  `queryAll` (:22269), `internalGetProperties` (:21125),
  CDP `getProperties` (:37350, filter `enumerable`
  :37356-37358), `_callOnSelectorInternal` (:22410).
- Mesin serialisasi: `Engine::serialize_object`
  (engine-api lib.rs:670), `EngineActor::serialize_object`
  (devtools actor.rs:481), BiDi `maybe_serialize_result`
  (bidi dispatch.rs:455).
