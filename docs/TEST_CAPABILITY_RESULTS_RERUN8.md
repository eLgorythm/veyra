# Re-run 8 Fase 1 — Capability-Aware Testing vs Baseline M189: Hasil Builder

Builder fase 1, 2026-12-12. Plan: `docs/TEST_CAPABILITY_PLAN_RERUN8.md`.
Log mentah: `~/workspace/testcap8-logs-v/` (385 file). Binary M189
terverifikasi sha sebagai perintah abort di setiap driver (debug
`860cd726…`, release `af526700…`); binary pristine disimpan di log
dir dan di-restore setelah battery/lib/WPT + rerun flake. Nol
perubahan `.rs`/engine. DEFERRED **0**.

## Audit matrix M183–M189

Matrix awal 205 fitur / 99 VERIFIED, `check` OK. Temuan (dicatat di
`findings.md` saat ditemukan): **belum ada baris sendiri** untuk
M183–M189; teks basi cloneNode/append/prepend "absent everywhere"
(baris createDocumentFragment, ada sejak M186) dan Range mutation
"absent" (baris Range/Selection/TreeWalker, ada sejak M189; Range
sejak M54, Selection sejak M58); baris iframe PARTIAL belum menyebut
frameLocator M184. Semua diperbaiki fase ini.

Ditambah **7 baris sempit §5, semua flip VERIFIED** via
`gate-capability.py flip` ber-evidence log regresi run ini:

| Baris baru | Evidence run ini |
|---|---|
| Fragment percent-encode set (M183) | encode-fragment 6/6 dua driver |
| `frameLocator` resolve + click/fill (M184) | framelocator 6/6 CDP, 4/4 BiDi (deviasi CSS eksternal child/touch-wheel/paint dicatat di Limits) |
| Worker throw isolation (M185) | error-surface 8/8 dua driver |
| `cloneNode` / `append` / `prepend` (M186) | clonenode 10/10 dua driver |
| Event deviations bundle (M187) | event-deviations 14/14 dua driver |
| `isSecureContext` + `document.timeline` (M188) | small-batch 10/10 dua driver (`@supports` M147 + `innerText` hidden M48 dipin, bukan gap) |
| Range mutation + `Selection.setBaseAndExtent` (M189) | range-mutation 12/12 dua driver |

**Matrix akhir: 212 fitur — VERIFIED 106, IMPLEMENTED 84, PARTIAL 7,
NOT_IMPLEMENTED 13, BLOCKED 2. `gate-capability.py check` OK.**
Catatan §8 re-run 8 ditambahkan.

## Suite vs baseline M189 (sequential, driver salinan m189)

Semua 6 driver disalin dari `~/workspace/m189-logs-v/`, `L=` →
`testcap8-logs-v`, diff vs m189 hanya `L=` + blok cek sha abort.
Master `run-all.sh` sequential dengan marker fase;
`pgrep -x cargo/rustc/veyra` bersih sebelum mulai.

| Suite | Hasil run ini | Baseline M189 |
|---|---|---|
| Battery default | **1963 passed / 0 failed** | 1963 |
| Battery realtext | **1982 / 1 failed** — flake timing (di bawah) | 1983 |
| Battery nodefault | **1963 / 0** | 1963 |
| Battery stub | **83 / 0** | 83 |
| TND | **104 passed / 47 failed**, exit 101, **set gagal sama persis** kanonis 47 (`tnd-diff.txt` kosong) | 104/47 |
| Fuzz | **2000/2000, 0 panics** (slowest 819 µs) | 2000/2000 |
| M11 style + geometry | **1/1 + 1/1** | lolos |
| WPT tree-construction | **1344/1692 (79,4%)**, 8 script-on skipped | 1344/1692 |
| Regresi | **309/309** (`REGRESSIONS: pass=309 fail=0`) | 309/309 |
| Raw | **17/17** | 17/17 |
| Gate 3 | **23/23** | 23/23 |
| `veyra-js --lib` | **371/371** | 371 |
| `veyra-engine-api --lib` | **40/40** | 40 |
| Gate Wikipedia (30 dtk) | **PASS 7.958 ms, bodyChars 146.929** (di dalam regresi) | ~146.9k |
| Modern probe 36 situs | **CDP 34/36, BiDi 34/36** firstFailure null | 33–34/36 |

Catatan:

- **Satu-satunya deviasi tally: realtext 1982/1.**
  `layout::tests::segmentation_subcounters_partition` panik
  "seg buckets partition segmentation within probe noise: timed
  468.64 vs phase 591.96" — tes sensitif timing. Rerun tunggal
  sesudah suite (sequential, `realtext-flake-rerun.log`): **ok
  exit 0**. Flake beban CPU terkonfirmasi, bukan regresi; tally
  run utama tetap dilaporkan apa adanya.
- Kegagalan probe murni eksternal dikenal: acid3 +
  uitestingplayground (sertifikat cacat) kedua driver — penolakan
  TLS benar. html5test dan youtube lolos kedua driver run ini.
- Smoke/probe di dalam regresi, tidak diduplikasi. Tidak ada
  temuan engine baru, DEFERRED 0.

## Deliverables

- Log: `~/workspace/testcap8-logs-v/` (driver + log per fase +
  `findings.md` + binary M189 tersimpan).
- `docs/TEST_CAPABILITY_MATRIX.md` + `docs/TEST_CAPABILITY_STATE.json`
  (212/106, `check` OK).
- Doc hasil ini. Verifikasi independen parent Testing menyusul di
  doc yang sama.

## Verifikasi independen parent Testing (2026-12-12 ~04:4x WIB)

Log mentah `~/workspace/testcap8-logs-v/` (385 file) diperiksa
parent: battery default 1963/0, realtext 1982/1, nodefault 1963/0,
stub 83/0 (tally dihitung ulang dari baris `test result:`); satu
gagal realtext `segmentation_subcounters_partition` (probe noise
timing) dan rerun tunggalnya `ok. 2 passed` di
`realtext-flake-rerun.log` — flake beban CPU, bukan regresi. TND
104/47, `tnd-diff.txt` 0 byte. Regresi `pass=309 fail=0`, 326 log
reg (309 + 17 raw), 0 FAIL. Wikipedia 7.958 ms / 146.929. Probe
firstFailure null 34/36 kedua driver. Matrix `check` dijalankan
parent: **OK 212 fitur**, STATE VERIFIED 106 / IMPLEMENTED 84 /
PARTIAL 7 / NOT_IMPLEMENTED 13 / BLOCKED 2. Git hanya doc, sha
akhir M189 persis.

**Verdict parent: fase 1 VERIFIED — persis baseline M189 (satu
flake timing terkonfirmasi), matrix 212/106, nol temuan engine,
DEFERRED 0.**
