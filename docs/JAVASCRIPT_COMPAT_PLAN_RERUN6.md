# Re-run 8 Fase 3 — JavaScript Compatibility vs Baseline M189

Fase 1–2 VERIFIED. Plan sebelumnya: `JAVASCRIPT_COMPAT_PLAN_RERUN5.md`
(re-run 7, baseline M182, log `~/workspace/jscompat6-logs-v/`).

## Baseline jscompat

- **96/0/0 kedua jalur** (section H M161–M182 sejak build 20 tes),
  cross-path `veyra both` **6/6**, DEFERRED 0.
- F1–F4 + G2 closed; diag N1/N2 perilaku terkini tercatat.
- Binary M189 debug `860cd726…` / release `af526700…`, cek sha
  perintah abort.

## Aturan + scope

Audit dulu, tanpa mock, nol `.rs`, DEFERRED dilaporkan, tes baru
report-first (fase 4 — jangan bangun di sini), temuan ke
`findings.md` saat ditemukan, sequencing CPU. Scope: (1) run
jscompat 96 check × CDP + BiDi + cross-path 6/6; (2) konfirmasi
F1–F4/G2/N1/N2; (3) audit cakupan permukaan JS M183–M189 terhadap
suite (ter-cover jscompat / hanya gate milestone fase 1 / belum —
bahan fase 4): encode_fragment, frameLocator DOM, worker-throw,
cloneNode/append/prepend, event deviations, isSecureContext +
document.timeline, Range mutation. Koreksi framing: Range M54,
Selection M58, @supports M147, innerText M48.

## Deliverables

Log `~/workspace/jscompat7-logs-v/`; hasil
`docs/JAVASCRIPT_COMPAT_RESULTS_RERUN6.md` (verifikasi parent
menyusul); laporan balik ringkas.
