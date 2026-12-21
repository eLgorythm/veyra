# Re-run 7 Fase 4 — Audit Tes Kompatibilitas yang Kurang (Report-First)

Fase terakhir re-run 7. Fase 1–3 VERIFIED vs baseline M182
(matrix 204/93, automation GREEN 22/22 dua jalur, jscompat 80/0/0
dua jalur + cross-path 6/6, nol temuan engine).

## Aturan report-first (El 2026-12-02)

Fase ini **audit + usulan saja**. Tidak ada tes baru dibangun,
tidak ada skrip/engine diubah. Daftar usulan dilaporkan ke El +
parent Veyra; pembangunan hanya setelah disetujui. Preseden:
`docs/TESTING_GAPS_PROPOSED_RERUN6.md` (18 tes T-01–T-18, disetujui
El, dibangun terverifikasi 31/31).

## Bahan audit

- Matrix terbaru `docs/TEST_CAPABILITY_MATRIX.md` (204 fitur,
  VERIFIED 93, IMPLEMENTED 89, PARTIAL 7, NOT_IMPLEMENTED 13,
  BLOCKED 2): baris IMPLEMENTED/PARTIAL yang belum punya gate
  penutup klaim penuh adalah kandidat utama.
- Hasil fase 1–3: `TEST_CAPABILITY_RESULTS_RERUN7.md`,
  `AUTOMATION_COMPAT_AUDIT_RESULTS_RERUN5.md`,
  `JAVASCRIPT_COMPAT_RESULTS_RERUN5.md` (termasuk tabel audit
  cakupan JS M161–M182 dan deviasi Tier 1: frameLocator click/fill,
  shadow layout/paint composition + slotchange + :host, bfcache
  eligibility spek, frameset child paint/postMessage).
- Follow-up terbuka tercatat: issue 109 (toString/Symbol.toStringTag
  ErrorEvent/DOMException), 110 (reportError filename), 111 (worker
  ErrorEvent cancelable), 112/113 (audit M176), M174 A1
  `encode_fragment` over-encode `#`→`%23`, A2 gate pin reload
  `about:blank`, `document.createDocumentFragment` belum ada.
- Source engine untuk memastikan fitur benar-benar ada sebelum
  diusulkan sebagai tes (aturan capability-aware: test hanya yang
  terimplementasi; yang belum ada = gap fitur, bukan usulan tes).

## Deliverable

`docs/TESTING_GAPS_PROPOSED_RERUN7.md`: daftar usulan bernomor
(T-01, T-02, …) — tiap usulan: apa yang dites, bukti fitur ada di
source (file/fungsi), driver (CDP/BiDi/raw), perkiraan check,
alasan prioritas. Pisahkan jelas: (a) usulan tes baru, (b) hygiene
matrix/doc, (c) gap fitur (bukan tes — untuk parent/El putuskan
sebagai milestone). Urutkan per prioritas dengan alasan. Log audit
di `~/workspace/testgaps7-logs-v/` bila ada. Laporan balik ringkas:
jumlah usulan per kategori + 5 prioritas teratas.
