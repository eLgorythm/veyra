# M195 Plan — Upload file automation Tier 1

El gas 2026-12-13 17:50 WIB ("Gas upload file automation
dulu"). Baseline HEAD `d70d85c` (re-run 9 + 9 tes), regresi
340/340, jscompat 141/0/0, matrix 216/128, CDP 94/16.

## 1. Audit parent

- `File`/`FileList`/`input.files` TIDAK ADA sama sekali
  (grep nol). `type=file` ada sebagai input type; form
  contribution file = nol (form.rs:661); multipart submit
  belum (form.rs:12 — enctype multipart jatuh ke urlencoded,
  jujur di komentar).
- CDP `DOM.setFileInputFiles` = unknown method -32601,
  ter-pin di integration test `dom_out_of_scope_methods_unknown`
  (harus keluar dari daftar itu, pola M184 getFrameOwner).
- BiDi `input.setFiles` out of scope eksplisit
  (dispatch.rs:185, W3C §7.9.3.3); arm input sekarang
  performActions + releaseActions saja.
- Blob + FormData append Blob sudah ada (M84-era); File
  tinggal lapisan nama+lastModified di atas Blob.

## 2. Scope

1. `File` constructor (parts, name, {type,lastModified}):
   name, lastModified, size, type, text()/arrayBuffer()/
   slice() warisan Blob, `instanceof File`/`instanceof Blob`,
   toStringTag. Window + worker.
2. `input.files` → `FileList` (length, item(i), [i],
   iterable bila murah); `input.value` = `C:\fakepath\<name>`
   (kosong bila tak ada file); setter value hanya `""`
   (clear), selain itu throw InvalidStateError per spek.
3. CDP `DOM.setFileInputFiles` {files:[path...], nodeId |
   backendNodeId | objectId}: baca file dari disk (path
   absolut dari client), set files, fire `input`+`change`.
   Error jujur: node bukan file input, file tak ada.
   CDP 94 → 95 metode.
4. BiDi `input.setFiles` {context, element:{sharedId},
   files:[path...]}: sama, error per spek BiDi
   (invalid argument / no such element). BiDi arm 39 → 40.
5. Gate dua driver: Playwright `setInputFiles(path)` +
   `setInputFiles([path1,path2])` (multiple) + clear `[]`;
   Puppeteer `uploadFile` CDP + BiDi. Baca balik di page:
   files[0].name/size/type/text(), value fakepath, event
   input/change urutan. Buffer payload Playwright
   ({name,mimeType,buffer}) diaudit builder — dukung bila
   jalurnya lewat CDP yang sama, pin jujur bila tidak.
6. FormData(form) memasukkan file terpilih; multipart
   submit = stretch: kerjakan bila muat, bila tidak catat
   deviasi ter-pin (jangan klaim).

Di luar scope: file chooser dialog/intercept
(`Page.setInterceptFileChooserDialog`, event filechooser
Playwright `waitForEvent('filechooser')`), drag-drop file,
`showOpenFilePicker`, DataTransfer files.

## 3. Gate & verifikasi

- Gate baru per-check try/catch terisolasi (pelajaran negctl
  fail-fast M194), dua driver, negctl vs binary M194
  (`d70d85c` tree) diskriminan per-check.
- Regresi 340 + gate baru; battery/TND/jscompat/raw/Gate3
  standar; matrix baris File/FileList/upload flip jujur.
- Dashboard live-update; builder tak commit; parent
  verifikasi independen + §7 + wrap-up + commit sole
  contributor.
