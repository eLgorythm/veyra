# ANTRE-3 Batch D Evaluation (M208)
## 1. Scope
Loader async per M208_PLAN + brief desain.
## 2. Baseline
M207 a6aa80c, regresi 367, jscompat 149, matrix 221/136, gate FIXING.

## 3. Fix
- H11: fetch/XHR async — AsyncFetchHook owned request → mpsc receiver; engine fork client per request di thread `veyra-fetch`, ResourceLoader baru per thread, poll di BoaRuntime::tick; abort in-flight reject segera (socket tidak dibatalkan, thread bounded timeout); cap konkurensi global 6 wire / 64 accepted, lebihnya fallback sinkron; fork Err (test double) fallback sinkron persis lama. Keepalive quota ditahan sampai settle/abort. Network record via Arc<Mutex> async sink, drain per-tab di after_js_for.
- M5: ResourceLoader per browser context (map ctx→loader, forked client, jar/cache bersama via Arc; caps diterapkan ke semua loader; set_http_client membuang loader fork lama; clear_data reset semua).
- M19: BiDi navigate wait dihormati — `none` spawn + return segera (navigation null), navigate baru meng-abort pending konteks sama; `interactive`/`complete` await load penuh.

## 4. Gate
antre3d 8/8 Playwright + 8/8 BiDi (server delay): slow fetch nonblocking, abort <2s, parallel order, XHR nonblocking, cap 6 (12×700ms), tab lain/navigate wait none, cookie isolation/wait complete, body settle. Negctl M207: PW 3/8, BiDi 2/8 (start 4.0s, abort resolved 4.0s, order slow,fast, XHR send 2.5s, cap total 8.4s, wait none 3.0s).

## 5. Angka builder
- Gate antre3d 8/8 PW + 8/8 BiDi; negctl M207 PW 3/8 BiDi 2/8.
- Battery: default 2073/0, realtext 2095/0, nodefault 2073/0, stub 85/0, TND 104/47 set identik kanonis, fuzz 2000/0, M11 style+geometry hash tidak bergerak.
- Regresi 369/369 (367+2 gate baru; cdp-xhr + puppeteer-xhr-bidi pin blocking lama dibalik ke nonblocking, rerun hijau).
- Raw 17/17, Gate3 23/23, jscompat 149+149+6, matrix 221/136.
- Pin test async-settle diperbarui: resources.rs 2, network_bidi.rs 1, network.rs 2 (poll tick bounded); await_promise_fast memompa selama async in-flight.
- Sha debug 029896d4, release 68ba7dca (byte-stable rebuild terverifikasi).

## 6. Sisa jujur
- Preflight CORS tetap sinkron via sync hook (fetch+XHR cross-origin non-safelisted masih bisa freeze selama preflight).
- Abort menghentikan penantian promise, socket belum dibatalkan di transport (fase 2 tokio::select).
- Navigasi utama load_html tetap sinkron di engine; wait=none dibebaskan di level dispatch BiDi (spawn), command yang sudah masuk antrean actor tetap jalan, navigate terbaru menang terakhir.
- `interactive` return sesudah complete (kondisi terpenuhi, tidak sebelum DCL).
- Fork + runtime tokio baru per request async; queue >64 fallback blocking.
- Record fetch dokumen lama yang selesai pasca-navigasi mendarat di network log dokumen baru tab yang sama.
- ANTRE-3 batch C (rendering Medium/Low) belum disentuh; gate READY hanya bila parent adjudikasi H11 beres.

## 7. Verifikasi parent (2026-12-18 ~09:11 WIB)

Parent independen: build exit 0 sha identik, gate antre3d 8/8 dua jalur, negctl 3/8+2/8, battery 2073/2095/2073 stub 85/0 TND identik, hash M11 utuh, regresi 368/369 (playwright-location-href flake beban, rerun isolasi parent 8/8 exit 0 — efektif 369/369), raw 17/17, Gate3 23/23, jscompat 149+149+6, matrix 221/136. Verdict: M208 DONE. H11 tertutup → Critical/High nol → gate audit READY (Batch C Medium/Low tercatat, bukan penghalang).
