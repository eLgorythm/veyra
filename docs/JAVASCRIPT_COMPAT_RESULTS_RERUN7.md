# Re-run 9 Fase 3 — JavaScript Compatibility vs Baseline M194: Hasil

Plan: `JAVASCRIPT_COMPAT_PLAN_RERUN7.md`. Log mentah
`~/workspace/jscompat8-logs-v/` (15 file termasuk `findings.md`,
driver `run-jscompat8.sh`). Binary M194 debug `5a71d82b…` /
release `8efb26d2…` dicek sha perintah abort di driver. Nol
perubahan `.rs`/skrip, tanpa mock, tidak commit.

## Tally

- BiDi: `{"ok":true,"passed":121,"failed":[],"deferred":[]}`
- CDP: `{"ok":true,"passed":121,"failed":[],"deferred":[]}`
- Cross-path `veyra both`: `{"ok":true,"passed":6,"failed":[]}`
- Per-section identik kedua jalur: A11 B10 C4 D11 E12 F24 G8 H16
  I25 = 121. Semua exit 0, semua `.err` FAIL 0, DEFERRED 0.
  Persis baseline M194.

## F1–F4 / G2 / N1 / N2

- F1–F4 PASS di kedua jalur (window.onerror, click-to-focus,
  URL.href fragment, location.href setter — terkonfirmasi di
  `.err`).
- Diag G2 0 ms ×2: `polling_order:"sync,promise,queue,timeout"` —
  G2 closed, stabil.
- Diag3 N1: same-evaluate `/pushed3`. N2: `evalMarker:"<wiped>"` +
  `popstate:/` — tidak berubah; traversal same-document, bukan
  restore bfcache, konsisten.

## Pin terbuka section I (apa adanya)

- `PIN dynamic style/innerText not recalculated` PASS dua jalur —
  `<style>` dinamis tetap tak diterapkan, innerText host dinamis
  tetap tak dihitung ulang. Belum berubah di M194.
- `PIN URL ctor fragment space literal (spek: %20)` PASS dua
  jalur — fragment URL ctor tetap spasi literal. Deviasi spek
  ter-pin, belum berubah.

## Audit cakupan permukaan JS M190–M194 vs suite

Nol hit di suite kedua jalur untuk: `postMessage` (M191),
`visibilityState`/`document.hidden` (M192), `structuredClone` /
`MessageChannel` (M193), `CSS.escape`, `unhandledrejection`,
`rejectionhandled`, `Symbol.toStringTag` (M194). `reportError`
ada 2 hit section H lama (identitas event); filename benar M194
belum ter-cover jscompat. Permukaan M190–M194 ter-cover gate
milestone regresi fase 1 kedua driver; kandidat section J untuk
fase 4 report-first — tidak ada tes baru dibangun di fase ini.

**Nol temuan engine, DEFERRED 0.**

## Verifikasi independen parent Testing (2026-12-13 ~16:1x WIB)

Log mentah `~/workspace/jscompat8-logs-v/` (15 file): dua baris
`"passed":121`, cross-path `"passed":6`, pin dynamic style +
fragment spasi PASS dua jalur, semua `.err` FAIL 0. Git nol `.rs`.

**Verdict parent: fase 3 VERIFIED — 121/0/0 dua jalur, cross-path
6/6, DEFERRED 0, persis baseline. Pin terbuka re-run 8 keempatnya
masih apa adanya di M194 (IDBDatabase + worker.onerror fase 1;
style dinamis + fragment spasi fase ini). Permukaan M190–M194
belum ter-cover jscompat, kandidat section J fase 4.**
