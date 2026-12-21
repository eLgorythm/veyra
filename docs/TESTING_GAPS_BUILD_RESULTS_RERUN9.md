# Build 9 Tes Re-run 9 — Hasil

El approve semua 9 usulan + 6 hygiene 2026-12-13 16:42 WIB.
Baseline M194 `5852330`: regresi 330/330, jscompat 121/0/0,
matrix 216/118, binary debug `5a71d82b…` / release `8efb26d2…`
(sha perintah abort di driver tally). Log mentah
`~/workspace/testgaps9-build-logs-v/` (371 file, `findings.md`).
Nol `.rs`, tanpa mock, DEFERRED 0, tidak commit (parent).

## Tally akhir

- **Regresi 340/340** (330 baseline + 10 gate baru ter-wire glob),
  0 FAIL dari 340 log `reg-*.log`.
- **jscompat 141/0/0 CDP + 141/0/0 BiDi, cross-path 6/6**
  (121 → 141, section J 20 check).
- **Matrix 216 fitur, VERIFIED 118 → 128**, `check` OK.

## Per tes

- **T9-01 jscompat section J** (±20×2): postMessage self/
  mismatch/MessageEvent ctor, visibilityState+hasFocus,
  structuredClone fidelitas/DataCloneError/transfer-neuter,
  MessageChannel delivery/queue/close, port transfer via
  window.postMessage, CSS.escape digit/dash/space/control,
  unhandledrejection/rejectionhandled/timely-catch, toStringTag
  window/navigator/element/IDB, reportError filename. 20/20
  kedua driver.
- **T9-02 pin deviasi clone M191+M193** (8×2): bigint+circular
  DataCloneError, typed array→ArrayBuffer, Map/Set plain
  kosong, RegExp/class/Error plain own-props, Date utuh,
  structuredClone transfer port throw, BroadcastChannel absen
  (koreksi: `onmessageerror` ada sebagai null-prop), worker
  postMessage JSON.
- **T9-03 pin deviasi M192+M194** (6×2): flip visibility tanpa
  `visibilitychange` + hasFocus tetap true di background,
  text/comment/doctype `[object Node]`, CSS.escape lone
  surrogate→U+FFFD, reportError filename URL halaman, iterator
  proto `[object Object]`, toStringTag sampel.
- **T9-04 postMessage/MessagePort kedalaman** (8×2): sibling
  `frames[i]` dua arah, rantai child→parent→child, re-transfer
  port hop kedua via relay child, close-drop, origin srcdoc +
  about:blank mewarisi creator, transfer ArrayBuffer via
  window.postMessage neuter + data utuh, queue-before-start.
- **T9-05 kedalaman 4 pin terbuka** (8×2): IDBDatabase tanpa
  EventTarget (tx/request punya), handler IDL IDB, worker.
  onerror tidak fire, style append/textContent/link dinamis tak
  diterapkan + insertRule/adoptedStyleSheets absen, fragment
  spasi (anchor `a.hash` undefined, URL ctor literal,
  URLSearchParams utuh), location.hash settle encode.
- **T9-06 background/activate kedalaman** (6+6): BiDi raw
  `browsingContext.create {background:true}` hidden at-load,
  activate, idempoten, close→visible, activate tertutup error
  `no such browsing context`; CDP `Target.activateTarget`
  flip, idempoten, id tak dikenal/tanpa params error
  `activateTarget needs targetId`, close→visible, tertutup
  error `No target with given id`.
- **T9-07 batch flip putaran 2**: 10 flip VERIFIED ber-evidence
  log regresi run ini via `gate-capability.py flip` — `fetch()`
  (cors-fetch 31/31), `URL`/`Blob`/`FormData`/`AbortController`/
  `URLSearchParams` (fetch-companions ALL OK), `Element.matches/
  closest`, `Event/CustomEvent+dispatchEvent`, `addEventListener`,
  `requestAnimationFrame+performance.now`. Matrix row diperbarui.
- **T9-08 refresh evidence PARTIAL**: 7 baris (Shadow DOM,
  XPath 1.0, iframe, frameset, document.evaluate, document.write,
  bfcache) last_run → log regresi run ini, last_result PASS,
  status tetap PARTIAL.
- **T9-09 guard infra**: (1) label probe-to-table diturunkan
  dari pin package.json (Playwright 1.66.0 terbukti); (2)
  battery-flake-rerun pencocokan nama tahan drift prefix
  `<known>_` (fixture drift lolos, prefix tanpa underscore
  tetap REAL); (3) `battery-corrupt-deps-guard.sh` baru —
  Exec format error → hapus deps korup + rerun sekali
  (fixture terbukti); (4) `gate-capability.py check`
  normalisasi backtick nama.

## Hygiene 6

H9-01 label probe basi → T9-09.1. H9-02 last_run PARTIAL →
T9-08. H9-03 last_result XPath → T9-08. H9-04 konvensi backtick
di header matrix + guard T9-09.4. H9-05 catatan deps korup di
header matrix + guard T9-09.3. H9-06 konvensi sitasi VERIFIED
historis di header matrix.

## Temuan

Detail `findings.md`: koreksi onmessageerror, anchor hash
undefined, link dinamis tak diterapkan, bentuk error
activateTarget, 3 orphan server veyra dari gate (dibunuh by
PID sebelum tally). Nol temuan engine baru; semua pin apa
adanya.

## Verifikasi independen parent Testing (2026-12-13 ~17:2x WIB)

Log mentah `~/workspace/testgaps9-build-logs-v/` (371 file):
`REGRESSIONS: pass=340 fail=0`, 340 log reg, 0 FAIL; jscompat
`"passed":141` dua jalur. Matrix `check` parent: **OK 216
fitur**, VERIFIED 128. Git 29 file, nol `.rs`, sha akhir M194
persis, identitas commit Elfan Dwi Saputra.

**Verdict parent: build 9 tes VERIFIED — regresi 330→340,
jscompat 121→141 dua jalur, matrix VERIFIED 118→128, DEFERRED 0,
nol temuan engine baru. Commit sekali menyusul verifikasi ini.**
