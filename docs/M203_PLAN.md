# M203 — ANTRE-2 batch A (keamanan + resource cap)

Digas El 2026-12-16 12:50 WIB. Baseline M202 commit
`838d39d`, regresi 357/357, jscompat 149, matrix 221/136.
Gate FIXING. Brief: antre2-brief-2026-12-16.

Scope batch A (docs/AUDIT_M200.md):
- H6 clipboard lintas-origin: secure-context + permission.
- H7 antrian navigasi/reload dibatasi/coalesce.
- H8 cap frame/worker/WS/IDB/blob/console/history.
- H19 rekursi parser CSS dibatasi (@media/calc/:not).
- H32 background repeat loop, H33 nested opacity layer,
  H34 scroll layer raster OOM — cap/tiling sejauh terukur,
  hash M11 jangan bergerak.
- Medium: M2 blob URL cek origin, M4 dispose bersihkan
  clipboard+image cache, M9 satu definisi isSecureContext.

Yang tak selesai tetap tercatat; gate FIXING.
Gate diskriminan vs negctl M202, battery, regresi
357+gate, raw 17, Gate3 23, jscompat 149, TND identik.
Notif tiap fase + selanjutnya.
