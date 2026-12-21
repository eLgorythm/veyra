# M41 — Decision brief: apa sesudah M40 (touch)

Ditulis 2026-11-09 pagi WIB, sesudah M40 selesai dan terverifikasi mandiri.
Bukan plan, bukan kode — bahan keputusan untuk El sebelum milestone berikutnya dipilih.
Aturan yang berlaku: jangan mulai milestone berikutnya sampai El memilih.

## Posisi sekarang

- M40 DONE (2026-11-09 08:24 WIB): touch hijau — `page.touchscreen.tap` dan
  `locator.tap()` memicu touchstart + touchend + click; disabled "not enabled",
  hidden "not visible"; `navigator.maxTouchPoints` 1 di konteks hasTouch.
  Baterai 789/789 default, 809/809 real-text, devtools 95/95, fuzz 2000/2000.
- Temuan baru M40, BUKAN kegagalan gate: **state JS antar-tab tidak terisolasi.**
  Probe: `window.__marker` yang di-set di satu tab kelihatan di tab lain.
  Dispatch touch CDP ke tab default sesudah navigasi tab hasTouch jadi no-op
  diam-diam (reply `{}` sukses, nol event di kedua halaman).
- Akar (dibaca dari source, `docs/TOUCH_EVALUATION.md` § "NEW FINDING"):
  `Engine` hanya pegang SATU `js_runtime` (engine-api lib.rs:175);
  `setup_js()` (mint runtime Boa baru) hanya jalan saat navigasi;
  `switch_to_tab` (veyra-core browser.rs:192) hanya mengganti indeks aktif.
  Jadi evaluate/dispatch mengikuti runtime tab TERAKHIR yang dinavigasi,
  bukan tab yang dituju. Gate 1 tidak kena karena hanya memakai satu tab.

## Pilihan

### A. Runtime JS per-tab (direkomendasikan)
- Apa: satu `BoaRuntime` per tab; evaluate, dispatch event, dan input
  routing mengikuti tab tujuan, bukan tab terakhir dinavigasi.
- Kenapa dulu: ini satu-satunya pilihan yang berupa LUBANG KEBENARAN,
  bukan fitur yang belum ada. Setiap skrip Playwright multi-tab yang
  mengevaluasi atau dispatch di tab A sesudah navigasi tab B hari ini
  membaca/bertindak pada state B — diam-diam salah, tanpa error.
- Prasyarat bagi: `browser.createUserContext` (isolasi penuh) — kalau
  dikerjakan dulu, ia mewarisi lubang yang sama.
- Biaya: arsitektur, bukan tempelan. Lebih besar dari pola M35–M40.
  Butuh audit dulu sebelum plan: bagaimana `BoaRuntime` dipegang,
  tick loop timer M32, delivery MutationObserver, routing dispatch
  event per tab, dan biaya memori per runtime.
- Gate yang membuktikan: skrip dua tab — set marker di tab A, navigasi
  tab B, baca marker di tab A (harus undefined), dispatch di tab A
  (harus memicu listener A).

### B. BiDi `locateNodes`
- Apa: jalur Puppeteer untuk `page.$` / selector.
- Catatan: lebih kecil dari A, tapi skrip Puppeteer multi-tab mewarisi
  lubang yang sama sampai A selesai. BiDi juga masih tanpa network events.

### C. Global `Element` / `HTML*` + `document.createRange`
- Apa: menutup cek `instanceof HTMLInputElement` dkk di driver Playwright.
- Catatan: kecil-menengah, kemungkinan gap berikutnya di jalur action
  sesudah A. Tidak memperbaiki apa pun di multi-tab.

### D. Navigation history (back/forward)
- Apa: `page.goBack()` / `goForward()` untuk skrip umum.
- Catatan: menengah, fitur yang jelas hilang, tidak terkait lubang A.

### E. Ukuran intrinsic form control
- Apa: input/textarea tanpa ukuran eksplisit hari ini lay out 0 tinggi
  (temuan M38); Chrome memberi ukuran bawaan.
- Catatan: kecil, memengaruhi halaman nyata, tapi gate selama ini
  mengakalinya dengan ukuran eksplisit di fixture.

### F. `browser.createUserContext` (isolasi penuh)
- Apa: konteks dengan isolasi cookie/storage sungguhan.
- Catatan: JANGAN dulu — M40 baru membangun `Target.createBrowserContext`
  minimal (id `ctx-N`, target di-tag + di-route, engine masih berbagi).
  Isolasi penuh tanpa A berarti konteks yang terlihat terisolasi tapi
  state JS-nya bocor antar-tab. A mendahului F.

## Rekomendasi

**A dulu.** Alasannya satu: B–F semuanya bernilai penuh hanya kalau
skrip multi-tab bisa dipercaya, dan hari ini tidak bisa. A juga yang
paling jujur dijadikan headline skripsi (isolasi runtime sebagai
prasyarat interoperabilitas), sementara B–F adalah penutup gap biasa.

Kalau El memilih selain A, itu sah — B dan C tetap memajukan gate
single-tab. Yang tidak disarankan: F sebelum A.

## Yang belum dikerjakan

- Tidak ada kode yang ditulis untuk M41. Audit + plan hanya dibuat
  sesudah El memilih, sesuai pola "bedah dulu".
- ROADMAP.md di repo sudah mutakhir sampai M40; tautan share roadmap
  dari 2026-11-08 (era M1–M28) kedaluwarsa Selasa, 10 Nov 2026, 17:38 WIB
  dan isinya sudah basi — tautan baru hanya dibuat atas permintaan El.
