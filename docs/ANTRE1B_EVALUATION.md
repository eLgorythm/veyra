# Sisa ANTRE-1 — evaluasi M202

## 1. Audit parent

Lihat docs/M202_PLAN.md + ANTRE1_EVALUATION.md §6.

## 2. Scope & gate

Sisa ANTRE-1; gate FIXING.

## 3. Fix diterapkan

Tiga area sekuensial + adjudikasi koordinator.

Area A (CSP/policy): eval/Function/string-timer
EvalError tanpa 'unsafe-eval' (stub realm, automation
evaluate tetap jalan — koordinator menambah gate
privilege untuk evaluate/callFunctionOn + restore stub
saat navigasi ke dokumen yang mengizinkan eval);
style-src-elem/attr + nonce; form-action; upgrade-
insecure-requests; block-all-mixed-content; SRI
script/link fail-closed; meta-CSP preload;
Permissions-Policy delegasi iframe allow (28 fitur,
live gate clipboard+autoplay); document.referrer +
referrerpolicy elemen; HSTS ws->wss; history policy
per entry; report-uri/report-to POST best-effort;
srcdoc warisi policy parent; sandbox drain
submit/navigate (allow-forms end-to-end, _top/_parent
= allow-top-navigation, _blank dibuang).

Area B (jaringan/cookie): DNS rebinding — resolve
sebelum connect, validasi address-space initiator,
pin IP hasil validasi (TOCTOU tertutup), pool
terpisah per address-space, jawaban campuran
fail-closed; PNA preflight opt-in (ACAPN + ACAO,
cache per origin/method); WS mixed throw sinkron
SecurityError + pin hostname; SameSite
site-for-cookies top_level diplumb; public-suffix
list bersama (bukan PSL penuh).

Area C (auth/automation): token auth BiDi
(/session/<token128>, bare/salah 403) + CDP wrong
token 403; numeric ID acak di sumber alokasi
(tab/target/context/frame/worker/loader/req,
invarian main-frame==target utuh); BiDi preload
scope per sesi + prune; worker objectId ownership;
keepalive terkirim sinkron sebelum fetch return +
quota kumulatif 64KiB; sandbox popups/modals/
downloads terverifikasi vakum.

## 4. Gate & negctl

Gate baru playwright-antre1b + puppeteer-antre1b-bidi:
14/14 dua jalur. Negctl binary M201 (88e3fc6a):
3/14 dua jalur — 11 check diskriminan; nondiskriminan
jujur: meta-preload (preload tak terfetch di M201),
rebinding localhost (sudah terblokir PNA M201),
keepalive pagehide (sudah terkirim M201). Gate
antre1 lama 20/20 dua jalur sesudah adjudikasi
automation-evaluate.

## 5. Suite & battery

Battery default 2005/0, realtext 2022/3 (flake lama
timings/m12_probe/dns — rerun isolasi ketiganya
exit 0), nodefault 2004/1 (flake dns, rerun exit 0),
stub 83/0, TND 104/47 set identik kanonis, fuzz
exit 0, M11 style+geometry exit 0. Regresi 357/357
(355 + 2 gate antre1b), raw 17/17, Gate3 23/23,
jscompat 149/0/0 + 149 + 6/6, matrix 221/136
(tak berubah). Sha debug 98afbe61, release 03a8e555
(reproduksi sesudah battery).

## 6. Sisa

Gate tetap FIXING. Sisa jujur: font/media/object/
base-uri vakum (jalur fetch absen); Permissions-
Policy geolocation/camera/mic/notifications/
fullscreen/payment API absen (plumbing delegasi
ada); popups/modals/downloads vakum; HSTS preload
list tak di-embed; securitypolicyviolation event
absen; report tak mencakup style-inline/frame-src;
eval lintas-realm frame longgar; WASM tak digate
CSP; unsafe-hashes/hash style tak dievaluasi; SRI
dynamic insertion + module integrity absen; fetch
referrerPolicy init tak diterapkan; initiator
hostname diasumsikan publik (fail-closed); PSL
bukan daftar penuh; WS rebinding gagal async, tanpa
opt-in PNA; PNA bisa 2 OPTIONS (deviasi spek);
CDP /json discovery tanpa auth (model Chrome) —
proses lokal yang fetch /json/version atau baca
output CLI tetap bisa connect; suffix realm
sekuensial; ID sekuensial sesudah seed acak;
objectId/backendNodeId numerik kecil (scoped +
ownership).

## 7. Parent verdict

PASS sebagai sisa ANTRE-1, gate tetap FIXING
(2026-12-16 ~12:00 WIB). Parent: sha cocok builder
(98afbe61/03a8e555), gate 14/14 dua jalur, negctl
3/14, battery 2004/2023/2004/83 (flake lama, rerun
isolasi exit 0), TND identik, regresi 357/357, raw
17/17, Gate3 23/23, jscompat 149+149+6. Battery
parent kepotong restart VM berkali-kali dan diulang;
angka akhir dari run yang selesai. Sisa jujur §6
(font/media/object CSP, HSTS preload, CDP discovery
tanpa auth model Chrome, dll) — FIXING, bukan READY.
ANTRE-2 berikutnya atas pilihan El.
