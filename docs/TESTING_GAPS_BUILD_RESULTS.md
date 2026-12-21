# Testgaps Build Results — 18 Tes Kompatibilitas Baru (T-01–T-18)

Build: 2026-12-03, atas persetujuan El ("Gas semua 18 tes", 2026-12-03
00:18 WIB). Spesifikasi: `docs/TESTING_GAPS_BUILD_PLAN.md` §6 +
`docs/TESTING_GAPS_PROPOSED_RERUN6.md` §2. Baseline binary M160
(`target/debug/veyra`, sha256
`3f9070e2714330dbb204f9122b3929e7992a1f758295a789d4205fe90e6160e1`) —
sha diverifikasi cocok sebelum gate pertama; **nol rebuild, nol
perubahan `.rs`, nol perubahan engine**.

Sequencing: gate TIDAK dijalankan berdampingan dengan verifikasi
36 situs parent. Probe selesai dulu (kedua log 36 baris `"site":`,
tidak ada proses `veyra`), baru gate dijalankan 2026-12-03 ~00:41 WIB.

Log: `~/workspace/testgaps-build-logs-v/` — satu log per gate run
(kedua driver) + run D-01 + `run-gates-summary.log` (ringkasan
driver). Driver: `run-gates.sh` di dir yang sama.

## §0 Ringkasan hasil

| | |
|---|---|
| Skrip gate baru | **31** (14 Playwright CDP + 13 Puppeteer BiDi + 4 raw-WS CDP) |
| Gate lolos run pertama | 26/31 |
| Gate lolos setelah koreksi gate (lihat §3) | **31/31** |
| Temuan engine baru | **0** (kelima kegagalan run pertama adalah bug gate, bukan engine — §3) |
| D-01 | Lolos, **wired in** ke `run-raw.sh` (raw 16 → 17) |
| D-02 | **TIDAK dihapus** — deviasi dari plan, alasan di §4 |
| Matrix | 187 baris, `gate-capability.py check` OK; VERIFIED **57 → 75** (+18 flip) |

## §1 Hasil gate per tes

Exit code 0 = semua check lolos; angka = jumlah check lolos dari log.
Log per gate: `~/workspace/testgaps-build-logs-v/<nama-skrip>.log`.

| Tes | CDP | BiDi | Catatan |
|---|---|---|---|
| T-01 IndexedDB data plane | 10/10 | 10/10 | Pin no-rollback-on-abort; error shape TypeError + nama di message (§3) |
| T-02 image decoding | 6/6 | 6/6 | PNG/JPEG/GIF/WebP 1×1 + broken data-URI |
| T-03 cascade + inheritance | 5/5 | 5/5 | ID > class > element; `!important`; inherit; inline |
| T-04 `var()` | 5/5 | 5/5 | `:root`, scope elemen, fallback, cycle → fallback |
| T-05 IntersectionObserver | 9/9 | 8/8 | Entry awal sinkron; tanpa re-delivery saat scroll (deviasi) |
| T-06 `@media` (CDP-only) | 6/6 | — | Raw WS; dsf 2 + mobile:true → -32602 |
| T-07 viewport override (CDP-only) | 5/5 | — | Raw WS; `getLayoutMetrics` + rect `100vw` |
| T-08 flex/grid | 5/5 | 5/5 | Ordering saja (bukan `gap`) |
| T-09 `position: sticky` | 3/3 | 3/3 | Computed `sticky`, geometri = twin relative, tidak menempel |
| T-10 `<iframe>` | 3/3 | 3/3 | Tanpa nested context; ZERO request src; tanpa IDL `src` (§3) |
| T-11 `@import` | 3/3 | 3/3 | Rule impor tidak teraplikasi; ZERO request |
| T-12 `<template>` | 4/4 | 4/4 | Isi = direct children; `content` undefined; `getElementById` menemukan isi |
| T-13 DOM paint pixels | 3/3 | 3/3 | Pixel (10,10) merah; pusat `#blue` biru; ukuran PNG = viewport live (§3) |
| T-14 `createIsolatedWorld` (CDP-only) | 4/4 | — | Raw WS; kembalikan id konteks UTAMA (deviasi, koreksi spesifikasi fase 4) |
| T-15 fetch cap 6 (CDP-only) | 2/2 | — | maxActive teramati **6**; ke-10 gambar `complete` |
| T-16 text fallback | 3/3 | 3/3 | Rasio 2× font-size → 160/80; 2× konten → 160/80; deterministik |
| T-17 XPath boundary | 3/3 | 3/3 | `id('a')` kosong; `//comment()` 1; `//namespace::*` kosong |
| T-18 Emulation media/focus (CDP-only) | 17/17 | — | Raw WS; matriks 15 `setEmulatedMedia` + 2 `setFocusEmulationEnabled` |

Skrip (konvensi nama yang ada):

- CDP Playwright — `crates/veyra-devtools/tests/client/`:
  `playwright-indexeddb-data-plane.mjs`, `playwright-img-decode.mjs`,
  `playwright-css-cascade.mjs`, `playwright-css-var.mjs`,
  `playwright-intersection-observer.mjs`,
  `playwright-position-sticky.mjs`, `playwright-iframe-nocontext.mjs`,
  `playwright-css-import.mjs`, `playwright-template.mjs`,
  `playwright-flex-grid.mjs`, `playwright-paint-pixels.mjs`,
  `playwright-fetch-cap.mjs`, `playwright-text-fallback.mjs`,
  `playwright-xpath-boundary.mjs`.
- BiDi Puppeteer — `crates/veyra-bidi/tests/client/`:
  `puppeteer-indexeddb-data-plane-bidi.mjs`, `puppeteer-img-decode-bidi.mjs`,
  `puppeteer-css-cascade-bidi.mjs`, `puppeteer-css-var-bidi.mjs`,
  `puppeteer-intersection-observer-bidi.mjs`,
  `puppeteer-position-sticky-bidi.mjs`, `puppeteer-iframe-nocontext-bidi.mjs`,
  `puppeteer-css-import-bidi.mjs`, `puppeteer-template-bidi.mjs`,
  `puppeteer-flex-grid-bidi.mjs`, `puppeteer-paint-pixels-bidi.mjs`,
  `puppeteer-text-fallback-bidi.mjs`, `puppeteer-xpath-boundary-bidi.mjs`.
- Raw-WS CDP — `crates/veyra-devtools/tests/client/`:
  `cdp-media-query.mjs`, `cdp-metrics-override.mjs`,
  `cdp-create-isolated-world.mjs`, `cdp-emulation-media.mjs`.

## §2 Deviasi yang di-pin (perilaku real, bukan regresi)

Semua deviasi di bawah sudah ada di source sebelum build ini; gate
hanya mem-pin-nya agar tidak berubah diam-diam:

- **T-01 abort tanpa rollback**: put sebelum `abort()` tetap
  terbaca sesudahnya; `onerror` + `onabort` fire; tx inaktif.
- **T-01/T-10 error shape**: Veyra tidak punya `DOMException`
  (preseden M24, `indexed_db_bindings.rs:73-75`) — error IndexedDB
  adalah `TypeError` yang message-nya membawa nama spec
  (`"ConstraintError: …"`, `"InvalidStateError: …"`).
- **T-05**: tidak ada re-delivery saat scroll/layout berubah;
  `rootMargin`/`threshold` diterima tapi diabaikan; `takeRecords()`
  kosong; entry awal sinkron di dalam `observe()`.
- **T-09**: `sticky` diterima sebagai computed value tapi
  dipetakan ke `relative` (`build.rs:59-61`).
- **T-10**: `<iframe>` tanpa nested browsing context; src tidak
  pernah di-fetch; **tanpa IDL accessor `src`**
  (`typeof f.src === 'undefined'`) — ditemukan saat build (§3).
- **T-11**: `@import` di-parse tapi tidak pernah di-fetch/di-apply.
- **T-12**: isi `<template>` adalah direct children;
  `template.content` undefined; `getElementById` menemukan isi.
- **T-14**: `createIsolatedWorld` mengembalikan id konteks UTAMA
  (bukan realm terisolasi) — **koreksi terhadap spesifikasi fase 4**,
  yang salah mengasumsikan isolasi real; event
  `Runtime.executionContextCreated` tetap fire dengan nama +
  `auxData {isDefault:false, type:"isolated"}`, dan evaluate dengan
  contextId itu berbagi global main.

## §3 Koreksi gate (run pertama 26/31 — kelima gagalnya bug gate)

Preseden M112 (gate 8a) / M127 (gate M105): bila gate terbukti salah,
gate yang dikoreksi dan dicatat — engine tidak disentuh. Tidak ada
satu pun ekspektasi yang dilunakkan; ketiga koreksi justru membuat
assert lebih presisi terhadap perilaku real.

### §3.1 T-01 langkah 4 + 10 — bentuk error IndexedDB

Run pertama: `FAIL 4 … expected "ConstraintError", got "TypeError"`
(kedua driver).
Penyebab: audit fase 4 membaca tuple Rust
(`idb_op_error`: `Duplicate` → `("ConstraintError", …)`) dan
mengasumsikannya sebagai nama error JS. Bentuk JS-visible-nya
berbeda: getter `error` (`indexed_db_bindings.rs` ~1605) membangun
`JsNativeError::typ().with_message("{name}: {message}")` — sebuah
`TypeError` yang message-nya `"ConstraintError: A record with this
key already exists"`. Langkah 10 punya bug yang sama
(`e.name` → `"TypeError"`, bukan `"InvalidStateError"`).
Koreksi: langkah 4 membaca `rq.error.name + '|' + rq.error.message`
(`TypeError|ConstraintError: A record with this key already exists`);
langkah 10 membaca `e.message`
(`InvalidStateError: The transaction is not active`). Komentar
header gate diperbarui dengan konvensi ini.
Re-run: **10/10 kedua driver**.

### §3.2 T-10 langkah 1 — `<iframe>` tanpa IDL `src`

Run pertama: `page.evaluate: TypeError: cannot convert 'null' or
'undefined' to object` (kedua driver).
Penyebab: gate mengasumsikan `f.src` ter-reflect seperti `<img>`
(M54). Diagnostik langsung membuktikan elemen ADA
(`tag: "IFRAME"`, `getAttribute('src') === '/frame.html'`,
`contentDocument`/`contentWindow` undefined) tapi
`typeof f.src === 'undefined'` — tidak ada accessor IDL `src`
untuk iframe di `bindings.rs`.
Koreksi: langkah 1 assert `getAttribute('src') + '|' + typeof f.src`
=== `'/frame.html|undefined'` (attribute ter-reflect; tanpa IDL
`src` — pin tambahan, konsisten dengan tidak adanya accessor
`contentDocument`/`contentWindow`).
Re-run: **3/3 kedua driver**.
Koreksi sitasi audit: `tree_builder.rs` berada di
`crates/veyra-html/src/` (bukan `veyra-dom`); isi aturan iframe
(`:52`, `:1940`) terkonfirmasi di sana.

### §3.3 T-13 langkah 1 — ukuran PNG mengikuti viewport live

Run pertama (CDP saja): `FAIL 1 PNG is 800x600: expected "800x600",
got "1280x720"`. BiDi lolos (800x600).
Penyebab: gate meng-hardcode 800x600 (default engine). Screenshot
mencakup SELURUH viewport — dan Playwright menyetel viewport
1280x720 (default-nya) pada jalur CDP; Puppeteer menyetel 800x600
pada jalur BiDi. Diagnostik: `window.innerWidth/innerHeight`
CDP = 1280×720. Bukan bug engine.
Koreksi: kedua twin membaca ukuran viewport live
(`window.innerWidth x innerHeight`) dan membandingkan PNG
dengannya; pixel (10,10) merah + pusat `#blue` biru tidak berubah
(keduanya independen dari viewport).
Re-run: **3/3 kedua driver** (BiDi di-re-run juga demi konsistensi).

## §4 D-01 / D-02

### D-01 `raw-bidi-locate-nodes.mjs` — WIRE IN ✓

Verifikasi overlap dari membaca ketiga skrip: cakupan unik D-01
(tidak ada di skrip M103 `raw-locate-nodes-xpath-bidi.mjs` maupun
di `puppeteer-locate-nodes-bidi.mjs` regresi): langkah 8 sharedId
round-trip (node sebagai arg DAN `this` di `script.callFunction`;
`script.disown` bentuk object DAN bare-string → reuse gagal
`no such handle`), langkah 9 `serializationOptions` maxDomDepth
0 vs 1, langkah 10 bentuk `NodeProperties`, langkah 11
`script.evaluate` kembalikan DOM node dengan sharedId, langkah 7
startNodes bentuk HANDLE (M103 hanya bentuk sharedId), langkah 3
innerText full/partial/ignoreCase/maxDepth, langkah 2 css invalid,
langkah 4 context locator, langkah 6 unknown context/locator.
Komentar header langkah 5 sudah basi ("xpath / accessibility ->
`unsupported operation`") — kode sudah di-update untuk M103
(xpath `//div` locate 3 div urut; accessibility tetap reject) —
**komentar diperbaiki** saat wire in.
Run konfirmasi: `{"ok":true,"steps":11}`, exit 0
(log `raw-bidi-locate-nodes.mjs.log`).
Wire in: `~/workspace/testcap6-logs-v/run-raw.sh` (salinan driver
terbaru, 16 → 17 skrip) + catatan di header driver.
**Catatan untuk parent**: edit ini menyentuh file evidence
re-run 6 fase 1 — parent yang menilai apakah salinan driver itu
boleh berubah, atau wire in harus dipindah ke salinan berikutnya.

### D-02 `raw-bidi-test.mjs` — TIDAK DIHAPUS (deviasi dari plan)

Analisis supersesi plan TETAP BENAR per langkah: `session.status`
dipanggil 6+ skrip raw lain; `browsingContext.create` raw dipanggil
~20 skrip; urutan kausal load-event ditegaskan
`raw-navigation-committed-bidi.mjs` (jalan di raw suite);
navigate/evaluate/title/screenshot/close tercakup
`autocompat-bidi-path.mjs` (22 checks).
**Tapi penghapusan DIBATALKAN**: Rust integration test
`raw_bidi_flow` (`crates/veyra-bidi/tests/integration.rs:952-959`)
memanggil `raw-bidi-test.mjs` lewat `run_node` dan assert exit
sukses + JSON summary. Menghapus file akan merusak
`cargo test -p veyra-bidi`; mencabut test Rust-nya adalah
perubahan `.rs` — di luar mandat build ini (nol perubahan `.rs`).
Keputusan: file TETAP ADA dan TIDAK di-wire ke `run-raw.sh`
(bukan bagian raw suite); penghapusan butuh keputusan parent +
perubahan `integration.rs` terpisah. D-01 punya situasi cerminan
(`raw_bidi_locate_nodes_flow`, `:1325`) — ia sudah tercakup
`cargo test`, wire in ke `run-raw.sh` hanya menambah run standalone.

## §5 H-01 / H-02 + flips matrix

- **H-01**: baris `MutationObserver` ganda (45 + 168) — baris 168
  dihapus, baris 45 dipertahankan (evidence lebih lengkap); baris
  334 `MutationObserver` cross-realm (VERIFIED) tetap.
- **H-02**: 3 kutipan "Runnable test" basi diperbaiki — baris 46
  `innerText` += `cdp-innertext.mjs` + `playwright-innertext.mjs`;
  baris 128 Response handling += `raw-network-response-bidi.mjs`;
  baris 173 SVG creation += `puppeteer-svg-bidi.mjs` / `cdp-svg.mjs`
  (skrip + log regresinya terverifikasi ada).
- **Flip ke VERIFIED (18)**, semua via `gate-capability.py flip`
  dengan evidence log gate yang lolos; `test` = nama skrip gate
  CDP, `since` dibiarkan kosong (build ini bukan milestone):
  `IndexedDB`, Image decoding, Cascade, Inheritance,
  Custom properties, `var()`, IntersectionObserver, `@media`,
  CDP `Emulation.*` (T-06+T-07+T-18), `position: sticky`,
  `<iframe>`, `@import`, `<template>`, Layout, Paint,
  CDP `Page.createIsolatedWorld`, Concurrent subresource fetch,
  Text measurement. Deskripsi baris `Page.createIsolatedWorld`
  dikoreksi (bukan "separate realm" — lihat §2); catatan
  keterbatasan IntersectionObserver diperbarui ke deviasi yang
  di-pin; keterbatasan IndexedDB / Image (GIF 1st frame) / Text
  (No wrap/RTL) dipertahankan.
- **TIDAK flip** (hanya tambah nama gate ke kolom Runnable test):
  XPath 1.0 (49, PARTIAL — Tier-1-only by design),
  Stylesheet collection (80), Compositor (349);
  `document.evaluate` + `XPathResult` tidak disentuh.
- Hasil: `gate-capability.py check` → **OK: 187 features agree**;
  VERIFIED **57 → 75**, PARTIAL tersisa 2 (XPath 1.0,
  `document.evaluate` + `XPathResult`).

## §6 Open items

1. **Wiring regresi — DIPUTUSKAN parent 2026-12-03 ~00:52 WIB:
   DITERIMA.** Ke-31 skrip sudah di client dir dan glob
   `run-regressions.sh` otomatis mengambilnya, jadi baseline
   pindah **193 → 224**. Run regresi penuh 224 skrip sedang
   berjalan (log `~/workspace/testgaps-regressions-logs-v/`,
   binary M160, driver berisi cek sha sebagai perintah —
   celah proses yang dicatat parent testing sudah diperbaiki
   di driver ini) + watchdog 15 menit. Tally 224 menyusul dari
   parent. (D-01 sudah di-wire ke `run-raw.sh`; raw 16 → 17.)
2. **D-02 — DITUTUP parent 2026-12-03 ~00:52 WIB tanpa
   penghapusan.** `raw-bidi-test.mjs` TETAP, bukan dormant:
   dipanggil `cargo test -p veyra-bidi` (`raw_bidi_flow`,
   `integration.rs:956` — bukan :952 seperti dikutip builder),
   hapus = rusak suite. Tidak ada perubahan `.rs`.
3. **Salinan driver `run-raw.sh` — DISELESAIKAN parent testing
   (lihat Parent verification):** salinan re-run 6
   (`~/workspace/testcap6-logs-v/run-raw.sh`) di-revert ke
   versi 16 skrip yang pristine; wiring 17 skrip dipindahkan
   ke salinan baru `~/workspace/testgaps-build-logs-v/run-raw.sh`.
4. **Koreksi spesifikasi fase 4 yang ditemukan saat build** (untuk
   `docs/TESTING_GAPS_PROPOSED_RERUN6.md` bila direvisi): T-14
   mengasumsikan isolasi real (salah — arm kembalikan id konteks
   utama); T-01 mengasumsikan nama error `ConstraintError`
   JS-visible (salah — TypeError + nama di message); T-10
   mengasumsikan IDL `src` untuk iframe (salah — tidak ada
   accessor); T-13 mengasumsikan viewport 800x600 di jalur CDP
   (salah — Playwright 1280x720); sitasi `tree_builder.rs` adalah
   `veyra-html`, bukan `veyra-dom`; T-11 buktinya
   `stylesheet.rs:128` + `:80` (bukan `compiled.rs:84` — sudah
   diterapkan); hitungan skrip §0 adalah 246 (bukan 245).

## Parent verification (testing side — 2026-12-03 ~00:47 WIB)

Parent-verified from source + the raw logs in
`~/workspace/testgaps-build-logs-v/`, independently of the
builder's report-back.

- **31 gate scripts exist** (14 Playwright CDP + 13 Puppeteer BiDi
  + 4 raw-WS CDP), counted in the repo. **32 gate logs** (31 +
  D-01), each exactly 1 `"ok":true` line and 0 FAIL lines; the
  pass counts match the §1 table exactly (T-01 10/10 kedua
  driver, T-02 6/6, T-03 5/5, T-04 5/5, T-05 9/9 CDP + 8/8 BiDi,
  T-06 6/6, T-07 5/5, T-08 5/5, T-09 3/3, T-10 3/3, T-11 3/3,
  T-12 4/4, T-13 3/3, T-14 4/4, T-15 2/2 with `maxActive: 6`,
  T-16 3/3, T-17 3/3, T-18 17/17; D-01 `{"ok":true,"steps":11}`).
- **First-run record preserved:** `run-gates-summary.log` is the
  first-run tally (26/31, the 5 failures named: both IndexedDB
  gates, both iframe gates, paint-pixels CDP) — matching §3.
  The per-gate first-run logs were overwritten by the re-runs;
  the failure evidence survives in the summary log + §3.
- **Binary:** sha256 `target/debug/veyra` verified by the parent
  directly: `3f9070e2714330db…` (M160), binary mtime Dec 2 13:21
  — the M160 build, untouched. The gates ran against M160.
  **Process gap (minor):** the sha check is NOT evidenced in the
  logs — `run-gates.sh` carries only a comment ("sha verified
  before run"), no `sha256sum` command. Next build: make the sha
  check a command in the driver, not a comment.
- **No `.rs` changed** since the builder started (find over
  `crates/`, empty). **Probe-36 logs untouched** (mtimes 17:26 /
  17:33 / 17:40 UTC — the parent's run). Gates ran after the
  probe finished, as required.
- **Gate corrections (§3) verified from source:**
  - T-01: `named_error` at `indexed_db_bindings.rs:73-75`
    ("A `TypeError` whose message carries the spec error name
    (M24 precedent — Veyra has no `DOMException`)") and the
    getter at `:1612` building
    `JsNativeError::typ().with_message("{name}: {message}")`.
    The correction is justified.
  - T-10: no `contentDocument`/`contentWindow` accessor and no
    iframe `src` accessor in `bindings.rs` (the `src` accessor
    at `:2503` belongs to the `<img>` prototype, M54). The
    corrected gate asserts `getAttribute('src') + '|' + typeof
    f.src` — attribute reflected, no IDL `src`.
  - T-13: both logs show "PNG matches the viewport size OK" +
    real pixels (10,10) red, `#blue` centre blue — the corrected
    gate reads the live viewport instead of hardcoding 800x600.
- **T-05 asymmetry (9 vs 8) explained — counting, not coverage:**
  both scripts assert the same 9 checks (1+2 combined, 3–9).
  The CDP script counts the combined 1+2 check as 2
  (`passed += 2` for the two targets), the BiDi script's `eq()`
  counts it as 1. Same assertions; the tally differs.
- **T-14 correction verified:** the log shows all 4 checks —
  createIsolatedWorld returns a numeric executionContextId,
  `executionContextCreated` fires with name iso1 + isolated
  auxData, the second world returns the SAME executionContextId
  (deviation pinned), evaluate with the world contextId shares
  the main global. The phase-4 spec's real-isolation assumption
  was wrong; the gate pins the actual behaviour.
- **D-01 — parent action taken:** the wiring itself is real (the
  script passes standalone, 11 steps). BUT the builder edited
  the re-run 6 evidence driver (`~/workspace/testcap6-logs-v/
  run-raw.sh`), which would leave the re-run 6 evidence
  inconsistent (driver says 17, logs show 16). The testing
  parent REVERTED that file to the pristine 16-script version
  (restored from `~/workspace/m160-logs-v/run-raw.sh` — diff
  shows only the `L=` line differs) and carried the 17-script
  wiring forward into the NEW latest driver copy,
  `~/workspace/testgaps-build-logs-v/run-raw.sh` (`L=` its own
  dir, header comment corrected). Verified: testcap6 loop 15 + 1
  separate = 16; testgaps loop 16 + 1 separate = 17.
- **D-02 — confirmed:** `raw_bidi_flow`
  (`crates/veyra-bidi/tests/integration.rs:952`) calls
  `run_node("raw-bidi-test.mjs", &[])` and asserts success + a
  JSON summary. Deleting the file would break `cargo test -p
  veyra-bidi`; removing the Rust test is a `.rs` change outside
  this build's mandate. The builder's decision (keep the file,
  do not wire in) is correct. Deletion needs a parent decision
  + an `integration.rs` change.
- **Matrix — verified independently:** `gate-capability.py
  check` run by the parent → "OK: 187 features agree between
  matrix and state file." STATE.json counted by the parent:
  total 187 — VERIFIED **75**, IMPLEMENTED 91,
  NOT_IMPLEMENTED 17, BLOCKED 2, PARTIAL 2 (XPath 1.0 and
  `` `document.evaluate` + `XPathResult` `` — the two remaining
  PARTIAL). All 18 named flips verified VERIFIED in STATE.json
  (including the backticked names `` `var()` resolution ``,
  `` `<iframe>` (sub-frame loading) ``, `` `<template>`
  insertion modes ``). The 3 non-flips confirmed: XPath 1.0
  stays PARTIAL, Stylesheet collection + Compositor stay
  IMPLEMENTED (gate names added only).
- **Verdict: build VERIFIED.** 31/31 gates pass, 0 new engine
  findings, matrix VERIFIED 57 → 75. Open items for the parent
  Veyra: (1) wiring the 18 tests into `run-regressions.sh`
  (moves the 193 baseline — parent decision); (2) D-02 deletion
  (needs a parent decision + `integration.rs` change); (3) the
  D-01 driver fix applied by the testing parent above (noted
  here, no further action).

## §7 Verifikasi wiring parent (2026-12-03 ~01:21 WIB)

- **Wiring DITERIMA.** Ke-31 skrip gate sudah berada di client dir
  (`playwright-*`/`cdp-*` di devtools, `puppeteer-*` di bidi) dan
  glob `run-regressions.sh` mengambil semuanya — baseline pindah
  **193 → 224**.
- **Run regresi penuh 224 skrip: `REGRESSIONS: pass=224 fail=0`.**
  Log `~/workspace/testgaps-regressions-logs-v/` (driver salinan
  `m160-logs-v/run-regressions.sh`, `L=` diupdate, cek sha M160
  sebagai perintah — bukan komentar). Diverifikasi parent dari log
  mentah: 224 file `reg-*.log` (126 CDP + 98 BiDi), 0 kosong,
  0 mengandung FAIL, tidak ada driver jalan. Satu catatan: modprobe
  BiDi youtube gagal goto SendRequest (blokir sandbox yang dikenal,
  bukan regresi engine; skrip exit 0).
- **D-02 DITUTUP.** `raw-bidi-test.mjs` TETAP — bukan dormant
  (dipanggil `cargo test -p veyra-bidi`, `integration.rs:956`);
  hapus = rusak suite. Tanpa perubahan `.rs`.
- **D-01 selesai** (driver evidence re-run 6 sudah di-revert testing
  parent; wiring 17 skrip ada di salinan baru
  `testgaps-build-logs-v/run-raw.sh`).
