# M198 — ResizeObserver + blob URL

Digas El 2026-12-15 08:27 WIB. Baseline M197 commit `d6742d0`,
regresi 347/347, jscompat 141/0/0+6/6, matrix 221/134, CDP 95/16,
BiDi 40.

## Audit parent

Keduanya absen total (grep nol): tidak ada `ResizeObserver`,
tidak ada `URL.createObjectURL`/`revokeObjectURL`, skema `blob:`
tidak dikenal loader. Blob/File ada sejak M83/M195, layout
geometry ada (getBoundingClientRect), MutationObserver pola
observer + drain tick ada sejak M23.

## Scope

- `ResizeObserver` Tier 1: ctor callback, observe/unobserve/
  disconnect, entry {target, contentRect, borderBoxSize,
  contentBoxSize, devicePixelContentBoxSize}, initial callback
  async, callback saat ukuran berubah (resize viewport, layout
  berubah), loop error jujur bila callback mengubah ukuran
  (ResizeObserver loop limit exceeded / undelivered notifications
  — pilih perilaku spek, pin di gate). Options box:
  content-box/border-box/device-pixel-content-box sejauh murah.
- Blob URL: `URL.createObjectURL(blob)` → `blob:<origin>/<uuid>`,
  `revokeObjectURL`, loader melayani blob: untuk fetch/XHR/img/
  script/link sejauh jalur yang ada, MIME dari blob type,
  revoke → gagal jujur, URL tak dikenal → gagal jujur.
  Registry per-tab/konteks (isolasi antar tab tetap).
- Worker: createObjectURL di worker kalau murah, catat.

Luar scope: IntersectionObserver, blob URL di navigation
top-level kalau mahal (catat), document.write parkir.

## Gate

Playwright + BiDi diskriminan per-check vs binary M197:
RO initial/resize/unobserve/disconnect/entry shapes/loop;
blob URL fetch/img/revoke/unknown/MIME/isolasi tab.
Battery penuh, regresi 347+gate, raw 17, Gate3 23,
jscompat 141, matrix, TND identik. Resume per-fase/per-script.
