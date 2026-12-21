# ANTRE-3 Batch A Evaluation (M206)
## 1. Scope
Perf/cap per M206_PLAN.
## 2. Baseline
M205 5490895, regresi 363, jscompat 149, matrix 221/136, gate FIXING.

## 3. Fix
H23 memo MatchContext (parts ptr, prefix, node ptr) + sibling cache walk ~ / +: descendant no-match 21,6s→30,9ms unit; gate eksternal negctl 72,3s/165,4s vs baru <3s. M30 font cache cap (resolve 512, face 256, leaked 64MiB, raster 128, DB sekali per rasterizer, shaper 128). M33 history 32MiB trim + global 1000/32MiB. M35 canvas image_data 2^24 px throw, path 262144, save 1024.
## 4. Gate
antre3a 8/8 PW + 8/8 BiDi. Negctl M205: PW 6/8 (check1 72,3s, check2 165,4s > ambang 3s eksternal; performance.now virtual jadi timing diukur node), BiDi 0/8 cascade timeout 15s/send. Check5 imageData throw juga di binary lama (TypeError) — diskriminasi dari unit test. Check4 history length JS tak mencerminkan trim core (fold sinkron) — cap dipin unit test.
## 5. Angka builder
Battery default 2068/0 realtext 2090/0 nodefault 2068/0 stub 85/0 TND 104/47 set identik kanonis, fuzz/M11 exit 0 hash tak bergerak. Regresi 363/365 (framelocator-depth + first-use flake beban, rerun isolasi masih merah di bawah beban: 8/9, median 53,5ms), raw 17/17, Gate3 23/23, jscompat 149+149+6, matrix 221/136. Sha debug d0043776, release 4418f471.
## 6. Sisa jujur
Memo tak di-cap (seorde StyleMap per pass); canvas_surfaces per runtime belum dibatasi; degradasi path/save parsial terhitung; history.length JS vs trim core; ANTRE-3 batch B/C/D belum. Gate FIXING.

## 7. Verifikasi parent (2026-12-17 ~17:54 WIB)

Parent independen: build exit 0, gate antre3a 8/8 dua jalur, negctl gagal sesuai harapan, battery default 2068/0 realtext 2090/0 nodefault 2068/0 stub 85/0 TND identik kanonis, hash M11 utuh, regresi 364/365 (satu merah timing first-use median 54ms di bawah beban; builder 363/365 dua flake sama), raw 17/17, Gate3 23/23, jscompat 149+149+6, matrix 221/136. Verdict: M206 DONE. Gate audit tetap FIXING (ANTRE-3 batch B/C/D belum; H11 High terakhir di batch D).
