# ANTRE-2 batch A — evaluasi M203

## 1. Audit parent

Lihat docs/M203_PLAN.md + AUDIT_M200.md.

## 2. Scope & gate

Batch A; gate FIXING.

## 3. Fix diterapkan

Area-A: H6 ClipboardStore (writer_origin+grants),
secure-context+PP wajib, baca lintas-origin butuh
grant clipboard-read (CDP Browser.grantPermissions
nyata), cap 16MiB. H7 reload coalesce ≤1, navigate/
submit cap 16, frame-nav cap 128, history queue cap
1000. H8 cap frame 128/depth16, worker 64, WS 128,
IDB 64DB/256store/64index/100k record/64MiB, blob
10k URL/256MiB, console 10k, history 1000. M2 blob
origin check + CSPRNG uuid. M4 dispose/clear_data
clipboard+image cache. M9 satu is_secure_context_url
di veyra-core; pin crypto-gating check3 flip sah
(about:blank secure ala Chrome).
Area-B: H19 nesting @media≤64, value≤128, calc≤128,
:not≤64, to_css iteratif. H32 tile cull+pattern
block+backstop 1M draw. H33 opacity depth≤16,
live≤32Mpx, layer depth≤32, retained≤32Mpx. H34
raster ≤16384/axis ≤16.7Mpx semua layer/scroll.
Hash M11 tak bergerak.

## 4. Gate & negctl

playwright-antre2a + puppeteer-antre2a-bidi 11/11
dua jalur. Negctl binary sumber 838d39d (binary
M202 asli terhapus cleanup storage; dibangun ulang
dari worktree commit itu, sha 4763027e) 5/11 dua
jalur — 6 diskriminan (clipboard, reload, navigate,
history, M9, blob cap); nondiskriminan jujur:
same-origin control, blob cross-origin (sudah
terblokir jalur lama), CSS recursion, raster,
frame cap (tak crash di binary lama pada skala gate;
dibuktikan unit test 50k nesting/100k²).

## 5. Suite & battery

Builder: battery default 2035/0, realtext 2054/1
(flake dns lama, isolasi ok), nodefault 2034/1
(dns sama), stub 85/0, TND 104/47 set identik
kanonis, fuzz/M11 exit 0. Regresi 357/359 di suite
+ 2 crypto isolasi hijau sesudah pin M9 diperbaiki
(cdp-crypto, puppeteer-crypto-bidi) = 359/359;
framelocator-depth flake lama lolos rerun. Raw
17/17, Gate3 23/23, jscompat 149+149+6, matrix
221/136 check OK. Perjalanan jujur: battery dua
kali restart — coalesce traverse mematahkan
popstate per-call (diadjudikasi: cap saja, tanpa
coalesce) dan unit test-nya; negctl binary M202
terhapus cleanup storage, dibangun ulang dari
worktree 838d39d; driver kepotong restart VM di
regresi, resume per-script. Sha debug 9594ec49,
release 9981490e.

## 6. Sisa

BiDi permissions.setPermission belum ada; console
watermark sesudah cap; queue worker_actions/
postMessage/csp_reports belum dicap; clipboard
write tanpa grant (ala Chrome); Drop/clone rekursif
programatik >cap; background non-integer kena cap
1M; konten lewat cap raster blank (bukan tiling);
opacity/layer lewat cap merge/inline. ANTRE-2
batch B/C belum disentuh. Gate FIXING.

## 7. Parent verdict

PASS batch A, gate tetap FIXING (2026-12-16 ~18:40
WIB). Parent: sha cocok builder (9594ec49/9981490e),
gate 11/11 dua jalur, negctl 5/11, battery
2035/2055/2035/85, TND identik, regresi 359/359,
raw 17/17, Gate3 23/23, jscompat 149+149+6, hash
M11 utuh. Battery builder dua kali restart karena
cap navigasi memakan popstate — adjudikasi traverse
tak coalesce benar. Batch B/C belum disentuh;
FIXING, bukan READY.
