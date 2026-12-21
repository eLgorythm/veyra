# M199 — Re-run tiga testing (re-run 10)

Digas El 2026-12-15 12:40 WIB. Baseline M198 commit `146a248`,
regresi 349/349, jscompat 141/0/0+6/6, matrix 221/136, CDP 95/16,
BiDi 40. Empat milestone fitur sejak re-run 9 (M195 upload,
M196 clone, M197 batch clone, M198 RO+blob).

## Scope (report-first, capability-aware)

Audit tiga permukaan testing terhadap engine M198, TANPA
mengubah engine demi lolos test:
1. Regresi automation (349 script) — pin basi yang sekarang
   seharusnya hijau (upload/clone/RO/blob membuka perilaku),
   pin yang salah ekspektasi.
2. jscompat (141+6) — probe basi.
3. Matrix/capability (221/136) — baris yang statusnya berubah
   karena M195–M198.
Usulkan test baru hanya untuk perilaku yang SUDAH ada
(M195–M198 + follow-up lama), laporkan daftarnya; bangun yang
jelas dalam scope re-run (pola re-run 9: 9 test dibangun).
Temuan engine = issue dashboard, bukan fix diam-diam —
kecuali pin test yang salah (test yang dibetulkan, dicatat).

## Gate

Suite penuh hijau sesudah perubahan test; negctl untuk test
baru vs binary sebelum fitur terkait bila relevan. Battery,
raw 17, Gate3 23, TND identik. Resume per-fase/per-script.
Notif tiap fase selesai + selanjutnya (El 2026-12-15).
