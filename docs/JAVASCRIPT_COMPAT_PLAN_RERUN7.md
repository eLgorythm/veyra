# Re-run 9 Fase 3 — JavaScript Compatibility vs Baseline M194

Fase 1–2 VERIFIED. Plan sebelumnya:
`JAVASCRIPT_COMPAT_PLAN_RERUN6.md` (re-run 8, baseline M189, log
`~/workspace/jscompat7-logs-v/`).

## Baseline jscompat

- **121/0/0 kedua jalur** (section I M183–M189), cross-path
  `veyra both` **6/6**, DEFERRED 0.
- Binary M194 debug `5a71d82b…` / release `8efb26d2…`, cek sha
  perintah abort.

## Aturan + scope

Audit dulu, tanpa mock, nol `.rs`, DEFERRED dilaporkan, tes baru
report-first (fase 4), temuan ke `findings.md`, sequencing CPU,
jangan commit. Scope: (1) run jscompat 121 check × CDP + BiDi +
cross-path 6/6; (2) konfirmasi F1–F4/G2/N1/N2; (3) **verifikasi
pin terbuka re-run 8 yang hidup di jscompat section I**: `<style>`
dinamis tak diterapkan + innerText host dinamis, fragment URL
spasi literal — status apa adanya run ini; (4) audit cakupan
permukaan JS M190–M194 (postMessage, background/visibility,
structuredClone/MessageChannel, CSS.escape, unhandledrejection,
toStringTag, reportError filename) vs suite — bahan fase 4.

## Deliverables

Log `~/workspace/jscompat8-logs-v/`; hasil
`docs/JAVASCRIPT_COMPAT_RESULTS_RERUN7.md` (verifikasi parent
menyusul); laporan balik ringkas.
