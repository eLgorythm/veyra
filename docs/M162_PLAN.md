# M162 — `input.name` / `placeholder` + `document.forms` (+ `form.elements`)

Rantai gap El 00:47 WIB 2026-12-01, item 6 dari 25. Audit parent 2026-12-04
(riset harian 2026-12-03 `research-2026-12-03-document-forms-input-name.md` +
pembacaan kode langsung, bukan dari ringkasan). El memilih item ini
2026-12-04 14:20 WIB ("Gas item 6 dulu") atas rekomendasi parent
melawan `document.write` Tier 2 (riset 2026-12-04) — Tier 2 tetap
follow-up terpisah, bukan di sini.

## §0. Gap

`input.name`, `input.placeholder`, `input.form`, `form.name`,
`form.elements`, `form.length`, `document.forms`, `output.form`,
`output.name` TIDAK ADA sama sekali di Veyra — semuanya `undefined`
di JS (bukan error, bukan `null`: propertinya memang tidak terpasang).
Akibatnya: `FormData` dan submission M66/M83 hari ini hanya bisa
mengandalkan atribut `name` mentah (tanpa API yang membaca/menulisnya
lewat IDL), `document.forms` yang dipakai skrip Playwright umum untuk
enumerasi form tidak ada, dan kontrol di luar `<form>` yang
diasosiasikan lewat `form="id"` tidak pernah ikut submit / `FormData` /
reset. Matrix: `document.forms` dan `form.elements` belum punya baris
sendiri — builder WAJIB menambahkannya (ikuti pola baris
`document.write` pasca-M161).

**Scope: 5 pekerjaan** (riset §Ringkasan):
1. Refleksi murni: `input.name`, `input.placeholder` (`[Reflect]`),
   `form.name` (`[Reflect]`), `input.form` (readonly, form owner),
   `output.form` + `output.name` (M159_PLAN §"Out of scope" menegaskan
   keduanya bagian item 6, bukan M159).
2. `document.forms` — `[SameObject]` live `HTMLCollection` semua
   `<form>`, tree order.
3. `form.elements` + `form.length` + getter indeks/nama +
   past names map + `RadioNodeList.value`.
4. Dua tipe koleksi baru: `HTMLFormControlsCollection` dan
   `RadioNodeList`.
5. Form owner lewat atribut `form="id"` — dan penggantian walk
   descendants → pencocokan form owner di submission / `FormData` /
   reset (ketiganya berbagi walk yang sama hari ini).

**Spec ground** (HTML Standard, teks live dibaca 2026-12-03 02:16–02:17 UTC):
`dom.html` §3.1.7 (`document.forms`: `[SameObject] readonly attribute
HTMLCollection forms`); `input.html` §4.10.5 (`name`/`placeholder`
`[CEReactions, Reflect]`, `form` readonly); `forms.html` §4.10.3
(`HTMLFormElement`: `name` `[Reflect]`, `elements` `[SameObject]
HTMLFormControlsCollection`, `length`, `getter Element (unsigned long)`,
`getter (RadioNodeList or Element) (DOMString)`,
`[LegacyOverrideBuiltIns, LegacyUnenumerableNamedProperties]`);
§4.10.18.3 (reset form owner: `form` attr + connected → elemen pertama
di tree yang `id`-nya == nilai atribut, BILA itu `<form>`; bila tidak,
ancestor `<form>` terdekat; bila tidak ada, null);
§4.10.19.1 (nama kontrol untuk submission + API; peringatan DOM
clobbering: `input.name = "method"` membuat `form.method === input`);
`common-dom-interfaces.html` §2.5.2.2 (`HTMLFormControlsCollection :
HTMLCollection` dengan `namedItem` → `RadioNodeList or Element`;
`RadioNodeList : NodeList` dengan `.value`: getter = radio pertama
yang checked → nilai atribut `value`-nya, atau `"on"` bila tak punya
atribut `value`, atau `""` bila tak ada yang checked; setter =
men-check radio pertama yang value-nya sama).

## §1. Audit (kode, 2026-12-04)

- **Binding input** `crates/veyra-js/src/bindings.rs`
  `install_input_members` (~2608): `select`, `setSelectionRange`,
  `value`, `checked`, `type`, `defaultValue`, `selectionStart`,
  `selectionEnd`. **Tidak ada `name`, `placeholder`, `form`.**
- **Binding form** `install_form_members` (~2891, M66):
  `submit`/`requestSubmit`/`reset` + refleksi `action`/`method`/
  `enctype`. **Tidak ada `name`, `elements`, `length`, getter
  indeks/nama.** Komentar kode sendiri: "`form.elements` and the
  `FormData` constructor are Tier 2."
- **Binding output** `install_output_members` (~4292, M159):
  `value`/`defaultValue` saja. **Tidak ada `form`, `name`.**
- **Binding document** `build_document_proto` (~5288):
  `getElementById`, `evaluate`, `getElementsByTagName`,
  `getElementsByClassName`, `querySelector(All)`, `createElement`…
  **Tidak ada `forms`, `images`, `links`, `scripts`,
  `getElementsByName`, named getter.**
- **Koleksi** `crates/veyra-js/src/collection_bindings.rs` (M158):
  `CollectionKind` (:125), `CollectionFilter` (:140),
  `evaluate_filter` (:167), `named_item` (:199),
  `cached_collection` (:266, `[SameObject]`), `fresh_collection`
  (:287), `collection_proto` (:325), `build_collection_proxy`
  (:344), `install_collection_members` (:383), trap get/set/delete/
  own_keys/descriptor/has (:605–832). Mesin live collection SUDAH
  ADA; yang belum ada adalah dua tipe turunannya. **Nol kemunculan
  `RadioNodeList` / `FormControlsCollection` / `past_names` di repo.**
- **Form owner** — ancestor-only di DUA tempat (harus disatukan,
  jangan diduplikasi): `crates/veyra-js/src/form.rs` `owner_form`
  (:101, komentar: "the `form` attribute is Tier 2") dan
  `crates/veyra-js/src/events.rs` `form_owner` (:776, komentar M109:
  "The `form` attribute case … is NOT resolved here"). Keduanya
  punya guard listed-element yang sama (`button`, `fieldset`,
  `input`, `object`, `output`, `select`, `textarea` — events.rs
  memilikinya eksplisit; form.rs tidak, builder WAJIB menambahkannya
  saat menyatukan).
- **`form_controls`** `form.rs:115` — walk descendants, filter tag
  `input`/`select`/`textarea`/`button`. Dipakai BERSAMA oleh:
  `collect_form_data` (:131, submission), `default_button` (:131),
  implicit submission (:595), `reset_form` (:612), dan
  `FormData(form)` (`form_data.rs:10`, "reuses M66's `form_controls`").
  Untuk SUBMISSION filter tag-nya TEPAT (submittable = keempat itu)
  — tapi keanggotaannya salah: descendants, bukan "form owner-nya
  form ini". Kontrol di luar form lewat `form="id"` hari ini TIDAK
  ikut submit, TIDAK ikut `FormData(form)`, TIDAK ikut reset.
- **Wrapper node** `bindings.rs` `wrap_node` (:1152): `JsObject`
  biasa + proto, `wrapper_cache` per node pointer. **Tidak ada
  `LegacyOverrideBuiltIns` di mana pun di `veyra-js`** (grep nol) —
  tidak ada preseden mekanisme clobbering; satu-satunya preseden
  proxy adalah koleksi M158 (bukan pada wrapper elemen).
- **Tidak ada helper refleksi** — semua refleksi ditulis tangan
  sebagai pasangan `define_accessor` (pola `form.action` /
  `form.method` di `install_form_members`).
- **Helper yang tersedia**: `is_checkbox` / `is_radio` / 
  `is_submit_control` / `checkable_value` (`form.rs:56/60/67/313`),
  `input_type_of` (`bindings.rs:708`), `get_element_by_id`,
  `descendants_inclusive`, mesin `.labels` M154.

## §2. Desain

Satu file utama `crates/veyra-js/src/bindings.rs` + `collection_bindings.rs`
+ `form.rs` (+ unit test di modul test masing-masing). Bila `form.rs`
tumbuh melewati ~100 baris baru, pecah helper owner/filter ke
`form_owner.rs` — jangan jadi god file.

- **Job 1 — refleksi** (pola `form.action`/`form.method`):
  `input.name` / `input.placeholder` / `form.name` /
  `output.name`: getter = nilai atribut atau `""`; setter =
  set/remove atribut + `mark_mutated`. `input.form` /
  `output.form`: readonly, kembalikan `owner_form` (job 5) atau
  `null`. `placeholder` IDL SAJA — melukis hint abu-abu saat value
  kosong adalah paint, BUKAN di sini.
- **Job 2 — `document.forms`**: `cached_collection` (sudah
  `[SameObject]`) dengan filter `ByTagName("form")` yang sudah ada —
  builder konfirmasi signature persisnya; accessor `"forms"` di
  `build_document_proto`. Identitas `document.forms ===
  document.forms` WAJIB (pin di gate).
- **Job 3 — `form.elements`**: `CollectionKind` baru
  `HtmlFormControlsCollection` + filter baru `FormElements(form)`:
  listed elements (`button`, `fieldset`, `input`, `object`,
  `output`, `select`, `textarea`) yang form owner-nya form ini,
  KECUALI `input` type=image. `form.length` =
  `elements.length`; getter indeks = `elements.item(index)`;
  named getter = `elements.namedItem(name)` + fallback §2.4 riset
  (listed id/name → `img` yang owner-nya form ini → past names
  map → `RadioNodeList` bila >1 kandidat, elemen bila tepat 1 dan
  nama itu dicatat ke past names map).
- **Job 4 — `RadioNodeList`**: `CollectionKind` baru berbasis
  `NodeList` (live, iterable, `length`/`item`), `.value` getter/
  setter sesuai §0. Live view difilter ke node yang `id`/`name`-nya
  == nama, tree order — mengikuti rename (perubahan atribut `name`
  mengubah keanggotaan).
- **Job 5 — form owner `form="id"`**: SATUKAN `owner_form`
  (`form.rs`) + `form_owner` (`events.rs`) jadi satu fungsi
  (satu sumber kebenaran, `events.rs` memanggilnya): listed-only;
  bila punya atribut `form` + connected → elemen pertama di tree
  yang `id`-nya == nilai atribut, BILA itu `<form>`; bila tidak,
  ancestor `<form>` terdekat; bila tidak ada, null. `form_controls`
  berubah dari descendants-walk menjadi owner-matching atas set
  submittable (`input`/`select`/`textarea`/`button`) — SEMUA call
  site (submission, default button, implicit submission, reset,
  `FormData`) otomatis ikut. Tambah `listed_elements(form)` untuk
  `elements` (set listed, minus image input) — JANGAN pakai
  `form_controls` untuk `elements` (`fieldset`/`object`/`output`
  masuk `elements` tapi TIDAK ikut submission).
- **Past names map**: per-form map nama → node, disimpan di
  `SharedDocState` (dibagi main + sandbox realm — M111; BUKAN
  `HostState` per-runtime), key `(form pointer, nama)` → node
  pointer. Diisi saat named getter meresolusi tepat satu elemen;
  divalidasi LAZY saat dibaca (node masih di tree DAN owner-nya
  masih form ini, bila tidak entri dibuang — ini yang meng-cover
  "elemen ganti form owner → entri dihapus" tanpa hook mutasi).
  Owner sendiri TIDAK disimpan — selalu dihitung lazy dari tree
  saat ini (konsisten dengan arsitektur ancestor-only yang ada).
- **DOM clobbering** (`LegacyOverrideBuiltIns` pada
  `HTMLFormElement`): properti bernama dari named getter
  MENG-OVERRIDE built-in (`form.method` → `<input name=method>`,
  dst.), non-enumerable (`LegacyUnenumerableNamedProperties`).
  Tidak ada preseden — kandidat mekanisme: `JsProxy` pada wrapper
  form (preseden proxy M158) dengan trap get yang berkonsultasi ke
  named getter dulu. Builder WAJIB mengaudit apakah `this_node()`
  masih bisa memulihkan node lewat proxy di Boa 0.22.0 dan apakah
  identitas `wrapper_cache` bertahan. Bila proxy terbukti tidak
  bisa dipakai, builder MELAPORKANNYA di eval §5/§6 sebagai kandidat
  deviasi — JANGAN diam-diam mengirim perilaku non-clobbering
  seolah-olah spek.
- **Pin spek lain**: `elements` mengecualikan image input;
  `form[name]` untuk nama yang tidak ada → `undefined` (bukan
  throw); `document.forms` di halaman tanpa form → length 0,
  bukan null; `_charset_` / `isindex` / validasi unik `form.name`
  adalah syarat authoring, bukan perilaku runtime — tidak di-gate.

## §3. Gate (2 skrip baru, regresi 227 → 229)

- `crates/veyra-devtools/tests/client/playwright-document-forms.mjs`
  (CDP/Playwright) + `crates/veyra-bidi/tests/client/puppeteer-document-forms-bidi.mjs`
  (BiDi/Puppeteer). Semua `evaluate` harus TOTAL (try/catch,
  pelajaran M157). Fixture lokal mandiri (server fixture lokal,
  tanpa network eksternal), mulai dari `about:blank` + satu halaman
  fixture dengan 2 form, input bernama, radio group, fieldset,
  output, image input, dan satu kontrol di luar form dengan
  `form="id"`.
- **Diskriminator (gagal di binary M161, lolos di M162)**:
  1. `document.forms` ada, `===` dirinya sendiri (SameObject),
     length 2, tree order, LIVE (append form → length 3, remove →
     kembali 2).
  2. `input.name` refleksi: set `"x"` → `getAttribute("name") ===
     "x"`; remove atribut → `""`.
  3. `input.placeholder` refleksi, sama seperti (2).
  4. `input.form`: kontrol di dalam form → form itu; kontrol tanpa
     form → null; kontrol di luar form dengan `form="f1"` → f1;
     `form="tidak-ada"` → null (bukan ancestor, bukan throw).
  5. `form.name` refleksi.
  6. `form.elements`: berisi fieldset/output/object, TIDAK berisi
     image input; `length` benar; `item(i)` + indeks getter.
  7. `form.length === form.elements.length`;
     `form[0] === form.elements[0]`.
  8. Named getter: satu nama → elemen itu; dua radio nama sama →
     `RadioNodeList`; `.value` getter = value radio yang checked,
     `"on"` bila radio checked tanpa atribut `value`, `""` bila
     tak ada yang checked; setter men-check radio yang value-nya
     cocok.
  9. Past names map: rename input `a` → `b` → `form["a"]` MASIH
     meresolusi elemen itu; pindah elemen ke form lain →
     `form1["a"]` jadi `undefined`.
  10. DOM clobbering: `<input name=method>` di dalam form →
      `form.method === input` dan `form["method"] === input`;
      built-in lain (`form.action`) tidak kena.
  11. `form="id"`: kontrol luar ikut `form.elements`, ikut
      `new FormData(form)` (nama/nilai muncul), ikut `reset()`
      (nilai kembali ke default).
  12. `output.form` / `output.name` refleksi.
  13. Halaman tanpa form: `document.forms.length === 0`.
  14. `form["nama-tidak-ada"] === undefined` (bukan throw).
- **Jebakan negctl (WAJIB dibaca)**: `input.name = "x"; input.name`
  LULUS secara vakum di binary lama (own property biasa) — JANGAN
  pernah assert dengan pola itu; semua cek refleksi HARUS lewat
  sisi atribut (`getAttribute`). Diskriminator yang sah adalah
  `document.forms` / `form.elements` / `input.form` yang
  `undefined` di binary lama (akses `.length` → TypeError) dan
  sisi-atribut refleksi.
- **Negctl** vs binary M161: 0/N pada kedua skrip (semua cek
  diskriminator gagal; cek 13/14 boleh lolos — pin mana yang
  vakum di eval).
- **Unit test** baru di `veyra-js --lib` untuk: resolusi owner
  (ancestor vs `form` attr vs none vs id-bukan-form), filter
  listed (image dikecualikan, fieldset masuk), seleksi
  `RadioNodeList.value`, validasi lazy past-names map.
- **Regresi yang sudah ada WAJIB hijau**: gate M66 (submission) +
  M83 (`FormData`) — perubahan `form_controls` menyentuh keduanya;
  bila satu pun merah, milestone BELUM selesai.

## §4. Verifikasi (parent, pola M157–M161)

Own rebuild (debug + release, sha harus reproduce), gate 2 skrip
kedua driver, negctl vs binary M161 (debug `48e5dde4…`,
`~/workspace/m161-logs-v/veyra-debug`), battery
(1829/1849/1829/66, TND 103/47 set identik, fuzz 2000/2000, M11,
cross-check), regresi 229/229, raw 17/17, Gate 3 23/23, jscompat
80/0/0 + 6/6, `veyra-js --lib`, probe modern 36 + old 3/3.
Baseline M161: battery 1829/1849/1829/66, TND 103/47, fuzz
2000/2000, cross-check 5676, regresi 227/227, raw 17/17, Gate 3
23/23, jscompat 80/0/0 + 6/6, lib 297/297, CDP 92 method.

## §5. Follow-up (sengaja TIDAK masuk M162)

`document.images` / `links` / `scripts` / `embeds` / `plugins`,
`document.getElementsByName`, named getter `document[name]`,
`checkValidity` / `reportValidity` (butuh constraint validation
§4.10.21), melukis teks `placeholder`, `acceptCharset` /
`autocomplete` / `noValidate` / `target` / `rel` / `relList` pada
form, `_charset_` submission, `form.encoding`.

## §6. Risiko

- **`form_controls` berubah makna** — submission, default button,
  implicit submission, reset, `FormData` semuanya ikut; satu
  regresi di M66/M83 menggagalkan milestone. Regresi 229 adalah
  tripwire-nya.
- **Proxy pada wrapper form** (clobbering): `this_node()` lewat
  proxy di Boa 0.22.0 belum terbukti; identitas `wrapper_cache`
  bisa pecah. Bila tidak bisa, ini kandidat deviasi — laporkan,
  jangan disamarkan.
- **Past names map lintas realm**: `SharedDocState` vs `HostState`
  — salah tempat = map tidak terlihat dari sandbox / hilang saat
  `release_document`. Builder audit penempatannya.
- **Liveness `RadioNodeList`**: rename atribut `name` mengubah
  keanggotaan — filter harus dihitung ulang tiap akses (pola M158),
  bukan snapshot.
- **Dua fungsi owner jangan drift**: `form.rs` + `events.rs` harus
  satu fungsi; duplikasi logika = bug berikutnya.
- **Gate-totality**: setiap `evaluate` total (M157); cek refleksi
  lewat sisi atribut, bukan baca-balik properti (jebakan vakum §3).
