# Draf Plan M259 — PerformanceObserver Tier 1 (persiapan seam sesudah M258)

Status: DRAF persiapan proaktif, 28 Desember 2026 pagi WIB. Bukan plan resmi,
tidak ada kode diubah, tidak ada milestone dimulai. M258 WAAPI masih di builder
(regresi berjalan saat draf ini ditulis); plan resmi tetap ditulis parent di
side chat Build Veyra sesudah El menggas.

## Audit kode saat ini (HEAD kerja M258, baca saja)

Yang sudah ada sejak M234 (`crates/veyra-js/src/navigator_window_bindings.rs`,
bagian "performance entries"):

- `performance.mark()` / `measure()` nyata: opsi `startTime`, `detail`
  (disimpan lewat refs `__cb_<id>`), `start`/`end`/`duration`, error spek
  untuk mark yang tidak ada dan `end < start`.
- `getEntries()` / `getEntriesByType()` / `getEntriesByName()` /
  `clearMarks()` / `clearMeasures()` bekerja di atas
  `HostState.perf_entries: Vec<PerfEntry>` (`runtime.rs:2639`, struct di
  `runtime.rs:2671`).
- Entri `navigation` disintesis saat dibaca (`navigation_entry()`):
  `startTime: 0`, `duration: perf_now()` — artinya duration-nya selalu
  "sekarang", bukan waktu load selesai. Ini pin jujur yang layak dibetulkan
  atau minimal dicatat di milestone ini.
- `clearResourceTimings()` no-op; tidak ada entri `resource` sama sekali.

Yang absen total (grep nol di seluruh `crates/`):

- `PerformanceObserver` — konstruktor, `observe()`, `disconnect()`,
  `takeRecords()`, `PerformanceObserver.supportedEntryTypes`: semuanya nol.
- Interface `PerformanceEntry` / `PerformanceMark` / `PerformanceMeasure` /
  `PerformanceNavigationTiming` / `PerformanceResourceTiming` sebagai
  konstruktor/registry: nol. Objek entri sekarang objek polos dengan
  `Symbol.toStringTag` saja, jadi `entry instanceof PerformanceMark` tidak
  bisa benar karena kelasnya tidak ada.
- Tipe entri lain yang biasa diobserve situs: `resource`, `paint`,
  `longtask`, `largest-contentful-paint`, `layout-shift`, `event` — nol,
  dan memang belum ada sumber datanya di engine.

Pola yang bisa dipakai ulang (terbukti di repo):

- Observer dengan antrean record + `takeRecords()` + `disconnect()` yang
  mengosongkan antrean: `intersection.rs` (M216) dan `resize.rs`.
- Registry interface per realm + rantai instanceof: pola M242.
- Install lazy supaya known-fast tidak naik: pola M244/M253/M254.

## Kenapa ini antrean berikutnya yang masuk akal

Urutan antrean sesudah M258 yang sudah dibahas: PerformanceObserver, caches,
popover/fullscreen. Perbandingan bahan pagi ini:

- **PerformanceObserver**: fondasi entri sudah nyata sejak M234, yang kurang
  cuma lapisan observer + interface. Situs analytics/RUM dan banyak framework
  memasang observer ini; tanpa konstruktornya, skrip yang tidak feature-detect
  berhenti di `ReferenceError`. Tier 1-nya kecil dan tidak menyentuh net stack.
- **caches (CacheStorage)**: absen total juga (grep nol), tapi permukaannya
  lebih besar — `caches.open/match/keys/delete/has` + `Cache.add/addAll/put/
  match/keys/delete` di atas storage persisten per konteks, dan pasangan
  alaminya service worker yang masih absen besar. Layak milestone sendiri
  sesudahnya.
- **popover/fullscreen**: sebagian sudah ada — `showPopover`/`hidePopover`/
  `togglePopover` hidup di `document_batch.rs` dengan error spek; yang kurang
  perilaku top-layer/`:popover-open`/light-dismiss dan fullscreen nyata.
  Itu menyentuh layout/paint, risiko lebih besar dari observer.

Rekomendasi: **M259 PerformanceObserver Tier 1**, caches berikutnya.

## Scope Tier 1 yang diusulkan

1. Konstruktor `PerformanceObserver(callback)` + `observe(options)`,
   `disconnect()`, `takeRecords()` mengikuti pola antrean IO/RO:
   callback tidak pernah sinkron dari `mark()`/`measure()`; entri diantrekan
   dan dikirim pada giliran tugas/mikrotugas yang sama dengan pola observer
   lain di repo (keputusan persisnya di plan resmi).
2. `observe({type, buffered})` dan `observe({entryTypes})` sesuai spek
   Performance Timeline: kombinasi tidak valid (mis. `entryTypes` +
   `buffered`) melempar TypeError; tipe di luar yang didukung melempar
   TypeError, bukan diam-diam diterima.
3. `PerformanceObserver.supportedEntryTypes` **jujur**: hanya
   `["mark", "measure", "navigation"]` — tipe yang benar-benar diproduksi
   engine. Jangan cantumkan `resource`/`paint`/`longtask` sebelum ada
   sumber datanya; situs yang feature-detect akan melewatinya dengan benar.
4. `buffered: true` mengirim entri lama yang cocok (mark/measure yang sudah
   ada + navigation), urut `startTime`.
5. Interface di registry M242: `PerformanceEntry` (illegal constructor),
   `PerformanceMark`, `PerformanceMeasure`, `PerformanceNavigationTiming`
   dengan rantai prototype benar, sehingga `instanceof` dan
   `Object.prototype.toString` sama-sama benar; objek dari `mark()`/
   `measure()`/`getEntries*()` memakai kelas yang sama, bukan objek polos.
6. `PerformanceObserverEntryList` untuk argumen callback:
   `getEntries()`, `getEntriesByType()`, `getEntriesByName()` di atas
   record yang dikirim.
7. Betulkan/catat duration entri navigation: jangan lagi selalu `now`;
   minimal pin perilaku jujurnya di gate (mis. duration berhenti tumbuh
   sesudah load selesai, bila sinyal load tersedia di state).
8. Install lazy; known-fast tidak boleh naik melewati pin.

Di luar scope Tier 1 (sisa jujur, jangan diklaim):

- Entri `resource` (butuh instrumentasi timing di net stack: DNS/connect/
  TTFB per fetch — milestone sendiri), `paint`, `longtask`, LCP, CLS,
  `event` timing.
- `performance.setResourceTimingBufferSize()` dan event
  `resourcetimingbufferfull` (tidak ada buffer resource).
- Worker realm: observer di worker hanya bila pola install-nya gratis
  mengikuti realm lain; kalau tidak, catat sebagai sisa.

## Gate yang diusulkan (pola biasa, dua jalur CDP + BiDi)

- `new PerformanceObserver(cb)`, `observe({type:'mark', buffered:true})`
  menerima mark lama; mark baru sesudah observe terkirim asinkron
  (callback belum jalan di baris berikutnya yang sinkron).
- `observe({entryTypes:['measure']})` hanya menerima measure.
- `supportedEntryTypes` persis tiga tipe di atas; `observe({type:'resource'})`
  melempar TypeError.
- `takeRecords()` menguras antrean tanpa callback; `disconnect()` menghentikan
  pengiriman dan mengosongkan antrean.
- `entry instanceof PerformanceMark`, rantai ke `PerformanceEntry`;
  `performance.mark('x') instanceof PerformanceMark` juga benar.
- Negctl lawan binary M258: konstruktor absen → gate merah.

## Risiko / pertanyaan untuk plan resmi

- Titik pengiriman callback: samakan dengan antrean observer yang ada
  (IO/RO/MO) supaya tidak ada jalur tugas baru yang menyimpang.
- Entri navigation disintesis saat dibaca; untuk `buffered` observer,
  tentukan kapan entri itu dianggap "terjadi" supaya tidak terkirim
  berulang ke observer yang observe belakangan tanpa buffered.
- `detail` mark/measure disimpan lewat refs; pastikan entri yang dikirim
  ke observer membawa detail yang sama, dan `clearMarks` tidak membocorkan
  refs yang masih dipegang antrean observer.
