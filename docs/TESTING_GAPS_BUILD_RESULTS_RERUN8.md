# Build 12 Tes Re-run 8 — Hasil

El approve "Gas semua 12 tes" 2026-12-12 06:07 WIB. Usulan
`docs/TESTING_GAPS_PROPOSED_RERUN8.md`, plan
`docs/TESTING_GAPS_BUILD_PLAN_RERUN8.md`. Baseline M189
`73b7d57` (binary debug `860cd726…` / release `af526700…`,
cek sha perintah abort di driver). Log mentah
`~/workspace/testgaps8-build-logs-v/` (373 file, termasuk
`findings.md` + probe). Nol perubahan `.rs`/engine, tanpa mock.

## Tally akhir

- **Regresi penuh 323/323** (309 baseline + 14 gate baru
  ter-wire glob), 0 FAIL, 323 log `reg-*.log`.
- **jscompat 121/0/0 kedua jalur** (96 → 121, section I
  +25), cross-path `veyra both` **6/6**, diag G2/diag3 exit 0.
- **Matrix 212 fitur, VERIFIED 106 → 114**, `check` OK;
  kolom test STATE kosong 77 → 0.
- DEFERRED 0. Sha akhir tetap M189 persis.

## Per tes

- **T8-01 jscompat section I** permukaan M183–M189: 18 check
  × 2 driver (encode_fragment, cloneNode/append/prepend,
  eventPhase/stopImmediate/passive/composedPath/isTrusted,
  isSecureContext, timeline, Range extract/clone/delete/
  surround, setBaseAndExtent) + 1 PIN berlabel: fragment URL
  constructor spasi literal `#a b` (spek `%20`; location.hash
  benar `#a%20b#c`).
- **T8-02 frameLocator kedalaman**: CDP 8/8, BiDi 6/6.
  Nested resolve/visible/getByRole/count/first/nth/detach/
  re-add jalan; **PIN temuan: nested click CDP timeout +
  tidak mendarat**, sedangkan BiDi `leaf.click/type`
  mendarat — asimetri baru tercatat.
- **T8-03 pin deviasi M184**: 6×2 — stylesheet eksternal anak
  tidak diterapkan (rect 384 vs 123px; inline 55 + `<style>`
  77 diterapkan), wheel/touch tidak frame-routed, paint anak
  tidak dikomposit (0 pixel merah screenshot, decoder PNG
  tanpa dependensi), computed border widths `0px` semua.
- **T8-04 pin deviasi M187**: 6×2 — origin timeStamp offset
  dari performance.now + monoton, konstanta subclass absen,
  cancelBubble=false/returnValue=true no-op, konstanta Event
  + warisan instance. **Koreksi temuan**: IDBDatabase tidak
  punya metode EventTarget sama sekali (add/remove/dispatch
  `undefined`) — pin disesuaikan, lebih kuat dari §6.
- **T8-05 pin deviasi M186+M189**: 8×2 — replaceChildren/
  before/after absen, cloneNode options-object truthy=deep,
  dirty value/checked tidak ter-clone, live range lain tidak
  ter-update, MO tanpa record mutasi Range, insertNode
  Document tidak throw / Doctype HierarchyRequestError.
- **T8-06 worker-throw kedalaman**: 6×2 — throw berulang +
  reportError terkumpul internal cancelable=true, terminate
  + worker baru pong, page hidup. **PIN temuan**:
  `worker.onerror` parent tidak pernah fire (spek: fire).
- **T8-07 @supports + innerText ke jscompat**: 6×2 statis
  fixture (CSS.supports logika, @supports true/false,
  innerText display/visibility). **Temuan**: `<style>`
  dinamis tidak diterapkan + innerText host dinamis memuat
  teks hidden — di-pin 1 check section I.
- **T8-08 XPath/document.evaluate**: 8×2 — snapshot/item,
  first, number, string, boolean, predikat atribut, invalid
  SyntaxError, namespace resolver. Baris PARTIAL kini punya
  evidence driver (tetap PARTIAL Tier 1).
- **T8-09 batch flip**: 8 flip VERIFIED ber-evidence log run
  ini via `gate-capability.py flip` — Event propagation,
  MutationObserver, Range/Selection/TreeWalker, innerText,
  CSS.supports(), getBoundingClientRect, History API
  (jscompat F kini menggerakkan back/forward/popstate),
  window.location. 0 check baru.
- **T8-10 pin asimetri exception N3**: raw 4+4 — CDP
  exception.description membawa pesan + unknown -32601; BiDi
  PIN exception tanpa message + unknown `error:"unknown
  method"` tanpa kode numerik.
- **T8-11 kebijakan flake**: `docs/TESTING_FLAKE_POLICY.md` +
  `tests/smoke/battery-flake-rerun.sh` (kelas 3 tes dikenal,
  rerun tunggal, tally flake terpisah, gagal nyata tidak
  ditutupi); diuji 4 skenario fixture.
- **T8-12 cek kebasian driver**:
  `tests/smoke/check-driver-staleness.py` (L= semua driver =
  log dir, sha-abort ada, tanpa region baris hardcoded);
  menangkap fixture basi + 2 driver testcap8 tanpa sha-abort
  sendiri (run-all/run-verification delegasi).

## Hygiene 6

H8-01 header matrix ke M189/212/106+sha; H8-02 kolom test
STATE disinkron dari matrix (124 terisi, 0 kosong); H8-03
issue 113 dicatat di matrix (hanya dashboard, tidak ada di
repo); H8-04 evidence driver XPath; H8-05 sitasi iframe/
frameset ke log regresi re-run 8; H8-06 catatan flake di
TESTING_FLAKE_POLICY.md.

## Temuan jujur (semua di-pin eksplisit, findings.md)

1. Nested frameLocator click CDP timeout/tidak mendarat
   (BiDi mendarat).
2. IDBDatabase tanpa metode EventTarget.
3. `worker.onerror` parent tidak fire.
4. Style dinamis tidak diterapkan; innerText dinamis memuat
   hidden.
5. Fragment URL constructor tidak percent-encode spasi.
6. Deviasi §6 M184/M186/M187/M189 ter-pin apa adanya
   (T8-03/04/05), asimetri N3 ter-pin (T8-10).

Verifikasi parent menyusul di doc ini.

## Verifikasi independen parent Testing (2026-12-12 ~06:5x WIB)

Log mentah `~/workspace/testgaps8-build-logs-v/` (373 file):
`REGRESSIONS: pass=323 fail=0`, 323 log reg, 0 FAIL; jscompat
`"passed":121` dua jalur, cross-path 6/6. Matrix `check` parent:
**OK 212 fitur**, VERIFIED 114 / IMPLEMENTED 76 / PARTIAL 7 /
NOT_IMPLEMENTED 13 / BLOCKED 2. Git nol `.rs`, sha akhir M189
persis.

**Verdict parent: build 12 tes VERIFIED — regresi 309→323,
jscompat 96→121 dua jalur, matrix VERIFIED 106→114, DEFERRED 0.
Temuan jujur ter-pin: nested frameLocator click CDP timeout
(BiDi mendarat, asimetri baru), IDBDatabase tanpa EventTarget,
worker.onerror parent tak fire, style dinamis tak diterapkan +
innerText host dinamis, fragment URL ctor spasi literal.**
