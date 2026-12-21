# ANTRE-2 batch B — evaluasi M204

## 1. Audit parent

Lihat docs/M204_PLAN.md + AUDIT_M200.md.

## 2. Scope & gate

Batch B; gate FIXING.

## 3. Fix diterapkan

- H13 createIsolatedWorld nyata: sandbox realm di atas
  dokumen sama, global terpisah, DOM sama, contextId
  sendiri, objectId `w<ctx>:<id>`, warisan child frame,
  lazy recreate sesudah navigasi. Console sandbox
  dipreservasi lintas navigasi (tag setContent) dan
  selection dibagi antar-realm (selectText utility
  terlihat main) — dua regresi Playwright yang gate
  regresi tangkap dan difix.
- H15 watermark console+exception per (tab, realm,
  consumer); console.time/timeEnd/timeLog nyata.
- H16 broadcast cap 64→1024, Lagged = log + disconnect
  terkendali, bukan drop diam.
- M13 Log.entryAdded + Performance metrics subset nyata;
  Audits.enable diterima (Puppeteer CDP wajib; nol issue
  = nol event jujur), WebMCP error jujur.
- M14 stub divalidasi: flatten:false/disposeOnDetach:false
  ditolak, worldName init script nyata, tipe divalidasi.
- M15 capabilities BiDi dinegosiasi jujur, dobel
  session.new ditolak, tak terpenuhi = session not created.
- M16 subscription filter contexts/userContexts ditegakkan.
- M17 preload userContexts buatan klien diterima + scoped.
- M18 realm id rotasi tiap navigasi, pair destroyed/created,
  realm basi ditolak.

## 4. Gate & negctl

Gate antre2b 8/8 Playwright + 8/8 BiDi; negctl binary
M203 2/8 dua jalur (6 diskriminan tiap jalur; kontrol
evaluate + DOM-shared/stale-realm nondiskriminan jujur).

## 5. Suite & battery

Battery default 2047/1, realtext 2067/1, nodefault
2047/1 — satu-satunya merah test m13 pin Audits basi,
difix dan rerun isolasi 5/5 (efektif 2048/2068/2048);
stub 85/0, TND 104/47 identik kanonis, fuzz/M11 exit 0.
Regresi 361/361, raw 17/17, Gate3 23/23, jscompat
149+149+6, matrix 221/136. Sha debug 643ff4a6,
release 1d265889. Perjalanan jujur: battery pertama
gagal compile test m202_policy (signature evaluate_in_frame),
regresi pertama 356/361 (setContent/selection/Audits/
preload pin) — semua difix, battery+regresi diulang
final binary; restart VM memotong chain dua kali,
resume tanpa mengulang kerja hijau regresi.

## 6. Sisa

Download allow/waitForDebugger diterima tak terhormati
(klien sah wajib), console main-frame belum spontan,
H16 tanpa test burst deterministik, filter BiDi blocked
network exempt, realm frame basi tanpa koneksi BiDi bisa
lolos, batch C + ANTRE-3 belum disentuh. Gate FIXING.

## 7. Parent verdict

(parent)

## 7. Verifikasi parent (2026-12-17 ~00:58 WIB)

Parent independen: build debug+release exit 0, gate antre2b 8/8 PW + 8/8 BiDi, negctl M203 2/8 dua jalur, battery default 2048/0 realtext 2068/0 nodefault 2048/0 stub 85/0 TND 104/47 identik kanonis fuzz/M11 hijau, regresi 359/361 + rerun isolasi 2 flake beban (framelocator 9/9, first-use median 28,1ms) = efektif 361/361, raw 17/17, Gate3 23/23, jscompat 149+149+6, matrix 221/136. Verdict: M204 DONE. Gate audit tetap FIXING (batch C + ANTRE-3 belum). Sisa jujur: download allow/waitForDebugger diterima tak terhormati, console belum spontan, H16 tanpa test burst deterministik.
