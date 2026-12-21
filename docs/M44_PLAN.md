# M44 — Load latency: concurrent subresource fetching + early DOMContentLoaded

Status: **DONE — SELESAI & terverifikasi mandiri 2026-11-09.**
Gate 1 release hijau (median 8.534 ms agent / 8.107 + 7.884 ms
parent); debug gagal pada garis < 10 dtk (computed_styles
~11 dtk, di luar scope — tercatat sebagai batasan +
rekomendasi M45). Gate 2 CDP + Playwright hijau.
Baterai + regresi hijau penuh.

## §1. Goal

Halaman berat jadi cepat + DCL resolve lebih awal, tanpa
merombak desain sinkron engine dan tanpa thread untuk
layout/parse. Kriteria: `goto` Wikipedia
(`en.wikipedia.org/wiki/Internet`, dokumen 1,1 MB + 52
subresource) dengan timeout 10 s RESOLVE (hari ini: 18,5 s,
timeout), dan `waitUntil: 'domcontentloaded'` resolve
sesudah dokumen ter-parse — sebelum subresource selesai.

## §2. Audit (diverifikasi parent dari source)

- **`load_subresources` (engine-api lib.rs:2315) adalah
  smoking gun:** tiga loop `for` berurutan — semua
  stylesheet, lalu semua script, lalu gambar via
  `load_images` — masing-masing `fetch_resource_logged`
  satu per satu, dalam document order. Nol paralelisme
  di mana pun.
- **Jalur fetch:** loader `fetch` → `fetch_raw` →
  `fetch_with_cache` → SATU `runtime.block_on(fetch_async)`
  per fetch (net client.rs:512,497). Runtime dibuat SEKALI
  per HyperClient dan dipakai ulang tiap fetch.
- **Pooling — koreksi terhadap inferensi probe M43:**
  `HyperTransport` memegang SATU hyper-util legacy `Client`
  yang dibuat sekali (client.rs:336-352) dan di-clone per
  `send` (client.rs:359 — clone berbagi pool). Legacy
  client mem-pool koneksi idle per host secara default.
  Jadi klaim "TLS baru per fetch" di doc M43 adalah
  inferensi yang TIDAK terbukti dan kemungkinan besar
  SALAH. Biaya dominan adalah **round-trip berurutan**:
  ~52 fetch × ~300 ms ≈ 15 detik + dokumen 1,5 s +
  parse/layout. Phase A wajib membuktikan pembagian ini
  dengan angka sebelum membangun fix.
- `enable_http2()` SUDAH di-set (client.rs:349). Bukan
  bagian dari M44.
- **DCL hari ini:** server.rs:3662-3754 — burst `init` /
  `DOMContentLoaded` / `load` + `loadEventFired` di-emit
  BERSAMAAN sesudah load sinkron selesai. Arm
  `Page.navigate` (server.rs:1848) menunggu reply actor;
  `navigate_on_tab` (actor.rs:1693) mengirim
  `TargetEvent::LoadFired` di 1728 sesudah load. DCL
  tidak pernah bisa sampai lebih awal dalam bentuk ini.
- `fetch_resource_logged` (lib.rs:2263): tiap resource
  yang ter-load dicatat ke NetworkLog tab aktif — urutan
  hari ini = document order (kontrak M39).
- Trait `HttpClient` (client.rs:195): 5 implementor
  (HyperClient, NullClient, CountingClient, StubClient,
  CannedClient); semua `&mut self`. `fetch_async` adalah
  method `ClientState` dengan `&mut self` — akses
  cookies/cache per konteks harus dirancang ulang untuk
  konkurensi (lihat §3).

## §3. Desain

### Phase A — ukur dulu (wajib, sebelum fix)
Apportion 18,5 s dari timestamp event Network di
`~/workspace/m43-logs/diag-wiki.txt`
(`requestWillBeSent` / `loadingFinished` membawa
timestamp per event — verifikasi apakah timestamp itu
menyebar sepanjang load; bila tidak, tambah instrumentasi
timing per-fetch sementara dan catat). Tulis breakdown
(dokumen / subresource total / parse+layout) ke eval
§2 SEBELUM membangun fix. No fix without measured proof.

### Phase B — concurrent fetch (inti M44)
- Method trait BARU `fetch_many` (default: loop sekuensial
  — Null/Counting/Stub/Canned tetap benar tanpa
  perubahan). HyperClient override dengan
  `FuturesUnordered` / `join_all` di DALAM satu `block_on`
  yang sama pada runtime current-thread yang sudah ada:
  konkurensi I/O tanpa thread; boundary sinkron engine
  tidak disentuh.
- Cap: 6 konkuren per host (Chrome) dan/atau cap global —
  builder tentukan dan catat angkanya dengan alasan.
- Berbagi state: cookies/cache per konteks di balik
  critical section sinkron yang SINGKAT (std Mutex yang
  TIDAK PERNAH dipegang melewati `.await`, atau tokio
  Mutex) — builder pilih, catat, dan buktikan tidak ada
  deadlock. **Std Mutex yang dipegang melewati await di
  runtime single-thread = deadlock — ini jebakan
  utamanya.**
- Redirect tetap per-fetch. Caps tetap ditegakkan per
  resource (64/doc, 5 MiB/resource, 32 MiB total).
  Cache lookup dilakukan SEBELUM spawn tiap fetch
  (dedup pre-flight) supaya fetch ganda URL yang sama
  tidak dua-duanya ke network.

### Phase C — rewire `load_subresources`
- Batch 1 = stylesheet + script SECARA BERSAMAAN; lalu
  computed styles; batch 2 = gambar SECARA BERSAMAAN
  (URL background-image butuh styles dulu — urutan fase
  dipertahankan). `load_images` diperlakukan sama.
- Fetch konkuren, hasilnya diterapkan dalam DOCUMENT
  order: `fetched_sheets` / `script_sources` tetap
  terisi berurutan; NetworkLog tetap tercatat dalam
  document order (`join_all` mempertahankan urutan
  input — atau sort ulang berdasarkan index).

### Phase D — early DCL
- Actor meng-emit event DCL SELAMA `navigate_on_tab`,
  sesudah dokumen ter-parse (`load_html` selesai) dan
  SEBELUM `load_subresources`. Bentuknya varian
  `TargetEvent` baru atau setara.
- **Pertanyaan desain yang wajib dijawab builder
  dengan bukti:** apakah server sudah meneruskan event
  actor secara konkuren selagi sebuah command masih
  berjalan? Event Network M39 hari ini sampai SESUDAH
  response navigate — bila tidak ada forwarder konkuren,
  DCL awal akan tertahan di channel sampai navigate
  selesai dan jadi tidak berguna. Bila perlu, tambah
  forwarder konkuren (atau drain mid-navigate) — catat
  sebagai bagian dari Phase D, bukan diam-diam.
- Emit JUGA `Page.domContentEventFired` di titik yang
  sama (Chrome mengirim keduanya; driver menerima
  salah satu). Burst akhir TIDAK BOLEH meng-emit DCL
  lagi: urutan akhir jadi `init` (awal navigasi) →
  `DOMContentLoaded` (awal) → `load` +
  `loadEventFired` (akhir) — urutan Chrome.

### Di luar scope
Perubahan HTTP/2, kecepatan parse/layout (arc M11–M20
DITUTUP), thread untuk layout, perubahan desain sinkron
engine, innerText (M45), localStorage (M46).

## §4. Gates

- **Gate 0 (pengukuran):** eval §2 berisi breakdown
  18,5 s per fase dari timestamp event / instrumentasi.
- **Gate 1 (situs asli):** script BARU
  `playwright-wikipedia.mjs` — goto Wikipedia timeout
  10 s resolve; catat ms; lulus bila < 10.000 ms
  (target informatif: < 5.000 ms — laporkan angka
  sebenarnya, jangan jadikan 5 s sebagai pass/fail).
  Plus jalankan ulang `playwright-probe.mjs` (ketiga
  situs; Wikipedia wajib resolve sekarang).
- **Gate 2 (early DCL, fixture lokal):** script BARU
  `cdp-early-dcl.mjs` — fixture HTTP lokal dengan
  stylesheet yang sleep ~3 detik; kirim `Page.navigate`
  via raw CDP dan kumpulkan event dengan timestamp:
  `lifecycleEvent DOMContentLoaded` wajib tiba ≥ 1 detik
  SEBELUM response navigate. Plus gate Playwright:
  `goto(domcontentloaded)` pada fixture lambat resolve
  jauh sebelum `loadEventFired`.
- **Gate 3 (baterai + regresi):** default ≥ 845,
  real-text ≥ 865, no-default ≥ 845, paint 40, bidi 36,
  devtools ≥ 106 (+ test baru), stub 9, hash M11,
  fuzz 2000/2000. Semua 8 Gate 1 + 17 Gate 2 hijau.
  `cdp-network.mjs` tetap hijau (urutan event Network
  terjaga = document order).
- **Test baru:** unit `fetch_many` (konkuren + cap +
  isolasi per konteks + error per resource), integrasi
  early DCL, kedua gate script di atas. Karena varians
  VM ~1,5×, waktu gate Wikipedia dilaporkan sebagai
  median 3 run.

## §5. Risiko / catatan
- Deadlock Mutex (lihat §3 Phase B).
- `HttpClient` dipakai 5 implementor + 4 call site —
  perubahan trait harus lewat default method, bukan
  memecah semua implementor.
- Task di runtime current-thread tidak boleh memblokir
  thread (tidak ada std sleep / I/O blokir di dalam
  future fetch — `transport.send` sudah async).
- Urutan `fetched_sheets` memengaruhi cascade — jangan
  sampai hasil konkuren mengubah urutan insert.
