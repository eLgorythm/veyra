# Re-run 8 Fase 1 — Capability-Aware Testing vs Baseline M189

Order parent Veyra (El gas 2026-12-12 03:56 WIB): re-run tiga
testing vs baseline M189 (commit `73b7d57`). Antrean re-run 7 habis:
M184 frameLocator, M185 worker-throw, M186 cloneNode/append/prepend,
M187 event deviations, M188 isSecureContext + document.timeline,
M189 Range mutation + Selection.setBaseAndExtent.

## Baseline M189 (dari parent, diaudit Testing 2026-12-12 ~03:57 WIB)

HEAD `73b7d57` tree bersih, binary debug `860cd726…` / release
`af526700…`, matrix **205 fitur / VERIFIED 99** (`check` OK),
regresi **309/309**, jscompat **96/0/0**, CDP **93/16**, battery
**1963/1983/1963/83**, TND **104/47**.

## Aturan mengikat

Audit dulu dari source; test hanya yang ada; tanpa mock; nol
perubahan `.rs`/engine; DEFERRED dilaporkan bukan PASS/FAIL;
VERIFIED hanya dari tes lolos; tes kompatibilitas baru report-first
(fase 4). Koreksi framing parent: Range ada sejak M54, Selection
M58 (mutasi + setBaseAndExtent baru M189); @supports dievaluasi
sejak M147; innerText hidden sejak M48 — jangan klaim absen.
Temuan dicatat `findings.md` saat ditemukan; parent Testing update
Dashboard ACS langsung. Sequencing CPU: cek `pgrep -x
cargo/rustc/veyra`, suite sequential.

## Scope fase 1

1. **Audit matrix M183–M189**: baris untuk encode_fragment (M183),
   frameLocator (M184), worker-throw (M185), cloneNode/append/
   prepend (M186), event deviations (M187), isSecureContext +
   document.timeline (M188), Range mutation (M189) — ada/tidak,
   status benar/tidak, teks basi diperbaiki. Flip hanya
   ber-evidence log run ini via `gate-capability.py flip`, akhiri
   `check` OK.
2. **Suite penuh sequential vs baseline**: battery 4 fase, TND
   (set gagal = daftar kanonis 47 persis), fuzz 2000, M11, WPT,
   regresi 309, raw 17, Gate 3 23, lib counts, Wikipedia gate
   30 dtk, probe modern 36 situs dua driver (di dalam regresi).
   Driver disalin semua dari `~/workspace/m189-logs-v/`, `L=` →
   `~/workspace/testcap8-logs-v`, cek sha perintah abort, diff
   driver vs m189 hanya `L=` + blok sha.

## Deliverables fase 1

- Log mentah `~/workspace/testcap8-logs-v/` (+ `findings.md`).
- Matrix + state ter-update, `check` OK.
- Hasil `docs/TEST_CAPABILITY_RESULTS_RERUN8.md`; parent Testing
  menulis verifikasi independen di doc sama.
- Laporan balik ringkas; output panjang ke file log.
