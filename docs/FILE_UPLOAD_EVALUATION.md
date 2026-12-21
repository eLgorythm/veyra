# M195 Evaluation — Upload file automation Tier 1

## 1. Baseline

HEAD `d70d85c`, regresi 340/340, jscompat 141/0/0 dua jalur,
matrix 216/128, CDP 94/16, BiDi 39 arms. Plan:
`docs/M195_PLAN.md` (El gas 2026-12-13 17:50 WIB).

## 2. Audit

File/FileList/input.files absen; CDP DOM.setFileInputFiles
-32601 ter-pin; BiDi input.setFiles out of scope eksplisit;
multipart submit belum. Detail di plan §1.

## 3. Implementasi

- `File`/`FileList` (`blob_bindings.rs`): `BlobData.file:
  Option<(name,lastModified)>`, File proto rantai ke Blob
  proto (`instanceof Blob`, slice→Blob), window+worker
  (Blob ikut naik ke worker — sebelumnya window-only).
  FileList snapshot: length/item/[i]/iterable.
- `input.files`/`value`/`multiple` (`bindings.rs`):
  selection di `InputState.files: Vec<SelectedFile>`
  (tab-shared antar realm); value fakepath; setter value
  hanya `""` selain itu InvalidStateError; files setter
  terima FileList (copy), selain itu TypeError; non-file
  `files === null`.
- CDP `DOM.setFileInputFiles` (94→95 metode): nodeId/
  backendNodeId/objectId (frame-tagged dihormati), path
  dibaca server-side (`actor::read_selected_files`: nama
  basename, lastModified mtime, type tebakan ekstensi),
  set di owner realm + fire `input` lalu `change`.
  Keluar dari daftar out-of-scope integration test.
- BiDi `input.setFiles` (39→40 arms): element sharedId,
  error `no such element`/`invalid argument` per spek.
- FormData(form) File entries (satu per file; kosong =
  satu File kosong `application/octet-stream`); append
  File default filename = nama File, read-back File asli.
  Multipart POST submit NYATA (stretch plan §2.6 muat):
  `collect_form_entries` + encoder M83 +
  `SubmitAction.content_type` menembus navigate impl +
  auth retry. Urlencoded: file → filename.
- TEMUAN gate pertama (dashboard issue 159): Playwright
  `setInputFiles` TIDAK lewat CDP — injected script
  in-page: `atob` + `new DataTransfer()` + `items.add` +
  `input.files =` + baca `element.multiple`, ketiganya
  absen. Enabling scope ditambah: `DataTransfer` Tier 1
  (store programatik: items/files/types/get-set-clearData,
  dropEffect/effectAllowed tersimpan), `atob`/`btoa`
  window+worker, `input.multiple`. Buffer payload
  Playwright jalan lewat jalur yang sama (terbukti gate).

## 4. Gate

Per-check try/catch terisolasi, tiga driver:
- `playwright-file-upload.mjs` 12/12 (File surface, files
  kosong, setInputFiles single/multiple/clear, value
  setter, FormData, files setter, multipart sampai server,
  buffer payload, raw CDP error, File worker).
- `puppeteer-file-upload-cdp.mjs` 4/4 (uploadFile
  single/multiple, FormData, file tak ada error).
- `puppeteer-file-upload-bidi.mjs` 3/3 (uploadFile via
  input.setFiles, raw error shapes).
Negctl vs binary baseline M194 (`d70d85c` tree, sha debug
`5a71d82b…`): 0/12 + 0/4 + 0/3 — diskriminan per-check
penuh, bukan fail-fast.

## 5. Battery & regresi

- Battery: default 1964/1 + realtext 1984/1 — satu-satunya
  merah `post_submission_builds_url_body`, ekspektasi lama
  belum memuat `up=` (file input kosong kini menyumbang
  filename kosong per spek). Ekspektasi diperbaiki jujur;
  bukti sesudahnya: nodefault 1965/0 (baseline 1964 +1 tes
  b64 baru), form tests 18/18. Default/realtext penuh tidak
  di-rerun builder sesudah fix 1 baris tes itu — parent
  verifikasi independen yang menentukan.
- stub 83/0; TND 104/47, failed set identik daftar kanonis
  M160 (diff kosong), exit 101 ekspektasi; fuzz 2000/2000
  0 panic; M11 style+geometry hijau, hash tak bergerak.
- Regresi 340 pass / 3 fail dari 343 (340 baseline + 3 gate
  baru, ketiganya hijau). Dua fail pin deviasi usang yang
  di-flip ke perilaku M195 (multipart nyata di
  timing-paint-batch CDP+BiDi; `input.setFiles` di
  raw-input-bidi) — rerun terisolasi hijau. Satu fail
  `puppeteer-first-use-bidi` known-fast median 53,6ms vs
  ambang 50ms, rerun terisolasi tetap merah: flake timing
  dikenal, adjudikasi parent (dashboard issue 161).
- Raw 16/17 → 17/17 sesudah flip pin; Gate3 23/23;
  jscompat 141/0/0 dua jalur + 6/6.
- Matrix 219 fitur / VERIFIED 132, gate-capability check
  OK. CDP 95 metode/16 domain; BiDi 40 arms.
- Binary final: debug `ccd1541b…`, release `9c88f80b…`
  (rebuild sesudah fix tes tak mengubah sha).

## 6. Deviasi & follow-up

- File chooser intercept (`Page.setInterceptFileChooserDialog`,
  `waitForEvent('filechooser')`), drag-drop file,
  `showOpenFilePicker`: luar scope, tetap absen jujur.
- FileList identity tak dipertahankan antar baca
  (snapshot baru tiap `input.files`); index props snapshot.
- MIME tebakan ekstensi tabel kecil; tak dikenal = `""`
  (Chrome OS-backed, jauh lebih besar).
- `File` options `endings` diterima-diabaikan; parts
  non-array berkontribusi nol (perilaku Blob M83).
- DataTransfer: `getAsString` callback sinkron (spek:
  task); drag event tak ada; `types` array biasa.
- `text/plain` enctype tetap submit urlencoded (pin lama).
- Automation set files >1 ke input non-multiple: diterima
  apa adanya di lapisan CDP/BiDi (Playwright menolak
  sendiri di in-page check-nya).

## 7. Parent verdict

PASS — M195 DONE & parent-verified 2026-12-14 ~02:48 WIB.
Verifikasi independen parent di `~/workspace/m195-logs-v2/`
(bukti terpisah dari builder): rebuild debug+release exit 0,
sha cocok persis builder (`ccd1541b…`/`9c88f80b…`, termasuk
rebuild kedua sesudah relink `cargo test`); gate rerun hijau
12/12 Playwright + 4/4 Puppeteer CDP + 3/3 BiDi, negctl vs
baseline `d70d85c` 0/12+0/4+0/3 diskriminan per-check;
battery default 1964/1 (satu-satunya merah flake lama
`m12_probe_layouts_stay_out_of_phases`), realtext 1985/0,
nodefault 1965/0, stub 83/0, TND 104/47 failed set identik
kanonis M160, fuzz 2000/0 panic, M11 hijau; regresi
**343/343**, raw 17/17, Gate3 23/23, jscompat 141/0/0 dua
jalur + 6/6. Matrix 219/132, CDP 95/16, BiDi 40 arms.

Adjudikasi:
- `up=` (issue 160): ekspektasi tes basi, bukan regresi.
  Entry list HTML: file input tanpa file tetap menyumbang
  entri File kosong; serializer urlencoded menulis filename
  kosong. Perilaku M195 benar per spek; battery parent
  membuktikan merahnya bersih sesudah fix ekspektasi.
- Pin flip timing-paint-batch + raw-input-bidi: sah —
  deviasi yang dipin memang ditutup M195 (multipart nyata,
  `input.setFiles` ada); raw parent 17/17.
- Flake `puppeteer-first-use-bidi` (issue 161): tidak
  muncul di regresi parent 343/343; flake timing dikenal,
  bukan regresi M195.
- Enabling DataTransfer Tier 1 + atob/btoa (issue 159):
  diterima — `setInputFiles` Playwright ternyata in-page,
  tanpa itu gate tak bisa hijau jujur. Deviasi §6 tercatat.
- Driver verifikasi mati 7× kena restart VM; resume hanya
  fase belum tuntas, tak ada suite ganda, tak ada fase
  bersih di-rerun. Sha debug berubah sekali kena relink
  `cargo test` — rebuild memulihkan sha persis builder.
