# Build 20 Tes Usulan Re-run 7 — Plan

Persetujuan El 2026-12-10 09:23 WIB: **"Gas semua 20 tes"**
(menjawab presentasi fase 4). Usulan lengkap:
`docs/TESTING_GAPS_PROPOSED_RERUN7.md` (T-01–T-20, ±150 check
kedua driver). Preseden: build 18 tes re-run 6 (31 skrip gate,
31/31 lolos, matrix VERIFIED 57→75, wiring regresi diterima).

## Aturan mengikat

- Capability-aware: test hanya fitur yang ada; tanpa mock; **nol
  perubahan `.rs`/engine** di chat Testing. Gate yang gagal karena
  bug engine = temuan jujur dicatat apa adanya, bukan tes dibengkokkan
  diam-diam dan bukan engine diubah dari sini.
- **T-04 `encode_fragment`**: dibangun sebagai pin deviasi eksplisit
  (preseden re-run 6) dengan ekspektasi spek ditulis di komentar
  gate + findings; fix keep-set adalah pekerjaan engine parent
  Veyra (sudah dinotifikasi). Saat fix mendarat, pin ini yang
  berbalik dan gate diperbarui.
- Binary M182 (debug `bb280b87…`, release `76993a36…`), cek sha
  perintah abort di driver. Sequencing CPU: cek `pgrep -x
  cargo/rustc/veyra`, suite sequential, jangan berdampingan cargo
  lain (chat Benchmark bisa run berat).
- Temuan dicatat di `findings.md` log dir saat ditemukan; parent
  Testing update Dashboard ACS langsung.
- Hygiene (b) 8 item: kerjakan yang murni doc/matrix (H-01 header,
  H-02 baris fragment, H-03 sitasi twin, H-04 baris basi, dst.
  sesuai doc usulan) — tanpa mengubah klaim status tanpa evidence
  run ini. Gap fitur (c) 14 item: TIDAK dibangun, itu keputusan
  milestone parent/El.

## Deliverables

- Skrip gate baru di client dirs mengikuti pola gate yang ada,
  ter-wire ke glob regresi (baseline regresi naik dari 258;
  tally penuh regresi dijalankan dan dilaporkan apa adanya).
- Log mentah `~/workspace/testgaps7-build-logs-v/`.
- Matrix + state ter-update: flip hanya ber-evidence log run ini
  via `gate-capability.py flip`, akhiri `check` OK.
- Hasil `docs/TESTING_GAPS_BUILD_RESULTS_RERUN7.md`: per tes
  T-01–T-20 hasil + check, tally regresi penuh, matrix sebelum/
  sesudah, temuan. Parent Testing menulis verifikasi independen.
- Laporan balik ringkas; output panjang ke file log.
