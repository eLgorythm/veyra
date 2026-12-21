# Re-run 8 Fase 4 — Audit Tes Kurang, Report-First

Fase 1–3 VERIFIED vs baseline M189, nol temuan engine. Aturan El
2026-12-02: tes kompatibilitas baru **report-first** — audit +
daftar usulan ke parent/El dulu, bangun hanya setelah El approve.
Pola: `docs/TESTING_GAPS_PROPOSED_RERUN7.md` (20 usulan, semua
dibangun + antrean perbaikannya habis M184–M189).

## Scope audit

1. **Kandidat section I jscompat**: permukaan M183–M189 yang nol/
   parsial hit di suite (frameLocator DOM, cloneNode/append/
   prepend, event deviations, isSecureContext + document.timeline,
   Range mutation; encode_fragment + worker-throw parsial) —
   usulan check per permukaan, dua driver.
2. **Sisa temuan lama belum tertutup**: issue 109 (toString/
   Symbol.toStringTag), 110 (reportError filename), 112/113,
   deviasi M187 (origin timeStamp, passive IndexedDB, konstanta
   subclass), deviasi M184 (CSS eksternal child, touch/wheel,
   paint child), M174 A2 about:blank reload, follow-up
   M162/M169/M170/M173, D7/N1/F1/F2 — mana yang layak tes pin
   baru vs sudah ter-pin.
3. **Gap fitur**: baris NOT_IMPLEMENTED 13 + PARTIAL 7 di matrix
   212 — audit ulang, tandai kandidat tes vs tetap gap.
4. **Hygiene**: sisa dari re-run 7 + temuan fase 1–3 re-run 8
   (region dispatch recount basi sudah diperbaiki; flake
   realtext).

## Deliverables

- `docs/TESTING_GAPS_PROPOSED_RERUN8.md`: usulan bernomor +
  prioritas + estimasi check, hygiene, gap fitur. **Usulan saja,
  nol tes dibangun, nol `.rs`.**
- Findings `~/workspace/testgaps8-logs-v/findings.md`.
- Laporan balik ringkas untuk dipresentasikan parent Testing ke
  El + parent Veyra.
