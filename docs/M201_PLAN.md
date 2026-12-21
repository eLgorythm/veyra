# M201 — ANTRE-1 (High keamanan)

Digas El 2026-12-15 22:10 WIB. Baseline M200 commit
`454e523`, regresi 353/353, jscompat 149, matrix 221/136.
Gate FIXING; fitur baru tetap berhenti.

## Scope ANTRE-1 (docs/AUDIT_M200.md)

- H2 sandbox iframe: parse token, tegakkan allow-scripts/
  allow-same-origin/allow-forms/allow-popups sejauh jalur ada;
  tanpa token = paling ketat; opaque origin bila tanpa
  allow-same-origin.
- H3 CSP/XFO/HSTS/Referrer-Policy/Permissions-Policy:
  tegakkan yang terukur (CSP script-src/default-src dasar,
  frame-ancestors/XFO, HSTS upgrade, referrer policy);
  sisanya catat jujur.
- H4 mixed content: https→http subresource diblokir/diupgrade
  per spek dasar.
- H5 SameSite ditegakkan (Lax/Strict/None+Secure).
- H9 fetch integrity: hash salah → reject; keepalive jujur.
- H10 Private Network Access dasar: publik→loopback/LAN
  diblokir.
- H12 CDP/BiDi auth/Origin/Host check + ID tak prediktabel.
- H14 init script CDP scope per konteks/sesi.
- H17 objectId ownership validation bila belum beres M200.

Yang tak selesai satu milestone → tetap ANTRE-1 tercatat,
gate tetap FIXING, jangan klaim READY.

## Gate

Playwright+BiDi diskriminan per-check vs binary M200 untuk
tiap item yang difix. Battery, regresi 353+gate, raw 17,
Gate3 23, jscompat 149, matrix, TND identik.
Notif tiap fase + selanjutnya. Dashboard live (tab Audit
antrean diupdate saat item beres).
