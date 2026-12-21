# Re-run 9 Fase 4 — Audit Tes Kurang, Report-First

Fase 1–3 VERIFIED vs baseline M194, nol temuan engine. Aturan El
2026-12-02: tes baru **report-first** — usulan saja, bangun hanya
setelah El approve. Pola:
`docs/TESTING_GAPS_PROPOSED_RERUN8.md`.

## Scope audit

1. **Kandidat section J jscompat**: permukaan M190–M194 nol hit
   di suite (postMessage, visibilityState/hidden,
   structuredClone/MessageChannel, CSS.escape,
   unhandledrejection/rejectionhandled, Symbol.toStringTag;
   reportError filename belum ter-cover) — usulan check dua
   driver.
2. **Pin terbuka re-run 8** (keempatnya masih apa adanya di
   M194): IDBDatabase EventTarget, `worker.onerror` parent,
   style dinamis, fragment spasi — layak tes kedalaman/pin
   tambahan atau cukup pin sekarang.
3. **Gap fitur**: NOT_IMPLEMENTED + PARTIAL matrix 216/118 —
   audit ulang, kandidat tes vs tetap gap; document.write
   Tier 2 tetap parkir.
4. **Hygiene**: label `probe-to-table.py` 1.65.0 basi, sisa
   re-run 8, temuan fase 1–3 re-run 9 (binary WPT korup,
   flake-policy nama drift sudah diperbaiki).

## Deliverables

`docs/TESTING_GAPS_PROPOSED_RERUN9.md` (usulan bernomor +
prioritas + estimasi check, hygiene, gap; nol tes dibangun,
nol `.rs`, jangan commit); findings
`~/workspace/testgaps9-logs-v/findings.md`; laporan balik
ringkas untuk parent/El.
