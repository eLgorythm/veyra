# Build 20 Tes Usulan Re-run 7 — Hasil Builder

Persetujuan El 2026-12-10 09:23 WIB "Gas semua 20 tes". Plan:
`docs/TESTING_GAPS_BUILD_PLAN_RERUN7.md`, usulan
`docs/TESTING_GAPS_PROPOSED_RERUN7.md`. Log mentah:
`~/workspace/testgaps7-build-logs-v/` (driver regresi + log per
gate + `findings.md` + generator). Nol perubahan `.rs` dari
Testing (`crates/veyra-core/src/url.rs` adalah M183 parent).

## Catatan binary (penting)

Build dimulai di binary M182 (debug `bb280b87…`), lalu parent
meluncurkan **M183** (fix `encode_fragment`, disetujui El) paralel:
debug binary berubah `bb280b87` → `8614ab71` di tengah build,
tally regresi pertama abort karena binary berubah di tengah tally
(`regressions-run1-binary-changed.out`, termasuk satu kegagalan
`playwright-websocket-binary` akibat swap). Tally akhir dijalankan
di binary stabil **debug `8614ab71…` / release `6f32cbb6…`** dengan
cek sha abort-bila-berubah di driver. Gate batch 1 terverifikasi di
kedua binary; sisanya di binary M183.

## Hasil per tes

Semua gate hijau kedua driver (pin deviasi eksplisit di nama check
+ komentar gate; temuan lengkap di `findings.md` log dir).

| Tes | Skrip baru | Check | Hasil |
|---|---|---|---|
| T-01 frameLocator/frame click | `playwright-framelocator` + `puppeteer-framelocator-bidi` | 6 + 4 | **PIN deviasi**: frameLocator tidak resolve sama sekali; frame.click/type tidak mendarat; frame.evaluate jalan |
| T-02 createDocumentFragment | pair `document-fragment` | 8 ×2 | Hijau; pin gap `cloneNode`/`append`/`prepend` absen di mana pun |
| T-03 reload about:blank | pair `location-aboutblank` | 4 ×2 | Hijau |
| T-04 encode_fragment | pair `location-fragment-encode` | 5 ×2 | Nilai settle **spek-benar** (`#a#b`); pin deviasi setter hash asinkron |
| T-05 twin CDP M166–M173 | 7 skrip `playwright-{headers,xhttp-method,xhr-upload,request-response,sibling-family,worker-navigator,import-map-scopes}` | 14+17+17+28+18+18+18 = 130 | Hijau semua (fixture+CHECKS verbatim dari gate BiDi) |
| T-06 section jscompat H | edit `jscompat-cdp` + `jscompat-bidi`, fixture `modern-surface.html`/`modern-worker.js` | +16 ×2 | jscompat **96/0/0 dua jalur**, cross-path 6/6 |
| T-07 shadow deviations | pair `shadow-deviations` | 6 ×2 | Pin: klik asli tidak mendarat, slotchange tidak fire, `:host`/`::slotted` tidak berlaku, adoptedStyleSheets absen |
| T-08 bfcache eligibility | pair `bfcache-eligibility` | 3 ×2 | Pin: no-store/unload/websocket tetap di-restore |
| T-09+T-10 error surface | pair `error-surface` | 7 ×2 | Pin 109/110; **111 lebih berat**: reportError/throw worker membunuh engine/context induk, re-goto tidak memulihkan |
| T-11 MutationObserver merge | pair `mutation-observer-merge` | 5 ×2 | Pin koreksi: registrasi **terakhir** menang (matrix bilang pertama) |
| T-12 outerHTML setter | pair `outer-html` | 6 ×2 | Hijau |
| T-13 event propagation | pair `event-propagation` | 7 ×2 | Pin: `composedPath()` [], `eventPhase` undefined, stopImmediatePropagation tak efektif, passive preventDefault berlaku |
| T-14 foreign content | pair `foreign-content` | 6 ×2 | Hijau (SVG/MathML/integration point) |
| T-15 Range/Selection/TreeWalker | pair `range-selection-treewalker` | 8 ×2 | Pin gap extract/clone/deleteContents + setBaseAndExtent/collapseTo*/extend absen; pin 112 filter exception merambat |
| T-16 storage quota | pair `storage-quota` | 6 ×2 | Hijau (QuotaExceededError, partisi origin, sesi) |
| T-17 crypto gating | pair `crypto-gating` | 5 ×2 | Hijau; pin `isSecureContext` absen; sisi non-secure via about:blank (http non-loopback tak terjangkau sandbox) |
| T-18 userAgentData hints | pair `useragentdata-hints` | 4 ×2 | Hijau; pin formFactors/wow64 diabaikan + userAgentData absen di worker |
| T-19 legacy batch | pair `legacy-surface-batch` | 12 ×2 | Pin: CSS.supports 1-arg false, @supports tak diterapkan, innerText memuat hidden, computed width/offsetWidth undefined, display div inline, createObjectURL absen |
| T-20 timing/paint batch | pair `timing-paint-batch` | 7 ×2 | Hijau; pin multipart enctype diabaikan (urlencoded), webgl null |

Total skrip gate baru **41** (17 pasang + 7 twin CDP), ter-wire
otomatis ke glob regresi (`playwright-*`/`cdp-*`/`puppeteer-*`).

## Tally regresi penuh

**`REGRESSIONS: pass=301 fail=0`** (`regressions.out`), binary
debug `8614ab71…` stabil selama tally. 301 = 258 baseline M182 +
41 gate baru build ini + 2 gate `encode-fragment` M183 parent.
jscompat terpisah: **96/0/0 CDP + 96/0/0 BiDi**, cross-path
`veyra both` 6/6, DEFERRED 0.

## Matrix + hygiene

- Matrix **204/93 → 205 fitur / VERIFIED 99**, `gate-capability.py
  check` **OK**. Baris baru `document.createDocumentFragment`
  (H-02). Flip ber-evidence log run ini (6): createDocumentFragment,
  DOM serialization outerHTML/innerHTML, `localStorage`,
  `sessionStorage`, `navigator.userAgentData`,
  `crypto.getRandomValues`/`randomUUID`.
- Hygiene (b) 8 item dikerjakan: H-01 header, H-02 baris fragment,
  H-03 sitasi twin fetch-companions, H-04 baris fragment basi,
  H-05 wording GlobalEventHandlers/MutationObserver (+ koreksi
  merge rule), H-06 duplikasi AX + versi Puppeteer, H-07 sitasi
  gate kabur → nama skrip, H-08 klaim navigasi dikonsolidasi.
  Catatan §8 build ini ditambah.
- Gap fitur (c) 14 item tidak dibangun (keputusan milestone).
  Temuan baru yang layak jadi gap: frameLocator/frame input
  (T-01), worker error membunuh context (111), `cloneNode`/
  `append`/`prepend` absen, Range/Selection method absen,
  composedPath/eventPhase/stopImmediatePropagation, computed
  style width/display, @supports, innerText hidden, multipart.

Verifikasi independen parent Testing menyusul di doc ini.

## Verifikasi independen parent Testing (2026-12-10 ~11:3x WIB)

Parent memeriksa log mentah `~/workspace/testgaps7-build-logs-v/`
(315 file): `REGRESSIONS: pass=301 fail=0`, 301 log `reg-*.log`,
0 mengandung FAIL, 0 kosong — 301 = 258 baseline + 41 gate baru
Testing + 2 gate encode-fragment M183 parent. jscompat section H:
`{"ok":true,"passed":96,"failed":[],"deferred":[]}` kedua jalur
(80 → 96). Matrix `gate-capability.py check` dijalankan parent:
**OK 205 fitur**, STATE dihitung parent VERIFIED 99 / IMPLEMENTED
84 / PARTIAL 7 / NOT_IMPLEMENTED 13 / BLOCKED 2. Git: satu-satunya
`.rs` berubah `crates/veyra-core/src/url.rs` = M183 parent, nol
`.rs` dari Testing; sisanya skrip gate + matrix/doc. Sha binary
akhir debug `8614ab71…` / release `6f32cbb6…` (M183 mendarat
paralel di tengah build; tally pertama abort karena binary berubah
di tengah tally dan disimpan apa adanya, tally akhir di binary
stabil dengan cek sha abort).

Temuan jujur terkonfirmasi dari `findings.md`: T-01 frameLocator
tidak resolve sama sekali + Puppeteer frame.click/type tidak
mendarat (kandidat milestone); worker throw/reportError
menghancurkan context induk (111 lebih berat dari catatan);
cloneNode/append/prepend absen total; empat deviasi event;
merge rule MO registrasi terakhir menang (matrix dikoreksi);
T-04 koreksi — hash settle spek-benar, deviasi nyata setter
asinkron. Semua masuk Dashboard ACS.

**Verdict parent: build 20 tes VERIFIED — 41 skrip gate baru,
regresi 301/301, jscompat 96/0/0, matrix 205/99, deviasi di-pin
eksplisit, nol engine diubah Testing.**
