# TESTING GAPS — USULAN TES KOMPATIBILITAS BARU (re-run 8, fase 4)

Audit read-only. **Dokumen ini DAFTAR SAJA — tidak ada tes dibangun,
tidak ada skrip diubah, tidak ada engine disentuh.** Aturan
report-first El (2026-12-02): daftar ini dilaporkan ke El + parent
Veyra dulu; pembangunan hanya setelah disetujui. Preseden re-run 7:
20 tes T-01–T-20 disetujui El, dibangun terverifikasi, antrean
perbaikannya (M183–M189) habis.

Audit 2026-12-12. Baseline: re-run 8 fase 1–3 VERIFIED vs M189
(`73b7d57`) — matrix 212 fitur / VERIFIED 106, automation GREEN
22/22 dua jalur (recount CDP 93/16, BiDi 39 arms), jscompat
96/0/0 dua jalur + cross-path 6/6, regresi 309/309, nol temuan
engine, DEFERRED 0.

## §0 Metode

1. **Inventaris matrix:** 212 baris — VERIFIED 106, IMPLEMENTED
   84, PARTIAL 7, NOT_IMPLEMENTED 13, BLOCKED 2.
2. **Bahan fase 1–3:** hasil capability/automation/jscompat
   re-run 8, termasuk tabel audit cakupan JS M183–M189 (fase 3:
   nol permukaan baru ter-cover penuh jscompat; semuanya ter-cover
   gate milestone regresi fase 1).
3. **Audit source + eval:** tiap usulan mengutip bukti fitur ADA
   atau deviasi tercatat (§6 eval M184/M186/M187/M188/M189).
   Fitur tanpa code path masuk (c) gap fitur. Temuan audit di
   `~/workspace/testgaps8-logs-v/findings.md`.
4. **Pin deviasi:** perilaku menyimpang dari spek diusulkan
   di-pin apa adanya — bukan diklaim PASS sebagai perilaku spek.
5. **Framing koreksi dijaga:** Range ada sejak M54, Selection
   M58 (mutasi + `setBaseAndExtent` baru M189); `@supports`
   dievaluasi sejak M147; `innerText` hidden sejak M48 — tidak
   ada yang diklaim absen.
6. **Sudah ter-pin, bukan usulan baru:** issue 109/110/111 (gate
   error-surface kedua driver, pin berlabel eksplisit), M174 A2
   about:blank reload (gate location-aboutblank), deviasi Tier 1
   shadow/bfcache/frameset (gate deviations/eligibility re-run 7).

---

## (a) Usulan tes baru (12)

Diurutkan per prioritas. Tiap usulan: yang dites, bukti, driver,
perkiraan check, alasan.

### HIGH

**T8-01 — jscompat section I: permukaan M183–M189.**
Yang dites: check jscompat untuk encode_fragment (fragment
percent-encode set WHATWG: `#a#b`, spasi, non-ASCII), cloneNode
deep/shallow + append/prepend multi-arg, event deviations inti
(eventPhase, stopImmediatePropagation, passive preventDefault,
composedPath, isTrusted), `isSecureContext` +
`document.timeline.currentTime` monoton, Range mutation
(extract/clone/deleteContents, surroundContents) +
`Selection.setBaseAndExtent`. Bukti: fase 3 — nol/parsial hit di
suite 96; gate milestone fase 1 hijau kedua driver
(encode-fragment 6/6, clonenode 10/10, event-deviations 14/14,
small-batch 10/10, range-mutation 12/12). Driver: CDP + BiDi,
meniru pola section H. Perkiraan: **±18 check × 2 driver**
(jscompat 96 → ±114). Alasan: suite jscompat adalah permukaan
kebenaran JS lintas driver; tujuh milestone terakhir belum masuk.

**T8-02 — frameLocator kedalaman (M184 lanjutan).**
Yang dites: iframe bersarang (frameLocator di dalam frameLocator),
`getByRole`/`locator.count()`/`first()`/`nth()` di dalam frame,
frame detach + reload (locator lama invalid, resolve ulang),
Puppeteer `frame.click`/`type` ke elemen bersarang. Bukti: gate
framelocator sekarang 6/6 CDP + 4/4 BiDi hanya permukaan dasar.
Driver: CDP utama, BiDi twin sebisa API Puppeteer. Perkiraan:
**8 CDP + 6 BiDi**. Alasan: frameLocator baru hidup satu
milestone; skrip standar memakai nesting + role locator.

**T8-03 — Pin deviasi M184 (frame Tier 1).**
Yang dites (pin apa adanya): stylesheet eksternal anak tidak
diterapkan di layout anak (UA + inline saja), touch/wheel tidak
frame-routed, paint anak tidak dikomposit (screenshot pixel di
box iframe), `borderRightWidth`/`borderBottomWidth` aproksimasi
shorthand. Bukti: FRAMELOCATOR_EVALUATION §6. Driver: CDP + BiDi
(touch CDP saja). Perkiraan: **6 × 2**. Alasan: deviasi diterima
sebagai follow-up tapi belum ada pin yang menangkap perubahan
diam-diam maupun perbaikan kelak.

**T8-04 — Pin deviasi M187 (event).**
Yang dites (pin): origin `timeStamp` = konstruksi event pertama
(bukan performance time origin; relasi terhadap
`performance.now()`), passive preventDefault tidak ditegakkan
untuk listener IndexedDB, konstanta fase absen di konstruktor
subclass (CustomEvent dll.), setter `cancelBubble=false` /
`returnValue=true` no-op. Bukti: EVENT_DEVIATIONS_EVALUATION §6.
Driver: CDP + BiDi. Perkiraan: **6 × 2**. Alasan: sama seperti
T8-03; deviasi IDB khususnya mudah regresi tanpa ketahuan.

**T8-05 — Pin deviasi M186 + M189 (DOM mutation).**
Yang dites (pin): `replaceChildren`/`before`/`after` absen,
cloneNode bentuk options-object tidak didukung, dirty value/checked
form tidak ikut ter-clone; live-range lain tidak ter-update saat
range dimutasi, MutationObserver tidak menerima record mutasi
Range, `insertNode` HierarchyRequestError hanya untuk Doctype.
Bukti: CLONENODE_EVALUATION §6, RANGE_MUTATION_EVALUATION §6.
Driver: CDP + BiDi. Perkiraan: **8 × 2**. Alasan: permukaan mutasi
baru; pin membedakan "belum" dari "rusak".

**T8-06 — Worker-throw kedalaman (M185 lanjutan).**
Yang dites: throw berulang di worker yang sama (context induk
tetap hidup berkali-kali), `reportError` dari worker,
`terminate()` sesudah throw, worker baru sesudah worker lama
throw, ErrorEvent `cancelable: true` ter-pin eksplisit pasca-fix
111. Bukti: gate error-surface 8/8 kedua driver; akar M185
borrow scrutinee tick. Driver: CDP + BiDi. Perkiraan: **6 × 2**.
Alasan: bug kelas ini pernah menghancurkan context induk;
kedalaman regresinya layak lebih dari satu throw.

### MEDIUM

**T8-07 — jscompat: `@supports` (M147) + `innerText` hidden
(M48).**
Yang dites: `CSS.supports()` + aturan `@supports` diterapkan/
tidak diterapkan sesuai kondisi, `innerText` mengecualikan teks
hidden (display:none, visibility) — perilaku yang sudah ada sejak
M147/M48 dan ter-pin gate small-batch M188, tapi nol hit jscompat
selain check dasar `innerText:alpha`. Driver: CDP + BiDi.
Perkiraan: **6 × 2** (bisa digabung section I T8-01). Alasan:
menutup lubang cakupan lama yang sempat disangka gap.

**T8-08 — XPath / `document.evaluate` kedalaman (PARTIAL).**
Yang dites: sumbu + predikat umum, `XPathResult` tipe
(ORDERED_NODE_SNAPSHOT, FIRST_ORDERED_NODE, NUMBER/STRING/
BOOLEAN), namespace resolver absen/ada, ekspresi invalid →
exception. Bukti: dua baris PARTIAL (XPath 1.0, document.evaluate
+ XPathResult) tanpa gate driver tercatat di matrix. Driver: CDP
+ BiDi. Perkiraan: **8 × 2**. Alasan: PARTIAL tanpa evidence
driver adalah klaim belum tertutup.

**T8-09 — Batch flip IMPLEMENTED ber-evidence yang sudah ada.**
Yang dites: bukan skrip baru — pemetaan evidence gate regresi
yang sudah hijau ke baris IMPLEMENTED yang permukaannya persis
ter-cover (kandidat: Event propagation, MutationObserver,
Range/Selection/TreeWalker, `innerText`, `CSS.supports()`,
`getBoundingClientRect`, History API, `window.location`), flip
VERIFIED hanya yang evidence-nya persis, sisanya tetap
IMPLEMENTED dengan kolom test terisi nama skrip. Bukti: 77/84
baris IMPLEMENTED kolom test kosong di STATE. Driver: —.
Perkiraan: **0 check baru, ±8 flip**. Alasan: matrix 212/106
meremehkan cakupan nyata; tapi flip tanpa evidence persis
dilarang aturan VERIFIED.

**T8-10 — Pin asimetri exception BiDi (N3) + unknown-method
refresh.**
Yang dites (pin): `exceptionDetails` BiDi tanpa message vs CDP
membawa `exception.description`, unknown-method `-32601` kedua
jalur bentuk error persis. Bukti: fase 2 — limitasi terdokumentasi,
unknown-method terkonfirmasi; belum ada pin regresi khusus.
Driver: raw BiDi + CDP. Perkiraan: **4 × 2**. Alasan: asimetri
yang diketahui harus terlihat saat berubah, bukan ditemukan ulang.

### LOW (batch infrastruktur tes)

**T8-11 — Kebijakan flake timing battery.**
Yang dites: bukan kompatibilitas — driver battery mengenali kelas
flake probe-noise (`segmentation_subcounters_partition`,
`timings_recorded_for_simple_page`, `m12_probe_layouts`), rerun
tunggal otomatis sequential, tally melaporkan flake terkonfirmasi
terpisah dari gagal nyata. Bukti: tiga kejadian kelas sama
(M184, M188, fase 1 re-run 8), semua rerun tunggal hijau.
Perkiraan: **1 perubahan driver + dokumentasi**. Alasan: tally
battery tidak boleh bergantung ingatan operator.

**T8-12 — Cek kebasian driver salinan.**
Yang dites: skrip cek `L=` semua driver salinan menunjuk log dir
milestone berjalan + anchor recount region dispatch masih cocok
source, dijalankan sebelum suite pertama. Bukti: pelajaran
M80/M165 + recount basi fase 2 re-run 8. Perkiraan: **1 skrip
cek**. Alasan: kelas kesalahan berulang tiap milestone.

---

## (b) Hygiene matrix/doc (6)

Bukan tes; tidak mengubah status tanpa evidence.

- **H8-01 — Header matrix basi lagi.** Masih keadaan re-run 7
  (M182, 204/93, sha lama); perbarui ke M189 (212/106, `73b7d57`,
  sha fase 1).
- **H8-02 — Kolom test 77 baris IMPLEMENTED kosong.** Isi nama
  skrip persis atau tandai "battery/unit saja" (sisa H-07 re-run 7;
  pasangan T8-09).
- **H8-03 — Issue 113 tidak terdokumentasi di repo.** Catat
  isinya di doc (atau tutup) supaya audit berikutnya tidak
  mencari ulang; 112 = pengecualian M176 N1 sudah jelas.
- **H8-04 — Baris PARTIAL tanpa evidence driver.** XPath 1.0 +
  document.evaluate kolom test kosong; isi sesudah T8-08 atau
  tandai belum terverifikasi driver.
- **H8-05 — Sitasi last_run lama.** Baris iframe/frameset
  mengutip log m179/m182; perbarui ke log regresi re-run 8 fase 1.
- **H8-06 — Catatan flake kelas timing.** Dokumentasikan tiga
  flake dikenal + prosedur rerun tunggal di doc testing (pasangan
  T8-11), supaya tally berikutnya tidak diperdebatkan ulang.

## (c) Gap fitur — bukan tes (12)

Untuk diputuskan parent/El sebagai milestone; tes menyusul
setelah fiturnya ada. Urutan kasar per dampak ke skrip standar.

- **G8-01 — `postMessage` window/frame.** Iframe + frameset
  Tier 1 + frameLocator hidup, tapi komunikasi parent↔anak belum
  ada (`frame_bindings.rs:27-31`); hanya worker yang punya.
  Penghalang terbesar situs nyata berikutnya.
- **G8-02 — Fix error-surface kecil 109/110.** `DOMException`
  `toString`/`Symbol.toStringTag` + ErrorEvent toStringTag
  (109), adjudikasi `reportError` filename (110). Sudah ter-pin;
  ini usulan fix, bukan tes.
- **G8-03 — `structuredClone`** (nol hit source) dan
  **`HashChangeEvent` constructor** (payload own-properties,
  `runtime.rs:4357`).
- **G8-04 — `unhandledrejection`/`PromiseRejectionEvent`
  dispatch.** Nama handler terdaftar, dispatch belum ada.
- **G8-05 — `CSS.escape`** (absen, `css_bindings.rs:4`).
- **G8-06 — Shadow DOM Tier 2:** layout/paint composition, CSS
  scoping/`:host`/`::slotted`, `slotchange`,
  `adoptedStyleSheets`, `delegatesFocus` (baris PARTIAL).
- **G8-07 — Painting anak iframe/frameset** ke box/cell +
  frameset `target` navigation + stylesheet eksternal anak
  (deviasi M184; pin-nya T8-03).
- **G8-08 — bfcache eligibility spek penuh** + scroll
  restoration (baris PARTIAL Tier 1).
- **G8-09 — `document.write` Tier 2** (write selama parse).
  Parkir — membalik arsitektur load; menunggu kata El.
- **G8-10 — NOT_IMPLEMENTED matrix (13), dikelompokkan:**
  `<base>`, `srcset`, `overflow-wrap`/`break-word`, RTL/bidi
  text, `ResizeObserver`, `blob:` URL/`URL.createObjectURL`,
  service worker, WebAssembly, `ShadowRealm`, HTTP/3 + proxy,
  BiDi `input.setFiles` + CDP `DOM.setFileInputFiles` (upload
  file skrip standar; keduanya belum ada arm),
  BiDi `network.addDataCollector`. (`network.setCacheDisabled`
  bukan gap — tidak ada di spek BiDi, by design.)
- **G8-11 — Exception BiDi membawa pesan** (N3; pin-nya T8-10).
- **G8-12 — Template insertion modes** parser (content model
  `<template>` belum ada).

---

## Ringkasan hitungan

- **(a) Usulan tes baru: 12** (HIGH 6, MEDIUM 4, LOW 2 batch
  infrastruktur). Perkiraan total ±110 check baru kedua driver
  bila semua dibangun; T8-01 sendiri ±36.
- **(b) Hygiene: 6.**
- **(c) Gap fitur: 12** (G8-10 menampung 13 baris
  NOT_IMPLEMENTED).

Tidak ada yang dibangun di fase ini. Menunggu persetujuan El —
semua, sebagian (mis. HIGH saja), atau urutan lain.
