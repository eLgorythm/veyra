# ANTRE-3 Batch B Evaluation (M207)
## 1. Scope
Correctness DOM/parser/CSS per M207_PLAN.
## 2. Baseline
M206 d8a9f35, regresi 365, jscompat 149, matrix 221/136, gate FIXING.

## 3. Fix
- M23 DOM: replaceChild(x,x) no-op (sebelumnya menghapus x); insert fragment + replace divalidasi sebelum mutasi (atomik, tak ada partial move); set/removeAttribute foreign case-sensitive (viewBox tak dobel).
- M24 parser: CRLF/CR -> LF preprocessing; NCR overflow -> U+FFFD (saturating, bukan literal); newline pertama <textarea> distrip; script double-escape state (<!--<script></script>--> satu script).
- M25 serialisasi CSS: string/url di-escape (quote/backslash/control), keyword non-ident di-escape, var(--x, fallback) tak lagi var(var(--x), ...).
- M26 custom property: nama case-sensitive di value parser + CssStyleDeclaration get/set/remove; anggota cycle var() guaranteed-invalid (fallback di dalam cycle tak menyelamatkan, fallback non-anggota tetap berlaku).
- M27: <style media> digerbang media, <style disabled>/<link disabled> tak diterapkan; probe media-dependent mencakup prefers-color-scheme + prefers-reduced-motion (color-scheme tak stale di StyleEngine).
- M34: footer POSIX TZif diparse (std/dst offset, rule Jn/n/Mm.w.d, jam transisi, belahan selatan) dan memerintah sesudah transisi eksplisit terakhir.
- M36: grid definite dua sumbu persis, overlap dibiarkan (tak digeser).

## 4. Gate
antre3b 8/8 Playwright + 8/8 BiDi. Negctl M206 2/8 dua jalur (6 diskriminan; viewBox + serialisasi lolos di binary lama via jalur createElementNS/raw_value, dipin unit/gate tetap).

## 5. Angka builder
Battery default 2069/0, realtext 2091/0, nodefault 2069/0, stub 85/0, TND 104/47 set identik kanonis, fuzz/M11 exit 0 — hash M11 tak bergerak. Regresi 367/367, raw 17/17, Gate3 23/23, jscompat 149+149+6, matrix 221/136. Sha debug d8bb3880…, release c9bdb637….

## 6. Sisa jujur
Serialisasi fungsi koma-joined selain var/calc (gradient direction, font-family list) masih kehilangan koma asli; var() invalid-syntax jatuh ke unset computed-time, bukan invalid parse-time; alternate stylesheet title-set belum; footer POSIX tanpa rule memakai default tzcode AS; ANTRE-3 batch C/D belum disentuh. Gate FIXING.

## 7. Verifikasi parent (2026-12-17 ~22:31 WIB)

Parent independen: build exit 0 sha stabil, gate antre3b 8/8 dua jalur, negctl 2/8, battery 2069/2091/2069 stub 85/0 TND identik, hash M11 utuh, regresi 367/367, raw 17/17, Gate3 23/23, jscompat 149+149+6, matrix 221/136. Verdict: M207 DONE. Gate audit tetap FIXING (ANTRE-3 batch C/D belum; H11 di D).
