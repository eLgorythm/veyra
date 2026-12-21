# Re-run 9 Fase 2 — Automation Audit BiDi vs CDP vs Baseline M194

Plan: `AUTOMATION_COMPAT_AUDIT_PLAN_RERUN7.md`. Log mentah
`~/workspace/autocompat8-logs-v/` (44 file + driver
`run-autocompat8.sh`, `exits.tsv`, `findings.md`,
`recount-protocols.py`). Binary M194 debug `5a71d82b…` / release
`8efb26d2…` dicek sha perintah abort di driver; Playwright pin
**1.66.0** terkonfirmasi `package.json` + `node_modules`.
Nol `.rs`, tanpa mock, DEFERRED 0, tidak commit.

## Recount protokol (dari source, bisa direproduksi parent)

`python3 recount-protocols.py` exit 0:

- **CDP 94 metode / 16 domain** (distinct `Domain.Method` −
  daftar event eksplisit; cross-check region dispatch baris
  1554–6351, methods 94, `same_method_set=True`). Delta +1 dari
  93 re-run 8 persis **`Target.activateTarget`** (M192 background
  page). Page=17, DOM=10.
- **BiDi 39 arms**, delta nol (session 5, browser 4,
  browsingContext 9, network 9, script 7, input 2, storage 3).

## Audit suite (Playwright 1.66.0)

Semua exit sesuai harapan (`exits.tsv`; stale-keepalive exit 1
yang diharapkan):

- **BiDi GREEN 22/22, CDP GREEN 22/22** (0 FAIL kedua jalur),
  `page.content()` PASS dua jalur.
- Combined M122 **13/13**, worker BiDi ok + CDP ok (6/6+4/4),
  both-live **4/4**, attach M148 **9/9**, ax **44/44**,
  userContext **12/12**, ariaSnapshot cross-check **9/9 agree**,
  evaluate-origins **10/10**, unknown-method `-32601`,
  stale-keepalive 5/7 exit 1 (F2 closed), exception asymmetry
  tetap limitasi terdokumentasi (BiDi exceptionDetails tanpa
  description, CDP lengkap).
- Smoke/probe 36 situs **CDP 33/36, BiDi 34/36**; tepat 5 baris
  FAIL eksternal dikenal (acid3 + uitestingplayground sertifikat
  cacat dua driver, html5test CDP screenshot font-timeout),
  YouTube lolos dua driver.

## Permukaan M190–M194 (dari log regresi fase 1, tanpa duplikasi)

`testcap9-logs-v/`, regresi fase 1 330/330: nested frameLocator
depth CDP **9/9** BiDi **6/6** (M190 sembuh), postMessage
**16/16×2** (M191), background page **8/8** (M192),
structuredClone + MessageChannel **13/13×2** (M193), small-batch
CSS.escape/unhandledrejection/toStringTag/reportError **13/13×2**
(M194). Tidak ada asimetri BiDi-vs-CDP baru.

## Temuan

Satu hygiene (di `findings.md` saat ditemukan):
`tests/smoke/probe-to-table.py:34` label driver masih "CDP
(Playwright 1.65.0)" padahal pin 1.66.0 sejak M192 — tabel smoke
run ini membawa label basi, angka tidak terpengaruh; tidak
diedit builder, perbaikan diserahkan parent. Nol temuan engine.

## Verdict builder

**BiDi GREEN 22/22, CDP GREEN 22/22** vs baseline M194; recount
94/16 + 39 arms; DEFERRED 0. Verifikasi parent menyusul.

## Verifikasi independen parent Testing (2026-12-13 ~16:1x WIB)

Log mentah `~/workspace/autocompat8-logs-v/` (44 file): kedua
jalur 22 PASS / 0 FAIL; `exits.tsv` bersih kecuali
stale-keepalive exit 1 yang diharapkan. Recount dijalankan ulang
parent: **CDP 94 metode/16 domain** (delta `Target.activateTarget`
M192), cross-check `same_method_set=True`, **BiDi 39 arms**.
Smoke tepat 5 baris FAIL eksternal dikenal. Git nol `.rs`.

**Verdict parent: fase 2 VERIFIED — GREEN 22/22 dua jalur dengan
Playwright 1.66.0, recount 94/16 + 39 arms, permukaan M190–M194
terkonfirmasi tanpa asimetri baru, nol temuan engine, DEFERRED 0.
Hygiene: label probe-to-table.py masih 1.65.0.**
