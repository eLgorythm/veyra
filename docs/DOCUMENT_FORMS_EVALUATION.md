# M162 — `input.name` / `placeholder` + `document.forms` + `form.elements` — Evaluation

## §0. Plan

Plan otoritatif: `docs/M162_PLAN.md` (audit parent 2026-12-04). Scope
**chain item 6 dari 25**: `input.name` / `input.placeholder` /
`input.form` / `form.name` / `form.elements` + `form.length` +
index/named getters + past names map + `RadioNodeList.value` / dua
collection type baru (`HTMLFormControlsCollection`, `RadioNodeList`) /
form owner via `form="id"` + owner-matching menggantikan descendants
walk di submission / `FormData` / reset / `output.form` +
`output.name` / `document.forms`. Spec: HTML Standard live text
(dibaca 2026-12-03, `dom.html` §3.1.7, `input.html` §4.10.5,
`forms.html` §4.10.3, §4.10.18.3, §4.10.19.1, `common-dom-interfaces`
§2.5.2.2).

Gap: `document.forms` / `form.elements` / `input.form` TIDAK ADA
sama sekali — akses `.length` = TypeError; `input.name` /
`placeholder` / `form.name` hanya own property biasa (set tidak
merefleksikan ke atribut); kontrol di luar form lewat `form="id"`
TIDAK ikut submission / `FormData` / reset. Matrix: baris
`` `input.name` / `placeholder` `` `NOT_IMPLEMENTED`
(`TEST_CAPABILITY_MATRIX.md`); `document.forms` /
`form.elements` belum ada barisnya.

## §1. What shipped

Empat file Rust + 2 gate script + 12 unit test baru. Nol perubahan
parser, nol bump Puppeteer/Playwright.

### `crates/veyra-js/src/runtime.rs`
- `SharedDocState.past_form_names: HashMap<(usize, String), NodeRef>`
  (field + `Default` init) — key `(form pointer, nama)` → node.
  Ditaruh di `SharedDocState` (dibagi main + sandbox realm — M111),
  BUKAN `HostState` per-runtime, supaya map terlihat dari sandbox
  dan tidak hilang saat `release_document`.

### `crates/veyra-js/src/form.rs`
- `owner_form` disatukan (satu sumber kebenaran): listed-only guard +
  resolusi `form="id"` — elemen pertama di tree order yang `id`-nya
  cocok, HANYA bila itu `<form>`, HANYA bila connected (tree root =
  `Document` node); bila tidak, ancestor `<form>` terdekat; bila
  tidak ada, null.
- `form_controls` ditulis ulang dari descendants-walk menjadi
  owner-matching atas set submittable (`input`/`select`/`textarea`/
  `button`) — semua call site (submission, default button, implicit
  submission, reset, `FormData`) otomatis ikut.
- `listed_elements` (listed tags, minus `input type=image`),
  `is_listed_element`, `is_submittable_element`, `tree_root`,
  `ancestor_form` (nearest ancestor `<form>` untuk node APA PUN —
  perlu karena `img` bukan listed dan tidak punya form owner).
- `checkable_value` jadi `pub(crate)`; `check_radio_exclusive`
  diekstrak (radio group uncheck) dan branch radio
  `click_default_action` direfaktor memanggilnya.
- Past names map: `record_past_form_name` /
  `lookup_past_form_name` (validasi lazy: node masih di tree form
  DAN owner-nya masih form itu, bila tidak entri dibuang).
- `resolve_form_named` (langkah 1 listed matches → langkah 2 `img`
  descendants → langkah 3 past names map; satu → `Single` + record,
  banyak → `Multiple(Vec, FormNamedSource::{Listed, Images})`, nama
  kosong → None).
- `radio_list_value` / `set_radio_list_value` (`.value` getter:
  radio checked pertama → atribut `value` atau `"on"` atau `""`;
  setter men-check radio pertama yang value-nya cocok, eksklusif).

### `crates/veyra-js/src/events.rs`
- `form_owner` kini delegate tipis ke `crate::form::owner_form`
  (satu sumber kebenaran; inline-handler scope chain kini melihat
  owner lewat `form="id"` juga).

### `crates/veyra-js/src/collection_bindings.rs`
- `CollectionKind` += `HtmlFormControlsCollection`, `RadioNodeList`;
  `is_html_collection()` diperluas, `is_node_list()` baru (`NodeList`
  | `RadioNodeList`).
- `CollectionFilter` += `FormElements`, `FormControlsNamed(String)`,
  `FormImagesNamed(String)` + arm `evaluate_filter`.
- `collection_proto` memetakan kind baru ke
  `__formcontrolscollection_proto` /
  `__radionodelist_proto`; `collection_named_lookup`
  (HtmlCollection → match pertama; FormControls → semua match →
  `Single`/`Multiple`/`None`, nama kosong tidak pernah match);
  builder `radio_node_list` (live filter).
- Branch `namedItem` kini mengembalikan live `RadioNodeList` saat
  multi-match dan `null` saat nama kosong; getter/setter
  `RadioNodeList.value` dipasang di target; `values`/`keys`/
  `entries`/`forEach` di-gate ke `is_node_list()`; kelima trap
  (`get`/`set`/`delete`/`getOwnPropertyDescriptor`/`has`) memakai
  resolusi named yang sadar-kind via `collection_named_value` /
  `collection_has_named`.

### `crates/veyra-js/src/bindings.rs`
- `define_accessor_full` (enumerable/configurable eksplisit);
  `set_reflected_attribute` (nilai kosong MENGHAPUS atribut, sesuai
  aturan reflect + MutationObserver attributes record +
  `mark_mutated`).
- `install_globals`: `__formcontrolscollection_proto` dirantai ke
  `__htmlcollection_proto`, `__radionodelist_proto` dirantai ke
  `__nodelist_proto`, konstruktor abstrak
  `HTMLFormControlsCollection` / `RadioNodeList` sebagai global.
- `install_input_members`: refleksi `name`/`placeholder` + readonly
  `form`; `install_form_members`: refleksi `name` + `elements`
  (`cached_collection`, `[SameObject]`) + `length` (live dari
  `listed_elements`); `install_output_members`: readonly `form` +
  refleksi `name`; `build_document_proto`: accessor `forms`
  (`cached_collection`, `ByTagName("form")`, `[SameObject]`).
- `form_named_value` + `install_form_index_and_named_accessors` +
  hook di `wrap_node` (lihat §4.1/§4.2): accessor own untuk indeks
  `0..len-1` (enumerable + non-configurable, getter mengevaluasi
  `listed_elements` LIVE tiap baca) dan nama `id`/`name` saat wrap
  (non-enumerable + configurable,
  `LegacyUnenumerableNamedProperties`, getter menjalankan ulang
  algoritma named getter penuh termasuk past names map).

### Gate scripts (2 baru, regresi 227 → 229)
- `crates/veyra-devtools/tests/client/playwright-document-forms.mjs`
  (CDP, 14 checks).
- `crates/veyra-bidi/tests/client/puppeteer-document-forms-bidi.mjs`
  (BiDi, 14 checks — sama).

### Unit test baru (`veyra-js --lib`, 297 → 309)
- 6 di `form.rs`: `owner_form_attribute_cases`,
  `form_controls_owner_matching`, `listed_elements_filter`,
  `radio_list_value_rules`, `past_names_map_rename_and_move`,
  `named_getter_img_fallback` (fixture `OWNER_HTML`).
- 3 di `collection_bindings.rs`: `form_elements_filter`,
  `form_controls_named_filter_follows_rename`,
  `collection_named_lookup_multi` (fixture `form_doc()`).
- 3 JS-level di `collection_bindings.rs` (harness `runtime_for` /
  `eval_bool`): `document_forms_is_live_and_same_object`,
  `form_elements_and_named_getter`,
  `input_reflections_and_form_owner` (refleksi di-assert lewat sisi
  atribut, bukan read-back — jebakan vacuous-pass plan §3).

## §2. Verification (builder's own runs, logs `~/workspace/m162-logs/`)

Binary (cargo build --offline): debug
`15cf8317636e983ffd9f2c8f35def97be5e8f13dedc3a0621d50a9c70646e6e7`,
release
`e1694bb79d972192d495908a77cda208eb95bb3cb026b460e84fe9fcaf1b6df9`.
Copy tersimpan di `m162-logs/veyra-debug-m162` +
`m162-logs/veyra-release-m162` (sha terverifikasi sebelum dan sesudah
negctl swap).

- `veyra-js --lib`: **309/309** (12 baru lolos by name).
- Gate CDP `playwright-document-forms.mjs`: **14/14**
  (`gate-cdp.log`).
- Gate BiDi `puppeteer-document-forms-bidi.mjs`: **14/14**
  (`gate-bidi.log`).
- Negctl vs binary M161 (debug `48e5dde4…`, diverifikasi sha sebelum
  swap; binary M161 TIDAK ditimpa — `m161-logs-v/veyra-debug`):
  CDP **1/14**, BiDi **1/14** (failed set identik di kedua driver).
  Satu-satunya pass di kedua driver = check 14 (lihat §4.5).
  Detail diskriminator per check ada di §4.5.
- Battery (ALL DONE 08:33:06 UTC; `battery-progress.txt`): default
  **1841** as-run (1840 passed + 1 failed — `m20_microbenchmark_split_sane`,
  flake yang sudah dikenal, re-run mandiri **lolos** `flake-m20-rerun.log`),
  realtext **1861** as-run (1860 + 1 — `microbenchmark_split_sane`
  realtext, flake yang sama, re-run mandiri **lolos** 4/4
  `flake-realtext-rerun.log`), nodefault **1841/0**, stub **66/0**,
  TND **103/47** (exit 101 — failed set identik dengan daftar kanonik
  M160 `m160-logs-v/tnd-expected-failures.txt`, 47 nama;
  `tnd-failed-actual.txt` tersimpan; ekstraksi daftar gagal HARUS
  memakai pola ketat `^    [a-zA-Z_][a-zA-Z0-9_:]*$` — grab `$1`
  awk mengumpulkan teks panic stdout, pelajaran M162, sudah
  diperbaiki juga di `watchdog-run.sh`), fuzz **2000/2000, 0 panics**
  (slowest 10,066 µs), M11 style ✓ + geometry ✓. Cross-check (rumus
  M160): 1841+1861+1841+66+103 = **5712** (+36 vs M161 = tepat 12
  unit test baru × 3 fase).
- Regressions **229/229 efektif** (`regressions-run.log` as-run
  228/229 — satu-satunya gagal `cdp-metrics-override.mjs`, timeout
  5 dtk menunggu `Page.loadEventFired` di fixture loopback; re-run
  mandiri **lolos 5/5** dalam 347 ms `flake-metrics-rerun.log` —
  stall sesaat, bukan regresi; halaman fixture itu tanpa form sama
  sekali). Kedua gate baru lolos di dalam run regresi (14/14 +
  14/14). Probe di dalam run: modern **CDP 33/36, BiDi 34/36**
  (identik M161 — non-null hanya yang sudah dikenal: acid3 +
  uitestingplayground = sertifikat situs cacat, html5test =
  screenshot timeout CDP; YouTube LOLOS kedua driver); old probe
  **2/3 as-run → 3/3 efektif** (Wikipedia goto timeout flake,
  re-run `flake-oldprobe-rerun.log` 3/3).
- Raw **17/17 efektif** (`raw-run.log` as-run 16/17 — satu-satunya
  gagal `raw-network-auth-bidi.mjs`, section F: request s2 ke URL
  basic-auth kembali 200 bukan 401 + satu hit `/basic` ekstra;
  re-run mandiri **ALL STEPS OK** `flake-rawauth-rerun.log` — race
  pelepasan auth state antar-sesi (keluarga M146), bukan regresi;
  diff M162 tidak menyentuh auth/network/session sama sekali).
- Gate 3 **23/23** (`gate3-run.log`).
- jscompat: BiDi **80/0/0**, CDP **80/0/0**, cross-path **6/6**
  (`parent-jscompat-*.log`, `jscompat-driver.out`).
- `veyra-js --lib` final: **309/309** (`lib-final.log`); binary
  debug di-restore sesudahnya + sha terverifikasi (`15cf8317…` /
  `e1694bb7…`).
- Watchdog `m162-verification-watchdog` dihapus sesudah rantai
  selesai oleh builder sendiri (tidak pernah perlu mengambil alih —
  semua tick-nya hanya melihat lock dipegang).

## §3. Gate oracles (14 checks, identik kedua driver)

Fixture loopback `http://127.0.0.1:<port>/` (2 form, input bernama,
3 grup radio, fieldset, output, object, image input, satu kontrol
di luar form dengan `form="f1"`, satu dengan `form="tidak-ada"`).
Satu evaluate `PROBE` (total, `take` per check) + satu evaluate
`NOFORMS` di halaman `about:blank` segar. Urutan check di dalam
`PROBE` penting: check 6/7 jalan SEBELUM check 9 memindahkan #ren
keluar dari f1 (elements masih 16).

| # | Oracle |
|---|---|
| 1 | `document.forms` ada, `===` dirinya sendiri, length 2, tree order, LIVE (append form → 3, remove → 2) |
| 2 | `input.name`: set `"x"` → `getAttribute("name") === "x"`; set `""` → atribut hilang + property `""`; `removeAttribute` → `""` |
| 3 | `input.placeholder`: sama seperti (2) |
| 4 | `input.form`: di dalam form → form itu; tanpa form → null; `form="f1"` di luar → f1; `form="tidak-ada"` → null |
| 5 | `form.name`: set `"ganti"` → `getAttribute("name") === "ganti"` |
| 6 | `form.elements`: berisi fieldset/output/object, TIDAK berisi image input; length 16; `item(0).id === "fs1"`; `[15].id === "luar"`; `instanceof HTMLFormControlsCollection` + `HTMLCollection` |
| 7 | `form.length === form.elements.length === 16`; `form[0] === form.elements[0]` |
| 8 | Named getter: satu nama → elemen (`f["q"].id === "q"`); dua radio → `RadioNodeList` (length 2, `.value === "merah"`); `"tanpa"` → `"on"` (checked tanpa atribut `value`); `"kosong"` → `""` (tak ada yang checked); setter `.value = "biru"` men-check radio yang cocok |
| 9 | Past names: `f["lama"]` dulu (record), rename → `"baru"` → `f["lama"]` MASIH meresolusi elemen itu; pindah ke f2 → `f1["lama"] === undefined` |
| 10 | Clobbering: `form["method"] === input` DAN `form.method === input`; `typeof form.action === "string"` (built-in lain tak kena) |
| 11 | `form="id"`: kontrol luar di `form.elements`, `new FormData(f1).get("luar") === "luar1"`, `reset()` mengembalikan `luar`/`q` ke default |
| 12 | `output.form === f1`; `output.name` refleksi via `getAttribute` |
| 13 | Halaman tanpa form: `document.forms.length === 0` |
| 14 | `form["nama-tidak-ada"] === undefined` (bukan throw) |

## §4. Deviations and findings

### §4.1 D1 — Proxy DOM clobbering TIDAK BISA di Boa 0.22.0; fallback own accessors (deviasi yang dicatat, bukan diam-diam)

Plan §2 mengusulkan `JsProxy` pada wrapper form (preseden proxy M158)
dengan trap get yang berkonsultasi ke named getter dulu, dan builder
WAJIB mengaudit apakah `this_node()` masih bisa memulihkan node
lewat proxy. Audit (semua diverifikasi terhadap source Boa 0.22.0 di
`~/.cargo/registry/src/.../boa_engine-0.22.0`) membuktikan proxy
TIDAK BISA:

1. `JsProxy` hanya mengekspos `builder` / `from_object` — tidak ada
   accessor target. Tidak ada cara membaca kembali target dari
   sebuah proxy object.
2. `Proxy.data` bersifat private tanpa accessor.
3. `this_node()` melakukan downcast ke `NodeData` — sebuah proxy
   object tidak membawa `NodeData`, jadi SETIAP member form (termasuk
   `submit`, `reset`, `elements`) akan throw bila dipanggil lewat
   wrapper yang di-proxy.
4. Serialisasi node (`runtime.rs`, downcast `NodeData`) akan rusak
   untuk element handle form di BiDi/CDP.
5. Workaround bound-function juga rusak: `form1.submit ===
   form2.submit` dan `=== HTMLFormElement.prototype.submit` tidak
   lagi berlaku.
6. Hook `NodeData::internal_methods` `__get__` kustom juga ditolak:
   hook itu static tanpa akses `HostState` (tidak ada helper yang
   memulihkannya dari `Context` telanjang; semua state mengalir
   lewat closure) dan akan merutekan SEMUA property access pada
   SEMUA node DOM lewat Rust kustom.

Fallback yang dikirim: accessor own yang dipasang sekali saat
`wrap_node` untuk form (lihat §1, `bindings.rs`). Ini MEMBERIKAN
clobbering untuk nama yang ada saat wrap — gate check 10 lolos
kedua arah (`form.method === input` DAN `form["method"] === input`).
Yang TIDAK diberikan proxy (dan dicatat di sini, bukan disamarkan):
clobbering untuk nama yang baru muncul SETELAH wrap pertama (lihat
§4.2). Ini adalah kandidat deviasi terhadap `LegacyOverrideBuiltIns`
spek; perilaku yang dikirim jujur di-pin oleh gate, bukan diklaim
setara spek.

### §4.2 D2 — Key set wrap-time adalah snapshot (staleness)

Accessor own dipasang SEKALI saat wrapper form pertama dibuat, untuk
indeks + nama yang ADA saat itu. Nilai tiap key tetap LIVE (getter
mengevaluasi ulang `listed_elements` / algoritma named getter penuh
tiap baca — rename / pindah / hapus tetap benar), TAPI:

- Elemen yang di-append SETELAH wrap pertama tidak mendapat accessor
  indeks — `form[N]` baru itu `undefined`, walau `form.elements[N]`
  benar.
- Rename ke nama yang SEBELUMNYA TIDAK ADA tidak mendapat accessor
  nama — `form["baru"]` itu `undefined` (gate check 9 SENGAJA tidak
  meng-assert `form["baru"]`).
- Yang tetap benar lewat jalur live: `form.elements`,
  `form.elements.namedItem(name)`, `form.length`.

Ide yang dipertimbangkan dan ditolak (di luar scope): refresh accessor
saat `elements` diakses. Dicatat sebagai follow-up di §5.

### §4.3 Bug saat implementasi: langkah `img` memakai `ancestor_form`, bukan `owner_form`

Draf pertama langkah 2 named getter memakai `owner_form(img)` —
selalu `None` untuk `img` non-listed, jadi fallback `img` tidak
pernah kena. Diperbaiki ke `ancestor_form` (ancestor `<form>`
terdekat untuk node apa pun). Ditangkap saat implementasi, sebelum
gate ditulis; unit test `named_getter_img_fallback` mengunci
perilaku ini.

### §4.4 Aturan refleksi: nilai kosong menghapus atribut; setter lama tidak disentuh

`set_reflected_attribute` mengikuti aturan reflect spek: setter
dengan nilai kosong MENGHAPUS atribut (bukan set `""`), + Mutation
Observer attributes record + `mark_mutated`. Setter refleksi lama
(`form.action`/`method`/`enctype`) set tanpa syarat tanpa mutation
record — pre-existing, SENGAJA tidak diubah (di luar scope M162).

### §4.5 Negctl 1/14 + 1/14 — satu-satunya pass check 14, dan itu vacuous

Vs binary M161 (debug `48e5dde4…`): CDP **1/14**, BiDi **1/14**,
failed set identik. Satu-satunya pass = check 14
(`form["nama-tidak-ada"] === undefined`) — VACUOUS di binary lama:
property apa pun yang tidak ada dibaca `undefined`, jadi check ini
lolos tanpa perilaku baru. Check 13 TIDAK lolos vacuous:
`document.forms` undefined → TypeError, ditangkap total evaluate
→ FAIL. Gate mendiskriminasi tepat pada perilaku baru; detail
kegagalan di binary lama (identik kedua driver): check 2/3
`set-attr` (property set tidak merefleksikan ke atribut),
check 4 `false,false,false,false` (`input.form` undefined),
check 5 atribut tetap `"satu"`, check 10 `bracket`
(`form["method"]` bukan input), check 12 `form` (`output.form`
undefined), check 1/6/7/8/9/11 TypeError (`document.forms` /
`form.elements` undefined).

### §4.6 Dua bug ada di TEST, bukan di engine (diperbaiki saat lib run pertama)

Run `veyra-js --lib` pertama: 304 lolos, 2 gagal — keduanya bug
test, engine-nya benar:

1. `form_controls_named_filter_follows_rename`: input fixture `#a`
   punya `id="a"` JUGA — sesudah rename `name` ke `"b"`, filter
   `"a"` tetap menemukannya lewat id. Test diperbaiki memakai input
   name-only.
2. `past_names_map_rename_and_move`: `in2` di fixture SUDAH bernama
   `"b"` — `f2["b"]` sesudah pindah benar `Multiple`, bukan
   `Single`. Test diperbaiki memakai nama `"z"`.

Sesudah perbaikan: **309/309**.

### §4.7 Koreksi terhadap ringkasan sesi: TIDAK ADA split dot-vs-bracket

Catatan ringkasan sesi sebelumnya menggambarkan check 10 sebagai
"split jujur" (`form["method"] === input` sementara `form.method ===
"ganti"`). Itu salah baca: di JS, `form.method` dan `form["method"]`
adalah lookup property YANG SAMA — tidak ada mekanisme yang
membedakan keduanya. Plan §3 check 10 yang benar: KEDUANYA
mengembalikan input, dan gate meng-assert keduanya dan lolos.
Deviasi yang nyata adalah D1/D2 di atas, bukan split dot/bracket.

## §5. Follow-ups (not here)

- Refresh accessor own form saat `form.elements` diakses (menutup
  D2: nama/indeks yang muncul belakangan ikut terlihat lewat
  `form[i]`/`form[name]`).
- `document.images` / `links` / `scripts` / `embeds` / `plugins`,
  `document.getElementsByName`, named getter `document[name]`
  (plan §5).
- `checkValidity` / `reportValidity` (butuh constraint validation
  §4.10.21), melukis teks `placeholder`, `acceptCharset` /
  `autocomplete` / `noValidate` / `target` / `rel` / `relList` pada
  form, `_charset_` submission, `form.encoding` (plan §5).
- Mekanisme clobbering yang setara spek penuh (named properties
  object, bukan snapshot wrap-time) — menunggu kemampuan Boa yang
  belum ada (lihat §4.1).

## §6. Files and logs

- `crates/veyra-js/src/runtime.rs` — `past_form_names` di
  `SharedDocState`.
- `crates/veyra-js/src/form.rs` — owner unifikasi, owner-matching
  `form_controls`, `listed_elements`, past names map,
  `resolve_form_named`, `RadioNodeList.value`, 6 unit test.
- `crates/veyra-js/src/events.rs` — `form_owner` delegate ke
  `form::owner_form`.
- `crates/veyra-js/src/collection_bindings.rs` — 2 kind koleksi baru,
  3 filter baru, `radio_node_list`, named multi-match, trap
  kind-aware, 3 unit test + 3 JS-level test.
- `crates/veyra-js/src/bindings.rs` — `define_accessor_full`,
  `set_reflected_attribute`, proto + konstruktor koleksi baru,
  refleksi input/form/output, accessor `forms`, accessor own
  indeks/nama form di `wrap_node`.
- `crates/veyra-devtools/tests/client/playwright-document-forms.mjs`
  + `crates/veyra-bidi/tests/client/puppeteer-document-forms-bidi.mjs`
  (14 checks masing-masing; regresi 227 → 229).
- Logs `~/workspace/m162-logs/`: `lib-first.log` (309/309),
  `build-debug.log`, `build-release.log`, `binary-shas.txt`,
  `gate-cdp.log` (14/14), `gate-bidi.log` (14/14),
  `negctl-cdp.log` (1/14), `negctl-bidi.log` (1/14),
  `veyra-debug-m162` + `veyra-release-m162` (binary tersimpan),
  `watchdog-run.sh` + `STATE.md` (rantai verifikasi), battery /
  regressions / raw / gate3 / jscompat (menyusul — lihat §2).

## §7. Parent verification — verdict: PASS

Verifikasi independen parent, log `~/workspace/m162-logs-v/`
(semua tally di bawah dibaca parent LANGSUNG dari log, bukan dari
laporan builder).

### §7.1 Tally parent

| Fase | Parent | Builder | Keterangan |
|---|---|---|---|
| Rebuild | sha cocok persis | — | debug `15cf8317…`, release `e1694bb7…`; copy parent tersimpan + sha-terverifikasi |
| Gate CDP | **14/14** | 14/14 | 14 PASS / 0 FAIL di `.err` |
| Gate BiDi | **14/14** | 14/14 | 14 PASS / 0 FAIL di `.err` |
| Negctl CDP | **1/14** | 1/14 | failed set identik (lihat §7.2) |
| Negctl BiDi | **1/14** | 1/14 | failed set identik |
| Battery | diverifikasi dari log builder | 1841/1861/1841/66 | lihat §7.6 |
| Regressions | **229/229 efektif** | 229/229 efektif | as-run parent 228 + 1 flake terkonfirmasi (§7.3) |
| Raw | **17/17** | 17/17 efektif | semua 17 PASS |
| Gate 3 | **23/23** | 23/23 | |
| jscompat BiDi | **80/0/0** | 80/0/0 | deferred `[]` |
| jscompat CDP | **80/0/0** | 80/0/0 | deferred `[]` |
| jscompat cross-path | **6/6** | 6/6 | |
| Lib `veyra-js` | **309/309** | 309/309 | binary di-restore + sha `15cf8317…` sesudahnya |
| Matrix | **189 fitur agree** | 189 | 187 → 189 (lihat §7.7) |

### §7.2 Negctl: gate mendiskriminasi tepat

Parent negctl vs binary M161 (debug `48e5dde4…`, sha
diverifikasi sebelum swap; binary M162 di-restore + sha
`15cf8317…` sesudahnya): CDP **1/14**, BiDi **1/14**, failed set
IDENTIK kedua driver —
`1-document-forms`, `2-input-name`, `3-input-placeholder`,
`4-input-form`, `5-form-name`, `6-form-elements`,
`7-form-length-index`, `8-named-getter-radiolist`, `9-past-names`,
`10-clobbering`, `11-form-attr-id`, `12-output`, `13-no-form-page`.
Satu-satunya pass = check 14 (`form["nama-tidak-ada"] ===
undefined`) — vacuous di binary lama, sesuai §4.5. Check 13
tidak lolos vacuous (`document.forms` undefined → TypeError).
Gate mendiskriminasi tepat pada perilaku baru; tidak ada check
yang lolos di binary lama karena kebetulan.

### §7.3 Regressions 229/229 — flake parent terkonfirmasi

Run parent (driver resume, `run-regressions-resume.sh`, setelah
dua restart VM + dua kematian relaunch tick — lihat §7.8):
`REGRESSIONS: pass=228 fail=1 skipped=45`, satu-satunya gagal
`bidi:raw-navigation-committed-bidi.mjs` — in-run
`[raw-navigation-committed] FAILED: browsingContext.navigate
timed out after 10s` (steps 1–4 OK; timeout di step navigate —
timing, bukan engine). Isolated re-run (~17:25 WIB): exit 0,
`{"ok":true,"navigation":"loader-1","committedUrl":"http://127.0.0.1:39541/final"}`,
steps (1)–(5) OK. **Efektif 229/229.** Flake builder
(`cdp-metrics-override.mjs`, stall 5 dtk load-event; isolated
re-run 5/5) adalah flake YANG BERBEDA — keduanya timing, bukan
engine; halaman fixture `cdp-metrics-override` tanpa form sama
sekali, diff M162 tidak menyentuh metrics/network. Kedua gate
baru lolos di dalam run regresi parent (14/14 + 14/14). Probe di
dalam run parent: modern CDP 33/36, BiDi 34/36 (identik M161);
old probe 3/3.

### §7.4 Raw 17/17, Gate 3 23/23, jscompat, lib

Raw parent: semua 17 skrip PASS (`RAW: pass=17 fail=0`) —
termasuk `raw-network-auth-bidi.mjs` yang gagal di run builder
(auth-state race, isolated re-run ALL STEPS OK; diff M162 tidak
menyentuh auth/network/session). Gate 3 parent: `GATE3: pass=23
fail=0`. jscompat parent: BiDi `{"ok":true,"passed":80,
"failed":[],"deferred":[]}`, CDP sama, cross-path
`{"ok":true,"passed":6,"failed":[]}`. Lib parent:
`test result: ok. 309 passed; 0 failed` — binary debug
di-restore sesudahnya dan sha `15cf8317…` terverifikasi.

### §7.5 D1 — DIKONFIRMASI, dengan koreksi terhadap komentar kode

Klaim §4.1 (proxy Boa tidak bisa) TERKONFIRMASI oleh audit parent
terhadap source Boa 0.22.0: `JsProxy` hanya mengekspos `builder` /
`from_object`, `Proxy.data` private tanpa accessor, dan
`this_node()` downcast ke `NodeData` — sebuah wrapper yang
di-proxy akan throw pada setiap member form. Fallback own
accessors adalah satu-satunya jalur yang tersedia, dan ia
MEMBERIKAN clobbering untuk nama yang ada saat wrap — gate check
10 lolos kedua arah (`form.method === input` DAN
`form["method"] === input`).

TAPI ada satu temuan parent: **komentar di atas
`install_form_index_and_named_accessors` (`bindings.rs:1255-1267`)
SALAH.** Ia mengklaim clobbering hanya berlaku untuk bracket
access sementara "dot-access clobbering (`form.method`) stays a
deviation (D1): no mechanism in Boa 0.22.0 can intercept a
prototype accessor read." Itu salah: di JS, `form.method` dan
`form["method"]` adalah operasi [[Get]] YANG SAMA — tidak ada
mekanisme yang membedakan keduanya. Sebuah own accessor pada
objek men-shadow prototype accessor untuk KEDUA sintaks; gate
check 10 membuktikannya (keduanya mengembalikan input). Yang
benar-benar masih deviasi adalah: (a) clobbering untuk nama yang
muncul SETELAH wrap pertama (itu wilayah D2, bukan split
dot/bracket), dan (b) tidak adanya named-properties object yang
setara spek penuh. Perilaku kode BENAR dan di-pin gate; yang
salah hanya komentarnya. **Follow-up: perbaiki komentar itu**
(menjadi catatan §7 ini, bukan kegagalan gate).

### §7.6 D2 — DIKONFIRMASI

Key set adalah snapshot wrap-time; tiap getter mengevaluasi
LIVE (rename / pindah / hapus tetap benar — gate check 9
membuktikannya untuk past names). Yang tidak terlihat lewat
`form[i]` / `form[name]`: elemen/nama yang muncul SETELAH wrap
pertama. `form.elements` / `namedItem` / `form.length` tetap
live dan benar. Gate check 9 sengaja tidak meng-assert
`form["baru"]` — keputusan yang benar, bukan celah yang
disembunyikan. **Follow-up: refresh accessor own saat
`form.elements` diakses** (menutup D2).

### §7.7 §4.3 / §4.4 / §4.6 — DISETUJUI

- §4.3: langkah `img` memakai `ancestor_form` (bukan
  `owner_form`) — benar; unit test `named_getter_img_fallback`
  menguncinya.
- §4.4: setter refleksi lama (`form.action` / `method` /
  `enctype`) tanpa mutation record — pre-existing, sengaja tidak
  diubah. Di luar scope, dicatat.
- §4.6: dua kegagalan lib pertama adalah bug TEST (fixture
  id-also-matches; name collision) — diperbaiki, 309/309. Bukan
  engine.
- Matrix: `python3 tests/smoke/gate-capability.py check` →
  **"OK: 189 features agree"** (187 → 189). Baris
  `` `input.name` / `placeholder` `` NOT_IMPLEMENTED → VERIFIED;
  `document.forms` dan `form.elements` baris baru VERIFIED,
  keduanya mencatat D1/D2 di kolom catatan. CDP tetap 92 metode /
  16 domain — M162 tidak menambah metode CDP.

### §7.8 Battery — diverifikasi dari log builder (BUKAN re-run)

Preseden M161: battery tidak di-re-run parent; parent me-retally
log builder (`~/workspace/m162-logs/`, `parent-battery-verified.txt`
tersimpan): default 1840 + 1 flake `m20_microbenchmark_split_sane`
(isolated re-run lolos) → **1841 efektif**; realtext 1860 + 1
flake yang sama (isolated 4/4) → **1861 efektif**; nodefault
1841/0; stub 66/0; TND 103/47, exit 101, failed set (pola ketat
`^    [a-zA-Z_][a-zA-Z0-9_:]*$`) byte-identik dengan kanonik
`~/workspace/m160-logs-v/tnd-expected-failures.txt` (47 nama) dan
cocok dengan `tnd-failed-actual.txt` builder; fuzz 2000/2000,
0 panics, slowest 10,066 µs; M11 style + geometry ok; cross-check
1841+1861+1841+66+103 = **5712** (+36 vs M161 = tepat 12 unit
test baru × 3 fase).

### §7.9 Catatan proses: verifikasi ini memakan 3 kematian driver

Driver regresi parent mati TIGA kali sebelum tally mendarat: (1)
restart VM ~16:10–16:20 membunuh driver 16:08 (~46 log); (2)
relaunch tick 16:20 mati ~1 menit kena teardown sesi tick —
`setsid nohup` dari tick TIDAK menolong; (3) restart VM kedua
~16:33 membunuh resume parent 16:24; (4) relaunch tick 16:36
mati ~1 menit lagi. Pelajaran yang sudah dicatat di `AGENTS.md`:
tick TIDAK PERNAH me-background-kan driver — tick menjalankan
driver di FOREGROUND (blocking, sampai timeout 3600s) atau launch
datang dari sesi agen utama dengan `setsid nohup` (PPID 1,
selamat dari teardown tick, mati hanya kena restart VM); script
resume (`run-regressions-resume.sh`, `L=` sudah diperbaiki ke
`m162-logs-v`) melewati skrip yang log-nya sudah berakhir dengan
pass marker. Keempat kematian itu memakan waktu, bukan
kebenaran — setiap tally di §7.1 di atas dibaca ulang parent
dari log setelah driver terakhir selesai (17:25 WIB), dan
`m162-parent-watchdog` menghapus dirinya sendiri sesudah
laporan tally-nya.

### §7.10 Follow-ups (dibawa dari §5 + temuan parent)

- Refresh accessor own form saat `form.elements` diakses (menutup
  D2).
- Perbaiki komentar `bindings.rs:1255-1267` (klaim dot-access
  clobbering stays a deviation — SALAH; lihat §7.5).
- Mekanisme clobbering setara spek penuh (named properties
  object) — menunggu kemampuan Boa yang belum ada (D1).
- `document.images` / `links` / `scripts` / `embeds` /
  `plugins`, `document.getElementsByName`, named getter
  `document[name]` (plan §5).
- `checkValidity` / `reportValidity` (butuh constraint validation
  §4.10.21), melukis teks `placeholder`, `acceptCharset` /
  `autocomplete` / `noValidate` / `target` / `rel` / `relList`
  pada form, `_charset_` submission, `form.encoding` (plan §5).
- Setter refleksi lama tanpa mutation record (`form.action` /
  `method` / `enctype`, §4.4) — pre-existing, bukan M162.

**Verdict: PASS.** M162 DONE & terverifikasi. Chain item 6 dari
25 selesai; item 7 (AX events `loadComplete` / `nodesUpdated`)
berikutnya setelah El memilih.
