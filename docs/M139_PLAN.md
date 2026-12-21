# M139 — PLAN: Paket follow-up (6 item) — preflight ACAO + null-prefix import map + resolve() arity + pin (0,0) M131 + outerHTML setter/XMLSerializer worker + navigator.userAgentData

## §0. Summary

El 2026-11-24 16:54 WIB (main chat): **"Oke follow up cors 1
dulu"** — pilihan C dari tawaran A/B/C (A = CORS Tier 2,
B = credentials channel, C = follow-up murah dulu). Bundle
ini dikerjakan DULU, sebagai SATU milestone M139; CORS Tier 2
dan credentials channel DITUNDA (bukan dibatalkan), M79 dan
Bab IV tetap parkir.

Enam item, satu builder, satu eval doc, satu ronde verifikasi.
Tiap item kecil dan self-contained, tapi tersebar di lima
area (`cors.rs`, `import_map.rs`, `loader.rs`, `runtime.rs` /
exceptionDetails, `bindings.rs` + `worker_bindings.rs`,
`build_navigator`). Target: jscompat **76 → 78** (2 cek baru:
userAgentData + outerHTML setter); regresi **168 → 170**
(2 gate baru via globs); battery delta = jumlah test baru
yang dinamai di §3 (bukan ditemukan belakangan).

## §1. Problem and evidence (audit done before any plan)

### §1.1 Preflight `Allow-Origin` tidak dicek (M138 §7.4)
`validate_preflight_response` (`cors.rs:272-307`) memeriksa
status + Allow-Methods + Allow-Headers (+ aturan `*`-dengan-
`include`), tapi TIDAK PERNAH membaca `Access-Control-Allow-
Origin` pada respons preflight. Fetch Standard §4.8
menjalankan CORS check (§4.10) juga pada respons preflight.
Dampaknya terbatas (header preflight tak pernah terekspos ke
JS; respons utama tetap lewat §4.10 penuh) — tapi satu
request utama ekstra terkirim ke server yang preflight-nya
seharusnya gagal. Validator punya `credentials_include`
tapi tidak punya `origin` — signature-nya harus ditambah
`origin: &str`. Catatan penting: gate M138 SUDAH mengirim
ACAO `*` di SEMUA respons preflight-nya — cek baru ini
tidak boleh memecahkan gate M138 (guard regresi, §4).

### §1.2 Null prefix import map tidak memblokir (M136 §7)
`ImportMap::lookup` (`import_map.rs:79-108`): exact-key
`null` → `Blocked` (benar). Tapi loop prefix (:91-94)
`let ImportMapValue::Url(prefix_url) = value else {
continue; }` — key prefix bernilai `null` DI-SKIP
seluruhnya. Spek import maps: prefix terpanjang yang
cocok menentukan hasil; kalau prefix terpanjang itu
`null`, resolusi GAGAL. Bug hari ini: prefix `null` yang
lebih panjang kalah dari prefix URL yang lebih pendek
(yang seharusnya tidak menang).

### §1.3 `import.meta.resolve()` 0-arg tanpa pesan arity (M135 §5.4)
Closure `resolve` (`loader.rs:313-329`): argumen hilang
(`args.first()` = None) dikonversi seperti `undefined`
→ TypeError bare-specifier. Chrome melempar WebIDL arity
TypeError. Pesan yang dipakai: `Failed to execute
'resolve' on 'ImportMeta': 1 argument required, but only
0 present.` — bentuk WebIDL standar (pola yang sama
terbukti di hasil pencarian web: `Failed to execute
'<name>': 1 argument required, but only 0 present.`);
nama interface `ImportMeta` mengikuti blok WebIDL
`ImportMeta` di HTML Standard. Builder WAJIB memverifikasi
wording ini terhadap teks live HTML Standard sebelum
fixed-tree run; kalau spek berkata lain, koreksi dicatat
di eval doc (bukan ditebak diam-diam). Arity dicek
SEBELUM cek base-URL (WebIDL memeriksa arity sebelum
body fungsi jalan).

### §1.4 Pin (0,0) M131 — dua sub-kasus, satu butuh audit mendalam
`JsError { line, column }` (1-based, `runtime.rs:138-145`)
diisi `boa_error_to_js` via `parse_boa_error_position`
(frame-first, tiga bentuk) atau jalur module-rejection
(`runtime.rs:3340-3362`): posisi hanya dari `.stack` milik
reason; reason primitif tidak punya `.stack` → (None, None)
→ (0,0) yang jujur. Gate M131 sudah mem-pin: cek 5
(module throw primitif via dynamic `import()`) = (0,0)
PINNED; cek 6 (SyntaxError langsung via `script.evaluate`)
= (0,4) — posisi NYATA lewat bentuk (3) `at line 1, col 7
(native)`. Yang BELUM terjawab oleh audit parent:
(a) **module-primitif**: pin-nya hanya hidup di raw gate,
belum ada engine test yang mengunci (None, None) → (0,0)
untuk reason primitif di `run_module`;
(b) **parse-error halaman** (bukan evaluate): `<script>`
dengan syntax error di halaman — apakah error-nya sampai
ke `exceptionDetails` lewat `boa_error_to_js` (posisi
nyata, seperti cek 6) atau lewat `JsError::new(...)`
((0,0) padahal Boa punya posisi)? Jalur `run_scripts` /
koleksi belum diaudit untuk ini.
Aturan keputusan (mengikat, §3.4): audit dulu dengan probe
script SEBELUM menulis gate; ekstrak posisi nyata di mana
Boa menyediakannya, pin (0,0) di engine test + gate di
mana Boa tidak menyediakannya. JANGAN PERNAH memfabrikasi
posisi. Kalau audit membuktikan (0,0) sudah benar di kedua
sub-kasus, item ini = pin di engine test saja, tanpa
perubahan perilaku — dan itu dicatat sebagai hasil, bukan
kegagalan.

### §1.5 outerHTML setter + XMLSerializer di worker (M129)
Getter `outerHTML` (`bindings.rs:1954-1962`) getter-only
di Node prototype; setter adalah follow-up yang tercatat.
Setter `innerHTML` tepat di atasnya adalah pola yang
ditiru (fragment parsing + ganti node). Aturan spek:
node tanpa parent → no-op; parent adalah Document →
`NoModificationAllowedError`; selain itu ganti node
dengan anak-anak fragment hasil parse.
Worker (`worker_bindings.rs:895+`, `install_worker_globals`):
global worker berisi `self`, `console`, `URL`, `Event`,
`CustomEvent`, `MessageEvent`, … — TIDAK ADA DOM (tidak
ada `document`, Node, atau Element). Jadi `XMLSerializer`
di worker = konstruktornya HADIR (reuse
`build_xml_serializer_proto` + konstruktor dari
`bindings.rs`, pola yang sama seperti `build_console` /
`build_url_constructor` yang sudah dipakai worker), `new
XMLSerializer()` jalan, `serializeToString` melempar
TypeError untuk input non-node — karena worker TIDAK
BISA menghasilkan node (postMessage Tier 1 hanya JSON).
Serialisasi node nyata di worker butuh DOM di worker:
milestone terpisah, BUKAN item ini. Jangan dipalsukan.

### §1.6 `navigator.userAgentData` belum dibangun (M134 follow-up)
`build_navigator` (`bindings.rs:7190-7210`) hanya punya
tiga accessor: `maxTouchPoints`, `userAgent`, `platform`.
`userAgentData` tidak ada. Nilai truth-first (mengikuti
keputusan M134: tanpa spoofing Chrome):
- `brands`: `[{brand: "Veyra", version: "0"}]`
  (UA string `Veyra/0.1 …` → major version `"0"`).
- `mobile`: `false`.
- `platform`: `"Linux"`.
- `getHighEntropyValues(hints)`: Promise; hint yang
  diminta dikembalikan: `platform` `"Linux"`,
  `platformVersion` `""` (tidak diketahui — kosong yang
  jujur), `architecture` `"x86"` (nilai spek untuk
  x86_64), `model` `""` (desktop, tanpa model),
  `uaFullVersion` `"0.1"`, `bitness` `"64"`. Hint tak
  dikenal diabaikan. 0-arg → TypeError (argumen wajib,
  WebIDL); non-array → TypeError.
Main realm saja — `navigator` di worker ABSEN seluruhnya
(M134 follow-up terpisah, bukan item ini).

## §2. Design (per item)

### §2.1 Preflight ACAO check
`validate_preflight_response` mendapat parameter `origin:
&str`; setelah cek status/metode/header, jalankan
`cors_check(origin, credentials_include,
response_headers)` pada respons preflight. Error-nya
dibungkus sebagai kegagalan preflight (`"CORS preflight
failed: <pesan cors_check>"`) — wording dibedakan dari
kegagalan check respons utama. Call site
(`bindings.rs:5173`) mengoper `origin` yang sama dengan
yang dipakai CORS check utama. Hanya preflight SUKSES yang
di-cache (tidak berubah). Gate M138 harus tetap lolos
utuh tanpa perubahan (respons preflight-nya sudah
ber-ACAO `*`).

### §2.2 Null prefix import map
`lookup`: kumpulkan kecocokan prefix terbaik dari SEMUA
key prefix (null ATAU URL) berdasarkan panjang key;
kalau yang terbaik adalah `Blocked` → `Err("bare
specifier blocked by import map: {spec}")`; kalau `Url`
→ resolve seperti sekarang. Exact-key `null` tetap
memblokir (tidak berubah). Prefix `null` yang BUKAN
terpanjang tidak boleh memblokir (prefix URL yang lebih
panjang menang).

### §2.3 resolve() arity
Di closure `resolve`, SEBELUM cek base-URL: `if
args.is_empty()` → `TypeError` dengan pesan arity §1.3.
Satu dan dua argumen tetap seperti sekarang (argumen
kedua diabaikan — WebIDL extra args diabaikan).

### §2.4 Pin (0,0) M131
Audit dulu (probe script, SEBELUM gate ditulis):
- Jalankan modul yang `throw "x"` (primitif) dan modul
  yang `throw new Error("boom")`; catat `exceptionDetails`
  keduanya. Yang kedua SUDAH punya posisi via `.stack`
  — verifikasi; yang pertama harus (0,0).
- Muat halaman dengan `<script>` syntax error di baris
  yang diketahui; catat apakah `exceptionDetails`-nya
  membawa posisi nyata atau (0,0), dan lewat jalur apa
  error itu sampai ke sana.
Keputusan dari hasil audit (dicatat di eval doc §1):
- Posisi nyata tersedia tapi terbuang di satu jalur →
  rute-kan lewat `boa_error_to_js` (atau parser bentuk-3)
  dan gate menegaskan posisi nyatanya.
- Boa tidak menyediakan posisi → pin (0,0) di ENGINE
  TEST (`run_module` reason primitif → (None, None);
  parse-error halaman → (0,0)) + gate.
Tidak ada fabrikasi posisi dalam kasus apa pun.

### §2.5 outerHTML setter + XMLSerializer worker
- Setter `outerHTML` di Node prototype (main realm),
  meniru setter `innerHTML`: parse string sebagai
  fragment (parser HTML yang sama), ganti node dengan
  anak-anak fragment; tanpa parent → no-op; parent
  Document → `NoModificationAllowedError`. Getter tidak
  berubah.
- `XMLSerializer` di `install_worker_globals` (reuse
  konstruktor + proto dari `bindings.rs`): `typeof
  XMLSerializer === 'function'`, `new XMLSerializer()`
  jalan, `serializeToString(non-node)` → TypeError.
  TIDAK ADA serialisasi node di worker (tidak ada DOM).

### §2.6 navigator.userAgentData
Getter `userAgentData` di `build_navigator` (main realm):
objek dengan `brands` (array objek `{brand, version}`
— identity-stable seperti `classList`? TIDAK: objek
baru tiap akses, mengikuti pola `navigator` biasa;
`brands` adalah array biasa), `mobile`, `platform`,
dan `getHighEntropyValues(hints)` yang mengembalikan
Promise berisi objek dengan hint yang diminta (§1.6).
Nilai-nilai di §1.6 adalah spesifikasi, bukan tebakan
builder.

## §3. Implementation

1. **Audit dulu (item §1.4):** probe script untuk dua
   sub-kasus; hasilnya ditulis di eval doc §1 SEBELUM
   gate item 4 ditulis.
2. **Engine tests** (jumlah total dinamai di sini —
   builder menghitung ulang dan mencatat delta pasti di
   eval doc §3.2; estimasi ~17):
   - `cors.rs`: preflight tanpa ACAO ditolak; preflight
     ACAO `*` + `include` ditolak; preflight ACAO cocok
     + `include` lolos (3).
   - `import_map`: prefix `null` terpanjang memblokir;
     prefix URL lebih panjang mengalahkan prefix `null`
     lebih pendek (2).
   - `loader`/`runtime`: `resolve()` 0-arg → pesan
     arity; 1-arg tetap jalan (2).
   - `runtime`/`protocol`: module-primitif → (None,
     None) di `run_module`; parse-error halaman → hasil
     audit §2.4 (2).
   - `bindings`: outerHTML setter ganti node; tanpa
     parent no-op; parent Document throw (3).
   - `worker_bindings`: `XMLSerializer` ada di worker,
     konstruksi jalan, serialize non-node TypeError (3).
   - `navigator`: userAgentData brands/mobile/platform;
     getHighEntropyValues subset + hint tak dikenal
     diabaikan + 0-arg TypeError (3 — boleh digabung
     jadi 2 test fn, dicatat).
3. **Fixture + jscompat:** `browser-apis.html` dapat
   marker baru untuk userAgentData (`navigator-ua`)
   dan outerHTML setter (`outerhtml-set`); DUA cek baru:
   `'(F) navigator.userAgentData brands/mobile/platform
   + getHighEntropyValues'` dan `'(F) outerHTML setter
   replaces the element'`. jscompat 76 → **78**,
   deferred 0.
4. **Docs:** matrix — baris import maps (row 100)
   dicatat perbaikan null-prefix (status tetap
   IMPLEMENTED); baris 128 CORS tetap PARTIAL (cek
   preflight ACAO adalah pelengkap Tier 1, bukan
   perubahan status); baris navigator/userAgentData
   (builder yang menemukan nomornya) diperbarui;
   results-doc (F) +2 baris. Headline + §J tetap
   snapshot 2026-11-22 (M132 §7.7 re-baseline masih
   terbuka).

## §4. Gates

Dua gate script baru (bentuk M132–M138), masing-masing
12 cek (2 per item):

- `crates/veyra-bidi/tests/client/puppeteer-followup-m139-bidi.mjs`
- `crates/veyra-devtools/tests/client/playwright-followup-m139.mjs`

1. Preflight: PUT dengan respons preflight TANPA ACAO
   (Allow-Methods OK) → fetch ditolak `"CORS preflight
   failed"`.
2. Preflight: PUT dengan ACAO `*` + `credentials:
   'include'` → ditolak (wildcard tidak berlaku dengan
   credentials — check §4.10 pada respons preflight).
3. Import map: prefix `null` terpanjang → dynamic
   `import()` ditolak `"blocked by import map"`.
4. Import map: prefix URL lebih panjang mengalahkan
   prefix `null` lebih pendek → import resolve.
5. `import.meta.resolve()` 0-arg → TypeError dengan
   pesan arity (`"1 argument required, but only 0
   present"`).
6. `import.meta.resolve("./x.js")` 1-arg tetap resolve
   ke URL absolut (kontrol, tanpa regresi).
7. Module-primitif: `exceptionDetails` (0,0) PINNED —
   ATAU posisi nyata bila audit §2.4 membuktikan Boa
   menyediakannya (gate menegaskan hasil audit; alasan
   dicatat — preseden M112 untuk koreksi gate
   beralasan).
8. Parse-error halaman: `exceptionDetails` membawa
   posisi nyata (bila audit §2.4 menemukannya) ATAU
   (0,0) PINNED (bila Boa tidak menyediakannya) —
   sama seperti cek 7, gate menegaskan hasil audit.
9. outerHTML setter: `div#x` diganti `<p id=y>` →
   `#x` hilang, `#y` ada, `parent.innerHTML` berubah.
10. outerHTML setter: node tanpa parent → no-op
    (nilai `outerHTML` tetap, tidak throw).
11. Worker: `typeof XMLSerializer === 'function'`,
    `new XMLSerializer()` jalan,
    `serializeToString({})` → TypeError.
12. userAgentData: `brands[0].brand === 'Veyra'`,
    `mobile === false`, `platform === 'Linux'`,
    `await getHighEntropyValues(['platform',
    'uaFullVersion'])` mengembalikan platform +
    uaFullVersion yang diminta.

Negative control (WAJIB, di tree yang belum diubah):
**0/12 keduanya**. Tiap cek harus gagal karena perilaku
lama: cek 1/2 lolos di tree lama (preflight tanpa ACAO
diterima) — gagal karena tidak ada penolakan; cek 3/4
gagal karena prefix null di-skip (cek 3 resolve, cek 4
resolve juga — keduanya gagal dengan alasan berbeda);
cek 5 gagal karena 0-arg melempar pesan bare-specifier
(bukan arity); cek 7/8 gagal bila perilaku lama
memberi (0,0) di tempat yang seharusnya berposisi,
atau lolos dengan alasan salah bila pin-nya sudah ada
— BACA log negctl penuh dan koreksi gate BILA perlu
SEBELUM fixed-tree run (preseden M112); cek 9 gagal
karena setter tidak ada (assignment diam-diam tidak
berpengaruh / throw); cek 11 gagal karena
`XMLSerializer` undefined di worker; cek 12 gagal
karena `userAgentData` undefined. Cek 6 dan 10 adalah
kontrol (lolos di tree lama by design) — keduanya
harus TERCATAT sebagai kontrol, bukan sebagai bukti.
Jika ada cek NON-kontrol yang lolos di tree lama,
gate dikoreksi SEBELUM fixed-tree run dan koreksinya
dicatat.

## §5. Deviations / follow-ups (open, recorded here)

- **Credentials channel** (opsi B) — DITUNDA oleh El,
  bukan dibatalkan. `omit` tetap tidak menekan cookie.
- **CORS Tier 2** (opsi A) — DITUNDA oleh El, bukan
  dibatalkan. Module loader tetap tanpa CORS.
- **DOM di worker** — tidak ada; `XMLSerializer`
  worker hanya konstruktor + type-check. Serialisasi
  node nyata di worker butuh DOM di worker (milestone
  terpisah).
- **`getHighEntropyValues` hint baru** (`formFactors`,
  `wow64`, …) — tidak dibangun; follow-up.
- M79, Bab IV, `navigator` worker — tetap parkir.
- M132 §7.7 results-doc headline re-baseline masih
  terbuka; M135 §5.4 (item ini), M136 §7 (item ini),
  M131 (0,0) (item ini) DITUTUP oleh milestone ini.

## §6. Verification (parent, after build)

Own runs: builds debug + release; gates 12/12 both +
negctl 0/12 both (dibaca penuh); engine tests (jumlah
baru dinamai di §3, diverifikasi per nama); battery
(delta = jumlah test baru); regresi (+2 via globs —
168 → 170); raw 16/16; Gate 3 23/23; probe 11/11
keduanya; old probe 3/3 (flake Wikipedia → proof bila
muncul); jscompat **78/0/0 both**. Log di
`~/workspace/m139-logs/` (builder) dan
`~/workspace/m139-logs-v/` (parent); driver disalin
dari `m138-logs-v/`, `L=` diupdate di KEEMPAT driver
DAHULU, lalu di-diff. Setelah M139 DONE dan
terverifikasi, parent melapor ke El — pilihan
berikutnya (Tier 2 vs credentials channel) dibuka
lagi di main chat, BUKAN diputuskan di sini.
