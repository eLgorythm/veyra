# Build 9 Tes Re-run 9 — Plan

El pilih 2026-12-13 16:42 WIB (via parent): bangun **semua 9
usulan** T9-01…T9-09 + 6 hygiene
(`docs/TESTING_GAPS_PROPOSED_RERUN9.md`). Baseline M194
`5852330`: regresi **330/330**, jscompat **121/0/0** + 6/6,
matrix **216/118**, binary debug `5a71d82b…` / release
`8efb26d2…`.

## Aturan mengikat

Test hanya yang ada; pin deviasi apa adanya; nol `.rs` kecuali
hygiene infra tes; tanpa mock; DEFERRED bukan PASS/FAIL;
VERIFIED hanya tes lolos; **gate per-check terisolasi
(try/catch per check — pelajaran negctl fail-fast M194)**;
dashboard live-update; sequencing CPU, tepat satu driver; cek
sha perintah abort. Sesudah terbangun + terverifikasi parent:
**commit sekali** author=committer Elfan Dwi Saputra
<elfansaputra2@gmail.com>, tanpa trailer AI, mencakup dokumen
re-run 9 + tes baru (pola re-run 8) — commit oleh parent
Testing sesudah verifikasi, bukan builder.

## Scope

T9-01 jscompat section J (±20×2, 121→±141); T9-02 pin deviasi
clone subset M191+M193; T9-03 pin deviasi M192+M194; T9-04
postMessage/MessagePort kedalaman lintas frame; T9-05 kedalaman
4 pin terbuka re-run 8; T9-06 twin BiDi background page +
activateTarget kedalaman; T9-07 batch flip IMPLEMENTED putaran 2
(±8 flip, 0 check); T9-08 refresh evidence PARTIAL; T9-09 guard
infra kelas berulang. Plus 6 hygiene. Gate baru ter-wire glob
regresi; tally akhir regresi penuh + jscompat dua jalur +
cross-path; matrix flip hanya ber-evidence, akhiri `check` OK.

## Deliverables

Log `~/workspace/testgaps9-build-logs-v/` (+ `findings.md`);
hasil `docs/TESTING_GAPS_BUILD_RESULTS_RERUN9.md` (verifikasi
parent menyusul, lalu commit); laporan balik ringkas.
