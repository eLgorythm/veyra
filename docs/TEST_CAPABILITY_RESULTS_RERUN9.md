# Re-run 9 Fase 1 — Hasil Capability-Aware vs Baseline M194

Baseline M194 commit `5852330`, binary debug `5a71d82b…` / release
`8efb26d2…` (sha perintah abort di semua driver; akhir run sha
tetap persis). Log mentah `~/workspace/testcap9-logs-v/` (408+
file, termasuk `findings.md`). Nol perubahan `.rs`/engine, tanpa
mock, tidak commit.

## Audit matrix M190–M194

- `gate-capability.py check` awal **gagal 6 masalah**: baris
  M191/M193/M194 nama backtick di matrix vs tanpa backtick di
  state. Dibereskan (nama state disamakan ke matrix, status +
  last_run dipertahankan) → **check OK 216 fitur**.
- Matrix **216 fitur / VERIFIED 118** (IMPLEMENTED 76, PARTIAL 7,
  NOT_IMPLEMENTED 13, BLOCKED 2) — sama baseline, nol flip baru
  (baris M190–M194 sudah VERIFIED; `last_run` 5 baris
  M184/M191/M192/M193/M194 diperbarui ke log regresi run ini).
- Teks basi diperbaiki: header M189/212/106 → M194/216/118, pin
  Playwright 1.65.0 → 1.66.0, baris postMessage "tanpa
  MessageChannel" → sejak M193, baris frameLocator ditambah
  nested M190 + gate depth (CDP 9/9, BiDi 6/6 run ini).
- Gate permukaan baru run ini: postMessage 16/16 dua driver,
  background page 8/8, structuredClone/MessageChannel 13/13 dua
  driver, small-batch M194 13/13 dua driver.

## Suite vs baseline

| Suite | Hasil | Baseline M194 |
|---|---|---|
| Battery default | 1963/0, exit 101¹ | 1964 |
| Battery realtext | 1983+1flake² | 1984 |
| Battery nodefault | 1964/0 | 1964 |
| Battery stub | 83/0 | 83 |
| TND | 104/47, set gagal identik kanonis (`tnd-diff.txt` 0 byte) | 104/47 |
| Fuzz | 2000/2000, 0 panic | 2000 |
| M11 style+geometry | 1/1 + 1/1 | 1/1 + 1/1 |
| WPT tree-construction | 1344/1692 (79,4%), 8 script-on skipped | 1344/1692 |
| Regresi | **330/330** | 330/330 |
| Raw | 17/17 | 17/17 |
| Gate 3 | 23/23 | 23/23 |
| Lib veyra-js / engine-api | 372/372 / 40/40 | — |
| Wikipedia | PASS 9.884 ms / bodyChars 146.938 (budget 30 dtk) | PASS |
| Probe 36 situs | CDP 33/36, BiDi 34/36³ | — |

¹ Satu target tes `wpt_tree_construction` gagal dieksekusi
(`Exec format error`, binary deps korup di `target/`), bukan tes
gagal: 0 FAILED, tally kurang tepat 1. Fase WPT terpisah exit 0
1344/1692 dan nodefault 1964/0 membuktikan target sehat.
² `m12_probe_layouts_stay_out_of_phases` probe-noise — kelas
flake dikenal, nama drift dari `m12_probe_layouts` sehingga
`battery-flake-rerun.sh` sempat mengelas REAL-FAILURE. Rerun
tunggal sesudah suite ok 1/1 (`flake-rerun-m12.log`) = flake
terkonfirmasi per `docs/TESTING_FLAKE_POLICY.md`; kebijakan +
script diperbarui nama driftnya dengan bukti itu.
³ Gagal eksternal dikenal: acid3 + uitestingplayground
sertifikat cacat dua driver, html5test CDP screenshot
font-timeout.

Driver: 6 disalin dari `m194-logs-v`, `L=` → `testcap9-logs-v`,
blok sha-abort tiap driver, diff hanya `L=` + blok sha;
`check-driver-staleness.py` OK. Suite sequential, satu driver.

## Pin terbuka re-run 8 — status apa adanya

- IDBDatabase tanpa metode EventTarget: **masih ter-pin** (PASS
  pin di regresi run ini, dua driver).
- `worker.onerror` parent tidak fire: **masih ter-pin** (PASS pin
  worker-throw-depth run ini).
- `<style>` dinamis tak diterapkan + fragment URL constructor
  spasi literal: pin di jscompat section I — **belum
  terverifikasi run ini** (wilayah fase 3 jscompat).

## Temuan

Nol temuan engine baru. Dua temuan infra/hygiene (binary deps WPT
korup sesaat; nama flake drift) dicatat `findings.md` dan
dibereskan/didokumentasikan. DEFERRED 0.

Verifikasi parent menyusul di doc ini.

## Verifikasi independen parent Testing (2026-12-13 ~15:5x WIB)

Log mentah `~/workspace/testcap9-logs-v/` (408 file): battery
default 1963/0 (satu target WPT korup sesaat, fase WPT terpisah
exit 0), realtext 1983/1 (flake probe-noise, rerun tunggal ok),
nodefault 1964/0, stub 83/0; TND 104/47 `tnd-diff.txt` 0 byte.
Regresi `pass=330 fail=0`, 347 log reg, 0 FAIL. Wikipedia
9.884 ms / 146.938. Probe 33/36 CDP, 34/36 BiDi. Matrix `check`
parent: **OK 216 fitur** (6 masalah backtick beres). Git nol
`.rs`, sha akhir M194 persis.

**Verdict parent: fase 1 VERIFIED — persis baseline M194, matrix
216/118, nol temuan engine, DEFERRED 0. Pin IDBDatabase
EventTarget + worker.onerror parent masih ter-pin apa adanya;
style dinamis + fragment spasi menunggu fase 3.**
