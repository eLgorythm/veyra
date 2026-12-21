# Re-run 7 Fase 1 — Capability-Aware Testing vs Baseline M182: Hasil Builder

Builder fase 1, 2026-12-10. Plan: `docs/TEST_CAPABILITY_PLAN_RERUN7.md`.
Log mentah: `~/workspace/testcap7-logs-v/` (333 file). Binary M182
terverifikasi sha sebagai perintah abort di setiap driver (debug
`bb280b87…`, release `76993a36…`); binary pristine disimpan di log dir
dan di-restore setelah battery/lib (cargo test men-clobber bin target).
Nol perubahan `.rs`/engine. DEFERRED **0**.

## Audit matrix M161–M182

Matrix awal 202 fitur / 92 VERIFIED. Temuan audit (dicatat di
`findings.md` saat ditemukan):

1. **`gate-capability.py check` awal GAGAL 10 masalah** — 5 baris
   VERIFIED (M168, M169, M170, M171, M173) namanya beda antara matrix
   (dengan backtick) dan state file (tanpa backtick), MISSING+STALE
   berpasangan. Diperbaiki dengan menyelaraskan nama state ke nama
   matrix (5 baris, diff bersih); `check` OK sesudahnya. Bukan temuan
   engine.
2. **M163 AX events dan M181 bfcache belum punya baris sendiri**
   (bfcache hanya disebut di baris Navigation + history IMPLEMENTED;
   AX events tidak disebut sama sekali, dan dua baris AX masih bilang
   "no events" — basi sejak M163). Ditambah 2 baris baru:
   - `CDP Accessibility events loadComplete / nodesUpdated (M163)` —
     **VERIFIED**, flip via `gate-capability.py flip` dengan evidence
     log run ini (`reg-playwright-ax-events.mjs.log`,
     `{"ok":true,"passed":13,...}` 13/13).
   - `bfcache (back/forward cache) Tier 1 (M181)` — **PARTIAL**
     (Tier 1 jujur; eligibility spek penuh deviasi tercatat),
     evidence `playwright-bfcache.mjs` + `puppeteer-bfcache-bidi.mjs`
     13/13 kedua driver di run ini.
   Teks "no events" di baris Accessibility tree + CDP Accessibility
   domain diperbarui.
3. Baris milestone lain M161–M182 (document.write PARTIAL, form/DOM
   M162, locateNodes accessibility M164, pause arbitration M165,
   Headers M166, bodyUsed M167, X-HTTP-Method* M168, XHR upload M169,
   Request/Response M170, sibling M171, worker navigator M172,
   import-map scopes M173, location.hash M174, ErrorEvent M175,
   timer throws M176, TextEncoder M177, WebSocket binary M178,
   iframe PARTIAL M179, shadow PARTIAL M180, frameset PARTIAL M182)
   sudah ada dengan status benar; tidak ada flip tambahan — baris
   lebar (CORS, Import maps, Navigation, CDP Accessibility domain,
   dll.) tetap IMPLEMENTED karena tidak ada satu gate yang menutupi
   seluruh klaim barisnya.

**Matrix akhir: 204 fitur — VERIFIED 93, IMPLEMENTED 89, PARTIAL 7,
NOT_IMPLEMENTED 13, BLOCKED 2. `gate-capability.py check` OK.**

## Suite vs baseline M182 (sequential, driver salinan m182)

Semua driver disalin dari `~/workspace/m182-logs-v/` (battery,
regressions, raw, gate3, jscompat, verification), `L=` diupdate di
setiap driver ke `testcap7-logs-v`, diff vs m182 hanya baris `L=` +
blok cek sha abort yang ditambahkan. Master `run-all.sh` sequential
dengan marker fase; `pgrep -x cargo/rustc/veyra` bersih sebelum mulai.

| Suite | Hasil run ini | Baseline M182 |
|---|---|---|
| Battery default | **1963 passed / 0 failed** | 1963 |
| Battery realtext | **1983 / 0** | 1983 |
| Battery nodefault | **1963 / 0** | 1963 |
| Battery stub (veyra-js no-default) | **83 / 0** | 83 |
| TND (engine-api no-default) | **104 passed / 47 failed**, exit 101, **set gagal sama persis** daftar kanonis 47 (`tnd-diff.txt` kosong) | 104/47 |
| Fuzz | **2000/2000, 0 panics** (slowest 1074 µs) | 2000/2000 |
| M11 hash style + geometry | **1/1 + 1/1** | lolos |
| WPT tree-construction | **1344/1692 (79,4%)**, 8 script-on skipped (`wpt-nocapture.log`; angka tidak tercetak di battery log, diambil via run `--nocapture` satu test) | 1344/1692 |
| Regresi | **258/258** (`REGRESSIONS: pass=258 fail=0`) | 258/258 |
| Raw | **17/17** | 17/17 |
| Gate 3 | **23/23** | 23/23 |
| `veyra-js --lib` | **371/371** | 371 |
| `veyra-engine-api --lib` | **40/40** | (dicatat) |
| Gate Wikipedia (budget 30 dtk) | **PASS 10.027 ms, bodyChars 146.909** (di dalam regresi, `reg-playwright-wikipedia.mjs.log`) | ~146.853 |
| Modern probe 36 situs | **CDP 33/36, BiDi 34/36** firstFailure null | 32/36, 33/36 |

Catatan:

- **Smoke 11×2 tidak di-run terpisah** — tercakup regresi (modern
  probe 36 situs kedua driver + gate Wikipedia); plan melarang
  duplikasi run.
- **Cross-check** tidak ada di driver battery m182; cross-path
  jscompat adalah fase 3, tidak di-run di fase 1.
- Kegagalan probe murni eksternal dikenal: acid3 (sertifikat CA
  sebagai end-entity) + uitestingplayground (sertifikat hostname
  lain) kedua driver — penolakan TLS benar; html5test CDP saja
  (screenshot timeout 30 dtk menunggu font, halaman termuat).
  **YouTube lolos kedua driver run ini** (sebelumnya blokir sandbox)
  — variansi eksternal, bukan perubahan engine; binary sama persis
  M182.
- Tidak ada flake (m12/network-auth diam), tidak ada temuan engine
  baru, DEFERRED 0.

## Deliverables

- Log: `~/workspace/testcap7-logs-v/` (driver + log per fase +
  `findings.md` + binary M182 tersimpan).
- `docs/TEST_CAPABILITY_MATRIX.md` + `docs/TEST_CAPABILITY_STATE.json`
  (204/93, `check` OK, catatan §8 re-run 7 ditambahkan).
- Doc hasil ini. Verifikasi independen parent Testing menyusul di
  doc yang sama.

## Verifikasi independen parent Testing (2026-12-10 ~08:5x WIB)

Parent memeriksa log mentah `~/workspace/testcap7-logs-v/` (333 file)
dan repo langsung, bukan mengulang klaim builder:

- **Battery persis baseline**: default 1963/0, realtext 1983/0,
  nodefault 1963/0, stub 83/0 (tally dihitung ulang parent dari baris
  `test result:` tiap log fase). TND 104/47, `tnd-diff.txt` 0 byte —
  set gagal sama persis daftar kanonis 47. M11 style 1/1 + geometry
  1/1. Fuzz 2000/2000 0 panics. WPT 1344/1692 di `wpt-nocapture.log`.
- **Regresi 258/258**: `REGRESSIONS: pass=258 fail=0` di
  `regressions.out`; 275 file `reg-*.log` = 258 regresi (termasuk
  `reg-raw-exception-line-col-cdp`) + 17 raw (`reg-raw-raw-*`),
  0 mengandung FAIL, 0 kosong. Raw 17/17. Gate 3: 23 file, 0 FAIL,
  0 kosong. Lib: veyra-js 371/371, engine-api 40/40.
- **Wikipedia** `{"ok":true,"ms":10027,"bodyChars":146909}` dari log
  regresi. **Probe**: CDP 33/36, BiDi 34/36 firstFailure null
  (dihitung ulang parent per baris `"site":`); gagal CDP acid3/
  html5test/uitestingplayground, BiDi acid3/uitestingplayground —
  eksternal dikenal semua; YouTube lolos kedua driver run ini.
- **Matrix**: `gate-capability.py check` dijalankan parent —
  **OK: 204 features agree**. STATE.json dihitung parent: VERIFIED
  93, IMPLEMENTED 89, PARTIAL 7, NOT_IMPLEMENTED 13, BLOCKED 2.
  Dua baris baru terkonfirmasi: `CDP Accessibility events (M163)`
  VERIFIED, `bfcache Tier 1 (M181)` PARTIAL.
- **Hygiene**: git status hanya 2 file matrix berubah + plan/doc
  hasil baru — nol `.rs`. Sha binary akhir debug `bb280b87…` /
  release `76993a36…` = M182 persis.
- Temuan hygiene audit (name mismatch 5 baris, teks AX basi, dua
  baris hilang) sudah masuk Dashboard ACS tab Temuan saat ditemukan
  dan dibereskan fase ini; statusnya diperbarui parent.

**Verdict parent: fase 1 VERIFIED — semua suite persis baseline
M182, nol temuan engine baru, DEFERRED 0, matrix 204/93.**
