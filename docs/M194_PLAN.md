# M194 Plan — Batch kecil sisa re-run 8

El gas 2026-12-13 11:00 WIB. Baseline HEAD `4e15e96` (M193),
regresi 328/328, jscompat 121/0/0, matrix 215/117, CDP 94/16.

## 1. Audit parent

- `CSS.escape` absen (css_bindings.rs komentar eksplisit);
  `CSS.supports` ada sejak M147.
- `unhandledrejection`/`rejectionhandled`: nama event dikenal,
  handler bisa di-assign, tak pernah fire. Riset 2026-12-13:
  Boa `HostHooks::promise_rejection_tracker` ada, belum
  di-override; reason tak terbaca dari tracker (state
  pub(crate)) — desain antre + drain + catch internal dengan
  flag penekan (catatan riset lengkap di hidden_files).
- Issue 109: `Object.prototype.toString`/`Symbol.toStringTag`
  keluarga host object (temuan parent M175 A1).
- Issue 110: `reportError` filename (M175 A2).

## 2. Scope

1. `CSS.escape(ident)` sesuai CSSOM serialize-an-identifier
   (null char → U+FFFD, digit awal escape, dll), window+worker
   bila CSS ada di worker.
2. `unhandledrejection` + `rejectionhandled` +
   `PromiseRejectionEvent` (promise, reason) di window (worker
   bila murah): fire sebagai task, handler sebelum drain
   membatalkan, handler sesudah = rejectionhandled. Jujur soal
   timing deviation bila ada.
3. Issue 109: toStringTag untuk host object utama (window,
   document, element keluarga, event, dll — audit dulu mana
   yang salah, perbaiki kelasnya, pin gate).
4. Issue 110: reportError filename benar.
5. Gate sepasang CDP+BiDi, regresi 328→330, negctl vs M193.
   Matrix flip evidence. Dashboard issue 109/110 ditutup bila
   benar-benar beres.

Di luar scope: document.write Tier 2, M79, Bab IV.

## 3. Verifikasi builder

Battery, TND 47 identik, regresi harap 330, raw 17, Gate3 23,
jscompat, lib, matrix. Log m194-logs, parent m194-logs-v.
Eval docs/SMALL_BATCH_RERUN8_EVALUATION.md §§3–6.
Dashboard live-update, tidak commit, satu pohon driver.
