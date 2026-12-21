# Build 12 Tes Re-run 8 — Plan

El approve "Gas semua 12 tes" 2026-12-12 06:07 WIB. Usulan:
`docs/TESTING_GAPS_PROPOSED_RERUN8.md` (T8-01…T8-12 + 6 hygiene).
Baseline M189 `73b7d57`: regresi **309/309**, jscompat **96/0/0**,
matrix **212/106**, binary debug `860cd726…` / release
`af526700…`.

## Aturan mengikat

Audit dulu dari source; test hanya yang ada; tanpa mock; nol
perubahan `.rs`/engine; gate gagal karena bug engine = temuan
jujur di-pin eksplisit + `findings.md` saat ditemukan, bukan tes
dibengkokkan; DEFERRED dilaporkan; VERIFIED hanya tes lolos;
sequencing CPU, suite sequential; cek sha perintah abort di
driver. Koreksi framing: Range M54, Selection M58, @supports
M147, innerText M48.

## Scope

- **T8-01** jscompat section I permukaan M183–M189 (±18×2,
  96→±114). **T8-02** frameLocator kedalaman (nesting/role/
  detach). **T8-03/04/05** pin deviasi M184/M187/M186+M189.
  **T8-06** worker-throw kedalaman. **T8-07** @supports +
  innerText hidden ke jscompat. **T8-08** XPath/document.evaluate.
  **T8-09** batch flip IMPLEMENTED ber-evidence (±8 flip, 0 check
  baru). **T8-10** pin asimetri exception BiDi N3. **T8-11**
  kebijakan flake timing battery (dokumentasi + driver).
  **T8-12** cek kebasian driver salinan (skrip + dokumentasi).
- **6 hygiene** dari doc usulan.
- Gate baru ter-wire glob regresi; tally akhir regresi penuh +
  jscompat dua jalur + cross-path; matrix flip hanya
  ber-evidence, akhiri `check` OK.

## Deliverables

Log `~/workspace/testgaps8-build-logs-v/` (+ `findings.md`);
hasil `docs/TESTING_GAPS_BUILD_RESULTS_RERUN8.md` (verifikasi
parent menyusul); laporan balik ringkas.
