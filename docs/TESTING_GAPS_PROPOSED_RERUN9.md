# TESTING GAPS — USULAN TES KOMPATIBILITAS BARU (re-run 9, fase 4)

Audit read-only. **Dokumen ini DAFTAR SAJA — tidak ada tes dibangun,
tidak ada skrip diubah, tidak ada engine disentuh, tidak commit.**
Aturan report-first El (2026-12-02): daftar ini dilaporkan ke El +
parent Veyra dulu; pembangunan hanya setelah disetujui. Preseden:
re-run 7 (20 tes) dan re-run 8 (12 tes, El "Gas semua") dibangun
terverifikasi; antrean perbaikannya habis M183–M194.

Audit 2026-12-13. Baseline: re-run 9 fase 1–3 VERIFIED vs M194
(`5852330`) — matrix 216 fitur / VERIFIED 118, automation GREEN
22/22 dua jalur Playwright 1.66.0 (recount CDP 94/16, BiDi 39
arms), jscompat 121/0/0 dua jalur + cross-path 6/6, regresi
330/330, nol temuan engine, DEFERRED 0.

## §0 Metode

1. **Inventaris matrix:** 216 baris — VERIFIED 118, IMPLEMENTED
   76, PARTIAL 7, NOT_IMPLEMENTED 13, BLOCKED 2. Kolom test
   kosong 0.
2. **Bahan fase 1–3:** hasil capability/automation/jscompat
   re-run 9 + findings-nya; audit cakupan fase 3: permukaan
   M190–M194 nol hit jscompat, ter-cover gate milestone regresi.
3. **Audit source + eval:** tiap usulan mengutip bukti fitur ADA
   atau deviasi tercatat (§5 eval M190–M194). Fitur tanpa code
   path masuk (c) gap fitur. Temuan audit di
   `~/workspace/testgaps9-logs-v/findings.md`.
4. **Pin deviasi:** perilaku menyimpang dari spek diusulkan
   di-pin apa adanya — bukan diklaim PASS sebagai perilaku spek.
5. **Sudah tertutup sejak re-run 8, bukan usulan/gap lagi:**
   postMessage window/frame (M191), structuredClone +
   MessageChannel (M193), CSS.escape, unhandledrejection/
   rejectionhandled, fix issue 109/110 (M194), nested
   frameLocator click/fill CDP (M190). Deviasi M191 soal transfer
   list diabaikan juga tertutup M193.
6. **Pin terbuka re-run 8 masih apa adanya di M194:** IDBDatabase
   tanpa metode EventTarget, `worker.onerror` parent tidak fire,
   `<style>` dinamis tak diterapkan + innerText host dinamis,
   fragment URL constructor spasi literal. Dinilai di T9-05.

---

## (a) Usulan tes baru (9)

Diurutkan per prioritas. Tiap usulan: yang dites, bukti, driver,
perkiraan check, alasan.

### HIGH

**T9-01 — jscompat section J: permukaan M190–M194.**
Yang dites: check jscompat untuk postMessage (self-post,
targetOrigin `*`/`/`/mismatch drop, MessageEvent data/origin/
source), `document.visibilityState`/`hidden` keadaan foreground,
structuredClone (fidelitas + isolasi, DataCloneError function/
symbol), MessageChannel (delivery async, queue-before-start,
close drop), CSS.escape (leading digit, lone `-`, control),
unhandledrejection + rejectionhandled (fire, cancelable, handler
tepat waktu membatalkan), Symbol.toStringTag sampel sweep
(window/navigator/element/IDB), reportError filename benar.
Bukti: fase 3 — nol hit suite 121 (grep builder 0 baris);
gate milestone fase 1 hijau kedua driver (postMessage 16/16,
structuredClone 13/13, small-batch 13/13). Driver: CDP + BiDi,
meniru pola section I. Perkiraan: **±20 check × 2 driver**
(jscompat 121 → ±141). Alasan: lima milestone permukaan JS baru
belum masuk suite kebenaran lintas driver.

**T9-02 — Pin deviasi clone subset M191+M193.**
Yang dites (pin apa adanya): bigint + circular throw
DataCloneError (spek ter-clone), typed array terkirim sebagai
ArrayBuffer (view type hilang), Map/Set/RegExp/class instance
jadi plain object own-props, `structuredClone` transfer
MessagePort throw, BroadcastChannel + `onmessageerror` absen,
worker postMessage tetap JSON (port ke worker belum). Bukti:
POSTMESSAGE_EVALUATION §5, STRUCTURED_CLONE_MESSAGECHANNEL §5.
Driver: CDP + BiDi. Perkiraan: **8 × 2**. Alasan: clone adalah
permukaan yang dipakai situs nyata diam-diam; pin membedakan
subset yang disengaja dari regresi, dan jadi daftar kerja persis
bila clone spek penuh digas.

**T9-03 — Pin deviasi M192 + M194.**
Yang dites (pin): flip foreground tanpa event `visibilitychange`,
`document.hasFocus()` selalu true termasuk background,
text/comment/doctype wrapper `[object Node]` (tanpa
CharacterData proto), CSS.escape lone surrogate → U+FFFD,
reportError filename dari stack penciptaan Error (bukan situs
panggilan), iterator proto (collection/classList/headers/params)
belum ditag Symbol.toStringTag. Bukti: PLAYWRIGHT_166 §5,
SMALL_BATCH_RERUN8 §5. Driver: CDP + BiDi (visibility CDP).
Perkiraan: **6 × 2**. Alasan: deviasi diterima tapi belum ada pin
yang menangkap perubahan diam-diam maupun perbaikan kelak.

**T9-04 — postMessage/MessagePort kedalaman lintas frame.**
Yang dites: sibling frame via `frames[i]` post dua arah, rantai
reply bersarang (child→parent→child), re-transfer port hop kedua
(port yang diterima diteruskan lagi), post ke port sesudah
`close()` penerima, origin opaque `"null"` (srcdoc/about:blank
mewarisi creator), transfer ArrayBuffer via window.postMessage
neuter pengirim. Bukti: gate M191/M193 16+13 check permukaan
dasar; §5 keduanya delivery terikat tick. Driver: CDP + BiDi.
Perkiraan: **8 × 2**. Alasan: komunikasi antar-frame baru hidup
dua milestone; skrip standar memakai rantai + re-transfer.

### MEDIUM

**T9-05 — Kedalaman 4 pin terbuka re-run 8.**
Yang dites: IDBDatabase/transaction/request masing-masing
addEventListener/removeEventListener/dispatchEvent ada-tidak +
handler `onerror`/`onsuccess` IDL; `worker.onerror` assignment +
ErrorEvent internal bentuknya; style dinamis varian (textContent
`<style>` diubah, `<link>` ditambah sesudah load, insertRule,
adoptedStyleSheets absen); fragment spasi varian (href setter,
location.assign, URLSearchParams tidak ikut rusak). Bukti: fase
1+3 — keempatnya masih apa adanya, pin sekarang satu check per
perilaku. Driver: CDP + BiDi. Perkiraan: **8 × 2**. Alasan: pin
sekarang cukup untuk "belum berubah", tidak cukup menangkap
perbaikan parsial; kedalaman ini yang membedakan fix setengah
dari fix penuh saat milestone-nya digas.

**T9-06 — Twin BiDi background page + activateTarget kedalaman.**
Yang dites: BiDi `browsingContext.create` background (hidden
at-load, foreground tetap visible), CDP activateTarget ke target
yang sudah foreground / target tertutup (error bentuknya),
visibility sesudah close foreground. Bukti: gate M192 8/8 CDP
saja; jalur BiDi diteruskan di engine tapi tanpa gate.
Driver: BiDi utama + CDP. Perkiraan: **6 × 2**. Alasan: asimetri
cakupan driver pada permukaan baru; recount CDP 94 termasuk
activateTarget yang baru teruji jalur senang.

**T9-07 — Batch flip IMPLEMENTED ber-evidence putaran 2.**
Yang dites: bukan skrip baru — pemetaan evidence gate/jscompat
yang sudah hijau ke 76 baris IMPLEMENTED (kandidat: `fetch()`,
`URL`, `Blob`, `FormData`, `AbortController`, `URLSearchParams`,
Event/CustomEvent ctor, addEventListener/dispatch,
requestAnimationFrame + performance.now, Element.matches/
closest), flip VERIFIED hanya evidence persis, sisanya tetap
IMPLEMENTED. Bukti: T8-09 menghasilkan 8 flip bersih; kolom test
kini terisi semua, last_run 76 baris masih kosong. Driver: —.
Perkiraan: **0 check baru, ±8 flip**. Alasan: matrix 216/118
masih meremehkan cakupan nyata; flip tanpa evidence persis tetap
dilarang aturan VERIFIED.

**T9-08 — Refresh evidence PARTIAL dari log run ini.**
Yang dites: bukan skrip baru — isi last_run/last_result 5 baris
PARTIAL kosong (Shadow DOM, XPath 1.0, document.evaluate,
document.write, bfcache) + perbarui sitasi iframe (m179) dan
frameset (m182) ke log regresi re-run 9 fase 1, status tetap
PARTIAL. Bukti: gate ketujuhnya jalan di regresi 330 run ini.
Driver: —. Perkiraan: **0 check baru, 7 baris diperbarui**.
Alasan: PARTIAL tanpa sitasi run terakhir terlihat belum
terverifikasi padahal teruji tiap regresi.

### LOW (batch infrastruktur tes)

**T9-09 — Guard infra kelas berulang.**
Yang dites: bukan kompatibilitas — (1) label
`probe-to-table.py:34` 1.65.0 → diturunkan dari pin, bukan
hardcode; (2) pencocokan nama flake di `battery-flake-rerun.sh`
tahan nama drift (prefix/daftar alias teruji fixture); (3) driver
battery mengenali `Exec format error` target deps korup →
relink sekali + rerun target itu, tally menandai; (4)
`gate-capability.py check` menormalisasi backtick nama sebelum
banding (kelas kambuh re-run 7 + 9). Bukti: findings fase 1–2
re-run 9. Perkiraan: **4 perubahan kecil + fixture uji**.
Alasan: empat kelas kesalahan operator yang sama berulang;
guard lebih murah dari adjudikasi manual tiap run.

---

## (b) Hygiene matrix/doc (6)

Bukan tes; tidak mengubah status tanpa evidence.

- **H9-01 — Label probe-to-table basi.** `tests/smoke/
  probe-to-table.py:34` "CDP (Playwright 1.65.0)", pin 1.66.0
  sejak M192 (pasangan T9-09.1).
- **H9-02 — last_run PARTIAL kosong/basi.** 5 kosong + iframe
  m179 + frameset m182 (pasangan T9-08).
- **H9-03 — last_result XPath kosong.** Dua baris XPath 1.0 +
  document.evaluate tanpa hasil tercatat meski gate boundary +
  T8-08 hijau.
- **H9-04 — Kelas backtick nama matrix vs state.** Kambuh dua
  kali; catat konvensi nama (dengan backtick) di header matrix
  atau guard T9-09.4.
- **H9-05 — Catatan binary deps WPT korup.** Dokumentasikan
  gejala + pemulihan (hapus file deps, relink) di doc testing,
  pasangan T9-09.3; tally default 1963 run ini jangan dibaca
  regresi.
- **H9-06 — Sitasi VERIFIED lama.** Hanya 5/118 baris VERIFIED
  last_run run ini; sisanya sitasi milestone lama — sah sebagai
  evidence historis, tapi tandai konvensinya supaya audit
  berikutnya tidak mengira basi = tidak teruji (regresi 330
  menjalankan gate-nya tiap run).

## (c) Gap fitur — bukan tes (11)

Untuk diputuskan parent/El sebagai milestone; tes menyusul
setelah fiturnya ada. Urutan kasar per dampak ke skrip standar.

- **G9-01 — Clone spek penuh.** bigint + circular ter-clone,
  Map/Set/RegExp/Date/typed array utuh (pin-nya T9-02); fondasi
  postMessage/structuredClone/IDB/history sekaligus.
- **G9-02 — Upload file automation.** BiDi `input.setFiles` +
  CDP `DOM.setFileInputFiles` belum ada arm (NOT_IMPLEMENTED);
  `setInputFiles` skrip standar langsung gagal.
- **G9-03 — `ResizeObserver`** dan **`blob:` URL /
  `URL.createObjectURL`** (NOT_IMPLEMENTED) — dua API situs
  nyata paling umum di daftar.
- **G9-04 — BroadcastChannel + worker port transfer.** Worker
  postMessage naik kelas structured + transfer port (pin
  T9-02); `onmessageerror`.
- **G9-05 — Empat pin terbuka jadi fix:** IDBDatabase
  EventTarget, `worker.onerror` fire di parent, style dinamis
  recalc, fragment URL ctor `%20` (kedalaman tesnya T9-05).
- **G9-06 — visibilitychange event + hasFocus jujur** (pin
  T9-03).
- **G9-07 — Shadow DOM Tier 2:** layout/paint composition, CSS
  scoping/`:host`/`::slotted`, `slotchange`,
  `adoptedStyleSheets`, `delegatesFocus` (PARTIAL).
- **G9-08 — Painting anak iframe/frameset** + stylesheet
  eksternal anak + touch/wheel frame-routed (deviasi M184,
  ter-pin T8-03).
- **G9-09 — bfcache eligibility spek penuh** + scroll
  restoration (PARTIAL Tier 1).
- **G9-10 — `document.write` Tier 2** (write selama parse).
  Parkir — membalik arsitektur load; menunggu kata El.
- **G9-11 — Sisa NOT_IMPLEMENTED + kecil:** `<base>`, `srcset`,
  `overflow-wrap`/`break-word`, RTL/bidi text, service worker,
  WebAssembly, `ShadowRealm`, HTTP/3 + proxy, BiDi
  `network.addDataCollector`; exception BiDi membawa pesan (N3,
  ter-pin T8-10); template insertion modes parser; CharacterData
  proto + iterator Symbol.toStringTag. (`network.setCacheDisabled`
  bukan gap — tidak ada di spek BiDi, by design.)

---

## Ringkasan hitungan

- **(a) Usulan tes baru: 9** (HIGH 4, MEDIUM 4, LOW 1 batch
  infrastruktur). Perkiraan total ±112 check baru kedua driver
  bila semua dibangun; T9-01 sendiri ±40.
- **(b) Hygiene: 6.**
- **(c) Gap fitur: 11** (G9-11 menampung sisa NOT_IMPLEMENTED).

Tidak ada yang dibangun di fase ini. Menunggu persetujuan El —
semua, sebagian (mis. HIGH saja), atau urutan lain.
