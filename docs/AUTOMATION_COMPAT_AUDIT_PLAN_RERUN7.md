# Re-run 9 Fase 2 — Automation Audit BiDi vs CDP vs Baseline M194

Fase 1 VERIFIED (persis baseline, matrix 216/118). Plan
sebelumnya: `AUTOMATION_COMPAT_AUDIT_PLAN_RERUN6.md` (re-run 8,
baseline M189, log `~/workspace/autocompat7-logs-v/`).

## Baseline automation + delta M190–M194

- Re-run 8: **GREEN 22/22 dua jalur**, combined 13/13, worker
  6/6+4/4, both-live 4/4, attach 9/9, ax 44/44, userContext
  12/12, cross-check 9/9, CDP **93/16**, BiDi **39 arms**.
- Delta: M192 Playwright 1.65.0 → **1.66.0** + background page,
  CDP 93 → **94/16** (recount wajib dari source, buktikan metode
  barunya); BiDi arms recount (harap 39 atau jelaskan delta).
  Permukaan baru: nested frameLocator CDP sembuh (M190, depth
  CDP 9/9 BiDi 6/6), postMessage (M191 16/16×2), background page
  (M192 8/8), structuredClone + MessageChannel (M193 13/13×2),
  CSS.escape/unhandledrejection/toStringTag/reportError (M194
  13/13×2) — semua di regresi fase 1, kutip jangan duplikasi.
- Binary M194 debug `5a71d82b…` / release `8efb26d2…`, cek sha
  perintah abort. Playwright pin sekarang 1.66.0 — pastikan
  audit suite pakai pin baru.

## Aturan + scope

Audit source dulu, tanpa mock, nol `.rs`, DEFERRED dilaporkan,
temuan ke `findings.md` saat ditemukan, sequencing CPU, tepat
satu driver, jangan commit. Scope: (1) recount CDP (harap 94/16)
+ BiDi arms, metode bisa direproduksi parent; (2) audit suite
re-run 8 (jalur 22+22, smoke, combined, worker, both-live,
attach, ax, userContext, cross-check, exception asymmetry,
unknown-method, evaluate-origins, stale-keepalive) dengan
Playwright 1.66.0; (3) audit permukaan M190–M194 dari log fase 1
(`testcap9-logs-v/`); (4) verdict per jalur.

## Deliverables

Log `~/workspace/autocompat8-logs-v/`; hasil
`docs/AUTOMATION_COMPAT_AUDIT_RESULTS_RERUN7.md` (verifikasi
parent menyusul); laporan balik ringkas.
