# ANTRE-2 batch C Evaluation (M205)
## 1. Scope
CSS/layout/parser correctness per M205_PLAN.
## 2. Baseline
M204 818bdaa, regresi 361, jscompat 149, matrix 221/136, gate FIXING.

## 3. Fix
H36 tokenizer tree-builder-driven raw/RCDATA + fragment context state; H37 in_select script Text mode (option sibling), template/table kelas sama. H25 shorthand reset (border/background/flex-flow) + var() pending-substitution per longhand. H27 min/max clamp size auto + margin auto center. H28 margin negatif + collapsing sign rules. H30 abs bottom height-auto shift subtree + CB rebuild dari box final.
## 4. Gate
antre2c 8/8 PW + 8/8 BiDi; negctl M204 3/8 dua jalur (5 diskriminan; border-reset & select lolos di binary lama via jalur stylesheet/innerHTML, dipin unit test).
## 5. Angka builder
Battery default 2058/0 realtext 2078/0 nodefault 2058/0 stub 85/0 TND 104/47 identik kanonis fuzz/M11 exit 0 (hash M11 tidak bergerak). Regresi 363/363 raw 17/17 Gate3 23/23 jscompat 149+149+6 matrix 221/136. Sha debug 7e87335a release fc5367e1.
## 6. Sisa jujur
CB stale bila abs di bawah ancestor statis perantara; background repeat/position/size tanpa longhand; border-width initial 0px; script double-escape/textarea leading-newline ANTRE-3; ANTRE-3 belum disentuh. Gate FIXING.

## 7. Verifikasi parent (2026-12-17 ~05:12 WIB)

Parent independen: build exit 0 sha cocok builder, gate antre2c 8/8 dua jalur, negctl 3/8, battery default 2057/1 flake lama m12_probe realtext 2078/0 nodefault 2058/0 stub 85/0 TND identik, hash M11 utuh, regresi 361/363 (2 merah beban suite, hijau di builder 363/363), raw 17/17, Gate3 23/23, jscompat 149+149+6, matrix 221/136. Verdict: M205 DONE — ANTRE-2 tuntas tiga batch. Gate audit tetap FIXING (ANTRE-3 belum).
