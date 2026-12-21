# Re-run 9 Fase 1 — Capability-Aware Testing vs Baseline M194

Order parent Veyra (El 2026-12-13 14:57 WIB): re-run tiga testing
vs baseline M194 (commit `5852330`). Sejak re-run 8 (M189):
M190 nested frameLocator CDP, M191 postMessage, M192 Playwright
1.66 + background page, M193 structuredClone + MessageChannel,
M194 CSS.escape + unhandledrejection + toStringTag sweep +
reportError filename (issue 109/110 tutup).

## Baseline M194 (parent; diaudit Testing 2026-12-13 ~14:58 WIB)

HEAD `5852330` tree bersih, binary debug `5a71d82b…` / release
`8efb26d2…`, regresi **330/330**, jscompat **121/0/0** + 6/6,
matrix **216/118**, CDP **94/16**, battery **1964/1984/1964/83**,
TND **104/47**. Audit awal: `gate-capability.py check` **GAGAL 6
masalah** — baris M191/M193/M194 nama beda matrix (backtick) vs
state file (kelas yang sama re-run 7); bereskan di fase ini.

## Aturan mengikat

Audit dulu dari source; test hanya yang ada; tanpa mock; nol
perubahan `.rs`/engine; DEFERRED dilaporkan bukan PASS/FAIL;
VERIFIED hanya tes lolos; tes baru report-first (fase 4).
Temuan ter-pin re-run 8 masih terbuka — verifikasi status apa
adanya: IDBDatabase tanpa EventTarget, `worker.onerror` parent
tak fire, `<style>` dinamis tak diterapkan, fragment URL spasi
literal. Temuan ke `findings.md` saat ditemukan; parent Testing
update Dashboard ACS langsung; jangan commit tanpa parent.
Sequencing CPU, suite sequential.

## Scope fase 1

1. **Audit matrix M190–M194**: baris tiap milestone ada/status/
   teks basi; bereskan 6 masalah `check` (nama backtick);
   flip hanya ber-evidence log run ini via `gate-capability.py
   flip`, akhiri `check` OK.
2. **Suite penuh sequential vs baseline**: battery 4 fase, TND
   (set gagal = kanonis 47 persis; kebijakan flake
   `docs/TESTING_FLAKE_POLICY.md` berlaku), fuzz 2000, M11, WPT,
   regresi 330, raw 17, Gate 3 23, lib, Wikipedia 30 dtk, probe
   36 situs dua driver (di dalam regresi). Driver disalin semua
   dari `~/workspace/m194-logs-v/`, `L=` →
   `~/workspace/testcap9-logs-v`, cek sha perintah abort
   (`check-driver-staleness.py` dipakai), diff driver hanya `L=`
   + blok sha.

## Deliverables fase 1

Log mentah `~/workspace/testcap9-logs-v/` (+ `findings.md`);
matrix + state ter-update `check` OK; hasil
`docs/TEST_CAPABILITY_RESULTS_RERUN9.md` (verifikasi parent
menyusul); laporan balik ringkas.
