# Re-run 8 Fase 2 — Automation Audit BiDi vs CDP vs Baseline M189

Fase 1 VERIFIED (persis baseline, matrix 212/106). Plan sebelumnya:
`AUTOMATION_COMPAT_AUDIT_PLAN_RERUN5.md` (re-run 7, baseline M182,
log `~/workspace/autocompat6-logs-v/`).

## Baseline automation + delta M183–M189

- Re-run 7: **GREEN 22/22 dua jalur**, combined 13/13, worker
  6/6+4/4, both-live 4/4, attach 9/9, ax 44/44, userContext 12/12,
  cross-check 9/9, CDP **92/16**, BiDi **39 arms**.
- Delta: M184 frameLocator menambah `DOM.getFrameOwner` → CDP
  **93/16** (recount wajib dari source, buktikan); BiDi arms
  recount (harap 39 atau jelaskan delta). Permukaan automation
  baru: frameLocator click/fill + Puppeteer frame.click/type
  (M184, gate CDP 6/6 + BiDi 4/4 di regresi fase 1 — kutip, jangan
  duplikasi), worker-throw tidak lagi menghancurkan context
  (M185), cloneNode/append/prepend (M186), event deviations
  (M187), isSecureContext + document.timeline (M188), Range
  mutation (M189). Deviasi M184 tercatat: CSS eksternal child tak
  diterapkan, touch/wheel tak frame-routed, paint child tak
  dikomposit.
- Binary M189 debug `860cd726…` / release `af526700…`, cek sha
  perintah abort.

## Aturan + scope

Sama seperti fase 1: audit source dulu, tanpa mock, nol `.rs`,
DEFERRED dilaporkan, temuan ke `findings.md` saat ditemukan,
sequencing CPU. Scope: (1) recount CDP (harap 93/16) + BiDi arms
dari source, metode bisa direproduksi parent; (2) run audit suite
re-run 7 (jalur 22+22, smoke, combined, worker, both-live, attach,
ax, userContext, cross-check, exception asymmetry, unknown-method,
evaluate-origins, stale-keepalive); (3) audit permukaan baru
M183–M189 dari log regresi fase 1 (`testcap8-logs-v/`), deviasi
dicatat apa adanya; (4) verdict GREEN/YELLOW/RED per jalur.

## Deliverables

Log `~/workspace/autocompat7-logs-v/`; hasil
`docs/AUTOMATION_COMPAT_AUDIT_RESULTS_RERUN6.md` (verifikasi parent
menyusul di doc sama); laporan balik ringkas.
