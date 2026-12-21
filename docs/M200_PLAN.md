# M200 — Audit, gap closure & implementation completion

Protokol El 2026-12-15 16:17 WIB. Baseline M199 commit
`a159d65`, regresi 351/351, jscompat 149, matrix 221/136.
Repo ~166rb baris Rust, nol TODO/FIXME/unimplemented di src.

## Aturan main

- Fitur baru BERHENTI sampai gate lolos. Selesaikan yang ada.
- Parkir tetap parkir dengan alasan tercatat (keputusan El):
  document.write Tier 2, M79 protokol internal Playwright,
  Bab IV skripsi, fault isolation, DNS. Itu "explicitly
  documented with approved reason", bukan temuan terbuka.
- Temuan dibedakan: cacat terkonfirmasi vs dugaan.
  Jangan mengarang temuan. Perilaku aktual > komentar/docs.

## Fase

1. Audit menyeluruh semua crate: parser/DOM/CSS/layout/paint,
   Boa+bindings, networking/loader, lifecycle tab/navigasi,
   CDP, BiDi, keamanan, error handling, lifecycle resource.
   Sumber temuan: baca kode, dashboard issue/gap terbuka,
   deviasi eval milestone, pin test yang mengakui gap.
2. Klasifikasi Critical/High/Medium/Low/Incomplete, ID unik,
   file, reproduksi, root cause, usulan fix, verifikasi.
   Laporan `docs/AUDIT_M200.md`.
3. Fix Critical → High → Medium yang masuk akal satu
   milestone; sisanya antrean tercatat berprioritas.
4. Suite penuh + battery + regresi + raw + Gate3 + jscompat.
5. Docs sinkron; gate dinyatakan jujur:
   BLOCKED/FIXING/VERIFYING/READY.

Notif tiap fase selesai + selanjutnya (El 2026-12-15).
