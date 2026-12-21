# M202 — sisa ANTRE-1

Digas El 2026-12-16 03:52 WIB. Baseline M201 commit
`d8bb1d4`, regresi 355/355, jscompat 149, matrix 221/136.
Gate FIXING.

Scope dari docs/ANTRE1_EVALUATION.md §6:
- CSP eval/Function/string-timer, style-src inline,
  font/media/object/base/form-action, report, upgrade-
  insecure-requests, SRI script/link, meta preload,
  Permissions-Policy selain clipboard + iframe allow,
  document.referrer + referrerpolicy elemen, HSTS
  preload/ws upgrade, history policy.
- DNS rebinding hostname→IP privat, PNA preflight,
  WS mixed throw sinkron.
- SameSite site-for-cookies top_level, public-suffix.
- keepalive unload queue.
- Token auth BiDi/browser endpoint, numeric ID acak
  sejauh tak mematahkan invarian, proses lokal pemalsu.
- BiDi preload scope per sesi, worker objectId ownership.
- Sandbox popups/top-nav/allow-forms end-to-end.

Yang tak selesai tetap tercatat; gate FIXING sampai
High nol. Gate diskriminan vs negctl M201, battery,
regresi 355+gate, raw 17, Gate3 23, jscompat 149,
TND identik. Notif tiap fase + selanjutnya.
