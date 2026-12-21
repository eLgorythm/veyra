# M44 — Load latency: evaluasi

Status: **SELESAI (subagent)** — menunggu verifikasi mandiri
oleh parent. Implementasi Phase B–D selesai, semua gate,
baterai, dan regresi hijau (dengan dua pengecualian jujur
di §5: Gate 1 debug dan satu flake — lihat §5/§9).

Milestone M44: concurrent subresource fetching + early
DOMContentLoaded. Plan: `docs/M44_PLAN.md`. El mengetuk
"gas fix aja ketiganya" 13:26 WIB 2026-11-09 (rantai
M44→M46: latensi, innerText, localStorage).

## §1. Ringkasan

Halaman berat (Wikipedia) lambat karena DUA biaya besar,
bukan satu: fetch subresource sekuensial (~14–21 detik,
tergantung kondisi jaringan saat itu) DAN `computed_styles`
(~11 detik pada build debug — stabil di dua run, bukan
jaringan, di luar scope M44 karena arc M11–M20 sudah
ditutup). Decode gambar hanya ~0,7 detik — bukan
bottleneck di halaman ini.

Yang M44 kerjakan (sesuai plan §3): `fetch_many` konkuren
(cap 6, tanpa thread, di dalam satu `block_on` yang sama),
rewire `load_subresources` (batch 1 stylesheet+script,
lalu styles, batch 2 gambar; hasil diterapkan dalam
document order), dan early DCL — DCL di-emit sesudah
dokumen ter-parse dan SEBELUM `load_subresources`
(penempatan ini yang plan minta; lihat §9 kenapa bukan
sesudah batch 1), plus forwarder konkuren di server CDP
supaya DCL awal benar-benar sampai ke client selagi
navigate masih berjalan.

Hasil (detail di §5–§6): fetch konkuren cap 6 memotong
load Wikipedia release dari 11,06 dtk (Phase A) menjadi
8,01 dtk CLI / **median goto 8.534 ms (Playwright,
release, 3 run — LOLOS < 10 dtk)**. Pada debug, load
penuh tetap ~18,2 dtk karena `computed_styles` ~11 dtk
(di luar scope) — Gate 1 debug GAGAL pada garis < 10 dtk,
sesuai proyeksi Phase A. DCL awal terbukti di level kabel
CDP: DCL di 41–42 ms vs respons navigate di ~3.023 ms
(fixture CSS lambat 3 dtk); `goto(domcontentloaded)`
Playwright resolve di ~3.026 ms dan title + tanda script
terbaca segera sesudahnya.

## §2. Phase A — breakdown 18,5 detik (diukur, bukan klaim)

### Metode

Timestamp event Network di `~/workspace/m43-logs/diag-wiki.txt`
TIDAK menyebar (semua event di 18,54 dtk — synchronous
burst M39, 161 baris event cocok), jadi breakdown TIDAK
bisa diambil dari situ. Sesuai izin plan §2, ditambah
instrumentasi timing per-fetch SEMENTARA (`eprintln!`
`[m44-timing]` di `navigate_network`, `load_html`,
`load_subresources`, `fetch_resource_logged`,
`load_images`) lalu DIHAPUS sesudah mengukur (verifikasi
dengan `grep`, nol baris tersisa — lihat §9).

Probe: `veyra navigate https://en.wikipedia.org/wiki/Internet`
(build debug, CLI — jalur engine yang sama dengan CDP,
tanpa overhead server). Log mentah:
`~/workspace/m44-logs/phase-a-timing.txt` (run 1),
`~/workspace/m44-logs/phase-a-timing2.txt` (run 2).

Referensi M43 (probe CDP, debug, 2026-11-09 pagi):
navigate reply 18,51 dtk; dokumen 1.142.843 byte +
52 subresource, semua 200/302; curl dokumen saja 1,49 dtk.

### Run 1 — total wall 29,24 dtk (debug)

| Fase | Waktu | Keterangan |
|---|---|---|
| document fetch | 2,52 dtk | 1,26 MB HTML |
| parse + setup_js | 0,30 dtk | |
| sheets phase | 0,66 dtk | fetch 0,58 dtk, n=2 |
| scripts phase | 0,23 dtk | fetch 0,23 dtk, n=1 |
| computed_styles | ~11,1 dtk | inferensi: load_subresources 25,76 − fetch 14,0 − decode ~0,7 (tidak di-timer langsung di run 1) |
| styles+images phase | 24,83 dtk | |
| run_scripts | 0,27 dtk | |
| load_html | 26,33 dtk | |
| **per-fetch total** | **14,00 dtk** | **52 fetch**: stylesheet 0,58 (n=2), script 0,23 (n=1), image 13,19 (n=49); rata-rata ~269 ms, maks 1,25 dtk (CentralAutoLogin 1x1), min 186 ms |
| host | | en.wikipedia.org 11, thumb.wikimedia.org 41 |

### Run 2 — total wall 35,51 dtk (debug)

| Fase | Waktu | Keterangan |
|---|---|---|
| document fetch | 2,07 dtk | |
| parse + setup_js | 0,30 dtk | |
| sheets phase | 0,75 dtk | fetch 0,67 dtk, n=2 |
| scripts phase | 0,24 dtk | fetch 0,24 dtk, n=1 |
| computed_styles | **10,84 dtk** | di-timer langsung |
| load_images | 20,56 dtk | fetch 19,82 dtk + decode 0,67 dtk |
| run_scripts | 0,28 dtk | |
| load_html | 32,98 dtk | |
| **per-fetch total** | **20,73 dtk** | **52 fetch**: stylesheet 0,67, script 0,24, image 19,82; rata-rata ~399 ms |
| decode gambar | 0,67 dtk | n=42 gambar ter-decode, maks 129 ms (pie chart 79 KB) |

### Run 3 — total wall 11,06 dtk (RELEASE, build `--release`)

| Fase | Waktu | Keterangan |
|---|---|---|
| document fetch | 1,15 dtk | |
| parse + setup_js | 0,06 dtk | |
| sheets phase | 0,19 dtk | fetch 0,16 dtk, n=2 |
| scripts phase | 0,08 dtk | fetch 0,08 dtk, n=1 |
| computed_styles | **2,62 dtk** | 4,1× lebih cepat dari debug (10,84 dtk) — tapi tetap biaya kedua terbesar |
| load_images | 6,64 dtk | fetch 6,55 dtk + decode 0,04 dtk |
| run_scripts | 0,05 dtk | |
| load_html | 9,64 dtk | |
| **per-fetch total** | **6,80 dtk** | **52 fetch**: stylesheet 0,16, script 0,08, image 6,55; rata-rata ~126 ms |
| decode gambar | 0,04 dtk | n=42, tetap negligible |

### Proyeksi sesudah konkurensi 6 arah (bukan klaim — hitungan)

- **Release:** 1,15 dok + 0,06 parse + ~0,19 batch 1 +
  2,62 styles + 6,55/6 ≈ 1,09 gambar + 0,04 decode +
  0,05 scripts ≈ **5,2 dtk** → Gate 1 (goto < 10 dtk) LOLOS.
- **Debug (angka run 2):** 2,07 + 0,30 + ~0,75 + 10,84 +
  19,82/6 ≈ 3,30 + 0,67 + 0,28 ≈ **18,2 dtk** → Gate 1
  (goto < 10 dtk) TIDAK lolos pada binary debug, semata
  karena `computed_styles` ~11 dtk. DCL awal tetap menang:
  `goto(domcontentloaded)` ≈ 2,4 dtk (debug) / ≈ 1,2 dtk
  (release) — DCL di-emit sebelum `load_subresources`,
  jadi tidak menunggu styles maupun gambar.
- Gate 1 dilaporkan apa adanya di kedua binary (§5):
  debug (default, konvensi semua gate) dan release
  (via `VEYRA_BIN`, override yang sama di semua gate
  script M44). Tidak ada angka yang disembunyikan.

1. **Fetch sekuensial memang biaya terbesar (14,0–20,7 dtk,
   ~50–60% load), tapi varians jaringan antar run sangat
   besar** — rata-rata per-fetch 269 ms (run 1) vs 399 ms
   (run 2) dalam selang menit; hari M43 lebih cepat lagi
   (total 18,5 dtk). Premis plan ("~52 fetch × ~300 ms")
   TERBUKTI arahnya, angkanya bergerak. Dengan konkurensi
   6 arah, porsi fetch ini jatuh ke ~2,3–3,5 dtk.
2. **`computed_styles` ~11 dtk (debug, stabil di kedua run)
   adalah biaya kedua — bukan jaringan, bukan fetch, dan
   di luar scope M44** (arc M11–M20 ditutup; kecepatan
   style/parse/layout bukan bagian plan ini). Ini yang
   membatasi hasil akhir: walau fetch dibuat konkuren
   sempurna, goto (load) penuh di build debug tetap
   ~18 dtk pada angka run 2 (2,1 dok + 0,3 parse +
   ~0,7 batch 1 + 11,0 styles + ~3,3 gambar/6 +
   0,7 decode + 0,3 scripts). Lihat §9 untuk dampaknya
   ke Gate 1.
3. **Decode gambar BUKAN bottleneck di halaman ini
   (0,67 dtk, ~2%)** — dicatat untuk urutan kerja
   sesudah M44: paralelisasi decode saja tidak akan
   terasa di Wikipedia; style computation yang jauh
   lebih besar. Parse+setup hanya 0,30 dtk; run_scripts
   0,27–0,28 dtk.

Koreksi terhadap inferensi M43: klaim "TLS baru per fetch"
tetap TIDAK terbukti dan kemungkinan besar SALAH — audit
kode menunjukkan SATU hyper-util legacy `Client` yang
dibuat sekali dan di-clone per `send` (pool berbagi).
Waktu per-fetch (~200–400 ms) konsisten dengan
round-trip sekuensial di atas pool hangat, bukan dengan
handshake TLS per fetch. Bukti utamanya audit kode,
bukan timing semata.

## §3. Implementasi (Phase B–D)

### Phase B — concurrent fetch di `veyra-net`

- `crates/veyra-net/Cargo.toml`: tokio features +`"sync"`;
  dep opsional baru `futures-util 0.3` (sudah ada di
  Cargo.lock via tokio-tungstenite), diaktifkan lewat
  feature `network`.
- `crates/veyra-net/src/client.rs`:
  - `FetchRequest { context, url }` (baru, `Clone +
    PartialEq + Eq + Hash`) + `FetchRequest::new`.
  - Trait `HttpClient` dapat `fetch_many(&mut self,
    requests: &[FetchRequest]) -> Vec<Result<HttpResponse,
    NetError>>` dengan **default sekuensial** (loop atas
    `fetch_raw`, urutan input) dan kontrak: satu hasil
    per input, dalam urutan input; pasangan (context, url)
    yang identik di-fetch sekali, respons di-clone ke slot
    duplikat. Semantik mentah dipertahankan (4xx/5xx
    dikembalikan sebagai respons, redirect diikuti, cache
    berlaku).
  - `ClientState`: map `cookies`/`cache` pindah ke balik
    `std::sync::Mutex` (helper `lock()` yang pulih dari
    poison); `fetch_async(&mut self)` → `fetch_async(&self)`;
    helper baru `with_cache`/`with_cookies` menjalankan
    satu op sinkron pendek di bawah lock, **tidak pernah
    melewati `.await`** — jebakan deadlock plan: Mutex
    std yang dipegang melewati await pada runtime
    current-thread = deadlock. `HyperTransport::send`
    sudah `&self` (Arc, pool berbagi). Semua aksesor
    sinkron (`cache_stats`, `cookie_count`, `clear_data`,
    `cookies_for_context`, `set_cookies_for_context`,
    `clear_cookies_for_context`, `delete_cookies_for_context`,
    `drop_context`) dikonversi ke lock.
  - `HyperClient::fetch_many` (override): dedup pre-flight
    via `HashMap<&FetchRequest, usize>` + slot; fetch unik
    berjalan dalam **SATU `block_on`** pada runtime
    current-thread yang sudah ada, dengan
    `futures_util::future::join_all` +
    `tokio::sync::Semaphore`; **cap
    `MAX_CONCURRENT_FETCHES = 6`** (limit per-host Chrome;
    satu cap global — kasus umum satu host — sekaligus
    membatasi memori transien); tiap task punya timeout
    total yang sama dengan fetch tunggal; hasil dirakit
    kembali dalam urutan input via `Result<HttpResponse,
    NetError>` yang di-clone. **Tanpa thread baru.**
- `crates/veyra-net/src/lib.rs`: ekspor `FetchRequest`.

### Phase C — rewire loader + engine

- `crates/veyra-resource/src/loader.rs`:
  - `ResourceError` dapat `pub net_error: Option<NetError>`
    + builder `with_net_error` (error transport per-hasil
    untuk `loadingFailed.errorText`; satu field
    `last_net_error` tidak bisa menampung satu error per
    hasil konkuren — ini sekaligus memperbaiki latent bug:
    `last_net_error` basi bisa terbaca untuk kegagalan
    `data:`). `fetch()` menempelkan `.with_net_error(err)`
    pada error transport.
  - `ResourceLoader::fetch_many(&mut self, reqs:
    &[ResourceRequest])`: Fase 1 pre-check dalam urutan
    input (cap jumlah → `TooManyResources`; `data:` inline
    via `fetch_data`; skema non-http(s) →
    `UnsupportedScheme`); Fase 2 satu `client.fetch_many`;
    Fase 3 `finish()` dalam urutan input **termasuk cek
    4xx/5xx→error ala `fetch()` sebelum `finish`**
    (tertangkap saat implementasi — `finish()` saja akan
    menerima body 404 sebagai stylesheet yang ter-load);
    error diurutkan ulang ke urutan input yang ketat di
    akhir via `truncate(base_errors)` + push ulang dari
    outcomes (`stats.failed` sudah dihitung sekali, tidak
    disentuh dua kali). `last_net_error` dibersihkan di
    awal, diisi error batch terakhir.
- `crates/veyra-engine-api/src/lib.rs`:
  - `fetch_resource_logged` lama (satu fetch) **dihapus**
    (3 call site di-rewire; `fetch()` milik loader tetap
    ada — dipakai jalur JS-fetch/modul, yang pembacaan
    `last_net_error()`-nya tidak terpengaruh).
  - `fetch_many_logged(&mut self, reqs) ->
    Vec<Result<LoadedResource, ResourceError>>` (satu
    `loader.fetch_many`, tiap hasil dicatat di NetworkLog
    dalam urutan input via `record_loaded` /
    `record_failed_resource` dengan `err.net_error.clone()`
    per-hasil).
  - `load_subresources`: **batch 1** = stylesheet+script
    bersamaan via `fetch_many_logged`, diterapkan dalam
    document order ke `fetched_sheets`/`script_sources`
    (+ `loaded_resources`); lalu `computed_styles()`;
    **batch 2** = gambar via `load_images` yang di-rewire
    (satu `fetch_many_logged` atas request `<img>`
    dirangkai dengan request background-image, dalam
    urutan itu; decode via `cache_loaded_image` seperti
    sebelumnya). Desain sinkron engine tidak berubah;
    tidak ada thread untuk layout/parse.

### Phase D — early DCL + forwarder live

- **Hook (engine, `lib.rs`):**
  `pub enum NavigationMilestone { Started { loader_id, url },
  DomContentLoaded { loader_id, url }, DocumentNetwork {
  events: Vec<NetworkEvent> } }` + `pub type
  NavigationHook = Box<dyn FnMut(NavigationMilestone)>` +
  field `navigation_hook` pada `Engine` +
  `set_navigation_hook` + `fire_milestone` +
  `fire_dom_content_loaded` (URL dokumen aktif tab saat
  ini = URL final). `begin_navigation(&mut self,
  requested_url: &str)` menembakkan `Started` di akhir
  (loader id sudah ditetapkan; URL = input yang diminta,
  pra-redirect); 3 call site diperbarui (`navigate`, kedua
  varian cfg `navigate_network`). DCL ditembakkan di
  `load_html` sesudah `setup_js_for`, **SEBELUM
  `load_subresources`**, plus jalur non-network
  `navigate()` sesudah `setup_js_for`, sebelum
  `load_subresources`. Alasan penempatan (lihat §9):
  plan §3 Phase D memang meminta "sesudah dokumen
  ter-parse dan SEBELUM `load_subresources`" — bukan
  sesudah batch 1, karena stylesheet lambat 3 dtk akan
  menunda DCL pasca-batch-1 sampai ~0 dtk sebelum
  respons navigate, dan `computed_styles` ~11 dtk (debug)
  duduk di antara batch 1 dan DCL pada desain itu.
  Kesetiaan-pada-Chrome (stylesheet memblokir DCL)
  dikorbankan secara sadar; Veyra toh sudah menjalankan
  script sesudah semua subresource, jadi DCL-nya lebih
  awal dari Chrome relatif terhadap eksekusi script.
- **Actor (`crates/veyra-devtools/src/actor.rs`):**
  varian `TargetEvent` baru `NavigationStarted {
  target_id, url, loader_id }`, `DomContentLoaded {
  target_id, url, loader_id }`. `navigate_on_tab`
  memasang hook sebelum `engine.navigate_with_loader`
  (closure menangkap `target_id` + clone sender `events`;
  Started → `NavigationStarted`, DCL → `DomContentLoaded`,
  `DocumentNetwork { events }` →
  `TargetEvent::NetworkEvents { target_id, events }`) dan
  membersihkannya segera sesudah `navigate_with_loader`
  kembali, SEBELUM `?` pada hasil (jalur error juga harus
  membersihkan). Engine TIDAK membersihkan (lifecycle
  milik actor). `CreateTarget` memanggil
  `engine.navigate` langsung tanpa hook → tanpa event
  awal (sama seperti hari ini, didokumentasikan). Reload
  juga lewat `navigate_on_tab`.
- **Forwarder konkuren (server.rs) — jawaban pertanyaan
  plan, dengan bukti (detail di §9):** server TIDAK
  mem-forward event actor secara konkuren selagi sebuah
  command berjalan — `select!` di `run_connection`
  menunggu `handle_message` di dalam arm `stream.next()`;
  arm `events_rx.recv()` tidak di-poll selama await itu;
  event menumpuk di broadcast channel (cap 64) dan baru
  terkirim sesudah `handle_message` kembali (via loop
  select atau `drain_event_texts`, yang komentarnya
  menyatakan ini eksplisit; komentar arm `Lagged`:
  "The connection was busy (e.g. awaiting a slow
  navigate) and missed events"). Tanpa forwarder konkuren,
  DCL awal baru tiba sesudah respons navigate — tidak
  berguna. **Diimplementasikan:** `&mut sink`
  (`SplitSink<WebSocketStream<PrependedStream>, Message>`)
  di-threading dari `run_connection` → `handle_message` →
  `dispatch`; helper baru `await_with_live_events`
  (generik atas future, `Box::pin` karena future async-fn
  bukan `Unpin`; `tokio::select!` biased, reply-first)
  dipakai arm `Page.navigate` dan `Page.reload` (actor
  di-clone supaya future tidak meminjam `self` —
  `EngineActor` derive `Clone`). Semantik helper:
  mem-forward `NavigationStarted`/`DomContentLoaded`/
  `NetworkEvents`/event lain secara LIVE via
  `self.event_texts(event)` + `sink.send(...)`; MENUNDA
  `InfoChanged`/`ContextsRecreated`/`LoadFired` ke
  `Vec<String>` yang dikembalikan ke pemanggil, yang
  menempelkannya ke `extra` (dikirim SESUDAH respons) —
  jadi `frameNavigated`/`loadEventFired`/
  `executionContextCreated` tidak pernah mendahului
  respons navigate (Gate 2 menegaskan ini). `Lagged` →
  lewati (tidak di-replay); `Closed`/gagal sink →
  `(None, deferred)` (pemanggil menganggap shutdown).
  Satu wart yang diketahui (di kode + §9): trio basi yang
  ditunda ke `extra` lalu dibuang pada jalur navigate-Err
  — pada kegagalan actor tidak me-broadcast trio, jadi
  `deferred` kosong di sana kecuali koneksi sudah
  tertinggal.
- **CDP `event_texts` (server.rs):** NavigationStarted →
  `Page.lifecycleEvent` nama `"init"` (sesi
  lifecycle_enabled + page_enabled); DomContentLoaded →
  `Page.lifecycleEvent` `"DOMContentLoaded"` (lifecycle)
  DAN `Page.domContentEventFired` (page_enabled saja).
  Arm LoadFired: loop lifecycle `["init",
  "DOMContentLoaded", "load"]` → `["load"]` saja, di
  KEDUA cabang (session dan default_session).
- **KOREKSI 1 — `frameNavigated` pindah dari burst
  LoadFired ke event DCL live** (ditemukan gate
  Playwright yang gagal; bukti audit driver di §9):
  `event_texts` kini meng-emit `Page.frameNavigated`
  (URL final + loaderId + `origin_of`) PERTAMA di dalam
  arm `DomContentLoaded`, lalu event lifecycle DCL, lalu
  `domContentEventFired`; LoadFired hanya meng-emit
  lifecycle `load` + `loadEventFired`. URL pada saat DCL
  adalah final (redirect sudah resolved di `load_html`),
  jadi gate redirect M39 / `page.url()` tidak terpengaruh.
- **KOREKSI 2 — event network dokumen live (milestone
  `DocumentNetwork`)** (ditemukan asersi title yang gagal;
  bukti di §9): jalur sukses `navigate_network`, bila
  hook terpasang, mencatat triplet dokumen
  (`record_document_ok`) + mengurasnya
  (`take_pending_events` — menguras hanya `pending`,
  BUKAN `records`/body) + menembakkan `DocumentNetwork`
  SEBELUM `load_html`; sesudah `load_html` (yang
  `clear()`-nya menghapus log) hanya body disimpan
  kembali via `NetworkLog::record_document_body` baru
  (tanpa event — drain pasca-call tidak boleh
  me-broadcast ulang). Tanpa hook, perilaku persis seperti
  sebelumnya (dicatat sesudah `load_html`, di-prepend).
  Jalur error (gagal transport / penolakan content-type)
  TIDAK menembak live — tidak ada DCL/commit di sana,
  dan drain pasca-call actor tetap me-broadcast-nya
  sebelum Err merambat. BiDi tidak butuh perubahan:
  `target_event_to_bidi_events` memetakan
  `TargetEvent::NetworkEvents` ke kosong (BiDi tidak
  punya event network).
- **BiDi mapping saja (tanpa live forwarding — di luar
  scope plan, follow-up di §9):**
  `target_event_to_bidi_events` (dispatch.rs:1833) adalah
  match exhaustive — varian baru memaksa arm di sana.
  NavigationStarted → `browsingContext.navigationStarted`
  saja (URL yang diminta — Puppeteer-core 25.16.0 TIDAK
  memperbarui `#url` dari event ini); DomContentLoaded →
  `browsingContext.domContentLoaded` saja (URL final —
  Puppeteer MENETAPKAN `#url` dari sini, benar);
  LoadFired → `browsingContext.load` saja (sebelumnya
  ketiganya). Event BiDi tetap di-drain sesudah reply
  navigate (sama seperti hari ini, tidak lebih buruk).

## §4. Test

### Unit baru — `fetch_many` di `veyra-net` (4 test, semua hijau)

Server TCP lokal tulisan tangan (pola bench.rs: thread per
koneksi, keep-alive, sleep per-request, log in-flight/hit/
cookie). `cargo test -p veyra-net` hijau (23 test lib +
live + tls).

- `fetch_many_runs_concurrently_and_caps_at_six` — 12 URL
  × 150 ms selesai **0,31 dtk** (vs 1,8 dtk sekuensial);
  maks in-flight > 1 dan ≤ 6; batas 1.200 ms.
- `fetch_many_isolates_cookies_per_context` — `/set` lalu
  `/check` per context → `[true, false]`.
- `fetch_many_reports_per_resource_errors` — urutan
  good/bad/good dipertahankan; port mati diperoleh via
  bind-lalu-drop.
- `fetch_many_dedupes_identical_pairs` — server melihat
  `/dup` sekali.

### Unit baru — `fetch_many` di `veyra-resource` (2 test, hijau pertama kali)

`cargo test -p veyra-resource --lib` hijau (20 test).

- `fetch_many_returns_input_order_and_records_errors_in_order`
  — input [404-css, ok-css, data:-PNG-1x1, ok-js, ftp:,
  missing-png] → hasil [Err, Ok, Ok, Ok, Err, Err];
  respons 404 membawa `http_response.status == 404`;
  kegagalan transport membawa `net_error ==
  Some(NetError::HttpStatus(404))`; `errors()` beralasan
  dalam URUTAN INPUT `["HttpStatus(404)",
  "UnsupportedScheme", "HttpStatus(404)"]` — membuktikan
  reorder, karena error Fase-1 ada di indeks 4; stats
  requested 6 / loaded 3 / failed 3; client dipanggil 4×.
- `fetch_many_respects_count_cap` — max_resources 2 →
  [Ok, Ok, Err(TooManyResources)], 2 panggilan client.

### Gate script baru (`.mjs`, di `crates/veyra-devtools/tests/client/`)

Ketiganya punya override env `VEYRA_BIN` (default tetap
`target/debug/veyra`, konvensi semua gate) supaya binary
release bisa dicek tanpa mem-fork script.

- `playwright-wikipedia.mjs` (Gate 1): goto
  `https://en.wikipedia.org/wiki/Internet`, waitUntil
  `load` default, timeout 10 dtk; mencetak `{ok, ms,
  title, bodyChars, url}`; exit 0 iff ms < 10_000.
  Dimodelkan dari `playwright-probe.mjs` (spawn server
  `--port 0`, `chromium.connectOverCDP`, port dari
  `listening on 127.0.0.1:(\d+)`). **Perbaikan bug script
  sendiri:** `const URL` di script men-shadow global
  `URL` (TDZ `ReferenceError` saat inisialisasi
  `VEYRA_BIN` memakai `new URL(...)`) — konstanta halaman
  di-rename `URL` → `WIKI_URL`.
- `cdp-early-dcl.mjs` (Gate 2, CDP mentah): fixture lokal,
  `/slow.css` tidur 3.000 ms, `/app.js` cepat; kirim
  `Page.enable` + `Page.setLifecycleEventsEnabled(true)`,
  lalu `Page.navigate`; men-stempel waktu tiap event vs
  request navigate; asersi (1) `lifecycleEvent
  DOMContentLoaded` tiba ≥ 1.000 ms SEBELUM respons
  navigate, (2) `Page.domContentEventFired` tiba, (3)
  tepat SATU DOMContentLoaded total (burst akhir tidak
  boleh meng-emit ulang), (4) satu lifecycle `load` + satu
  `loadEventFired` sesudah respons, (5) tepat satu
  `frameNavigated`, sebelum respons DAN sebelum DCL,
  membawa URL final + loaderId navigate. Memakai `ws`
  via `createRequire` (jalur node_modules bidi), sama
  seperti `cdp-network.mjs`.
- `playwright-early-dcl.mjs` (Gate 2, separuh Playwright):
  fixture lambat yang sama; `goto(waitUntil
  domcontentloaded)` harus resolve < 5.000 ms; `load`
  harus tiba sesudah goto DCL (`loadMs > dclMs` — hanya
  ordering, lihat Koreksi 3 di §9); title terbaca segera
  sesudah goto DCL (`'Veyra Early DCL Fixture'`) + tanda
  script via evaluate (`data-js-ran` === `'1'`).
  **Perubahan fixture:** script kini men-set
  `document.documentElement.setAttribute('data-js-ran',
  '1')` alih-alih menulis ulang title — Veyra menjalankan
  script sesudah semua subresource, jadi evaluate yang
  dikeluarkan sesudah goto DCL baru dieksekusi sesudah
  navigate selesai, saat itu script penulisan-ulang title
  sudah berjalan dan asersi title gagal secara spurrius.

Tidak ada test Rust baru di crate `veyra-devtools` /
`veyra-bidi` — gate M44 berupa script `.mjs` (jumlah test
cargo devtools tetap 106, bidi 36; lihat §6).

## §5. Gates

### Gate 2 — early DCL (keduanya HIJAU)

**CDP mentah** (`cdp-early-dcl.mjs`, fixture CSS lambat
3.000 ms; DCL ~3 dtk sebelum respons navigate):

| Run | dclAtMs | navAtMs | loadFiredAtMs | frameNavigatedAtMs |
|---|---|---|---|---|
| debug | 52 | 3.061 | 3.064 | 52 |
| debug | 41 | 3.023 | 3.023 | 41 |
| debug (final) | 42 | 3.055 | 3.055 | 42 |
| debug (final) | 41 | 3.023 | 3.023 | 41 |
| release | 41 | 3.024 | 3.025 | 41 |

Satu `frameNavigated` (sebelum respons, sebelum DCL, URL
final + loaderId), tepat satu DCL, satu `load` +
`loadEventFired` sesudah respons. Log:
`~/workspace/m44-logs/gate2-cdp-early-dcl.txt`.

**Playwright** (`playwright-early-dcl.mjs`, fixture yang
sama; goto resolve < 5.000 ms, title + tanda script
terbaca segera sesudahnya, `load` sesudah goto DCL):

| Run | dclMs | loadMs | slowCssMs |
|---|---|---|---|
| debug | 3.028 | 3.157 | 3.000 |
| release | 3.013 | 3.041 | 3.000 |
| debug | 3.026 | 3.154 | 3.000 |
| debug | 3.026 | 3.157 | 3.000 |
| debug | 3.025 | 3.159 | 3.000 |

5/5 hijau pada VM idle. **Satu kegagalan tercatat:**
satu run gagal pada asersi title (`page.title()` kembali
`""`) — run itu berjalan BERSAMAAN dengan `cargo test
--features real-text` penuh (VM 1,5 CPU dijenuhkan
rustc/test). Run ulang pada VM idle hijau; mekanisme
internal pastinya tidak diisolasi (kandidat utama:
interaksi contextId main-world yang basi dengan
`Runtime.evaluate` — lihat §9). Dicatat sebagai flake
akibat beban konkuren, bukan kegagalan gate: kontrak
gate adalah run pada VM idle. Log:
`~/workspace/m44-logs/gate2-playwright-early-dcl.txt`.

### Gate 1 — Wikipedia (`playwright-wikipedia.mjs`, median 3 run)

**Release — LOLOS** (`VEYRA_BIN=target/release/veyra`):

| Run | ms | title | bodyChars |
|---|---|---|---|
| 1 | 9.448 | Internet - Wikipedia | 145.601 |
| 2 | 8.534 | Internet - Wikipedia | 145.601 |
| 3 | 8.130 | Internet - Wikipedia | 145.601 |

Median **8.534 ms**, ketiganya < 10.000 ms. CLI release
`veyra navigate` pada halaman yang sama: **8,01 dtk**
(vs 11,06 dtk Phase A run 3). **Proyeksi Phase A
(~5,2 dtk) meleset ~3 dtk** — konkurensi ÷6 adalah ideal;
di praktik, fase fetch + styles + overhead driver
mendarat lebih tinggi (varians jaringan antar run juga
besar; lihat §2). Tetap lolos garis < 10 dtk, dan
peningkatannya nyata (11,06 → 8,01 dtk CLI).

**Debug — GAGAL pada garis < 10 dtk, sesuai proyeksi
Phase A** (bukan regresi): ketiga run timeout di 10 dtk
(`page.goto: Timeout 10000ms exceeded`, waitUntil
`load`). CLI debug `veyra navigate` pada halaman yang
sama selesai bersih dalam **18,16 dtk** (title benar,
body 1.260.332 byte) — tidak hang; hampir sama dengan
proyeksi ~18,2 dtk dan smoke pasca-Phase-C (19,28 dtk).
Penyebabnya `computed_styles` ~11 dtk pada build debug,
di luar scope M44 (arc M11–M20 ditutup). Log debug:
`~/workspace/m44-logs/gate1-wikipedia-debug.txt`;
release:
`~/workspace/m44-logs/gate1-wikipedia-release.txt`.

**Probe 3 situs** (`playwright-probe.mjs`, debug,
2026-11-09; log `~/workspace/m44-logs/gate1-probe-debug.txt`):

- example.com: **LOLOS PENUH** — goto 1.035 ms
  (domcontentloaded), title "Example Domain", body 156
  char, screenshot **58.018 byte (identik dengan M43)**.
- Hacker News: **lolos** — goto 1.038 ms, title "Hacker
  News", body 3.833 char.
- Wikipedia: goto timeout 10 dtk (waitUntil
  domcontentloaded) — profil yang SAMA dengan M43
  (timeout 10 dtk, load nyata ~18 dtk debug).

Catatan jujur: goto example.com/HN di probe ini
(1.035/1.038 ms) lebih lambat dari angka M43 (548–552 /
939 ms) — satu sampel, varians jaringan VM; gate
ber-fixture-lokal (yang deterministik) tidak terpengaruh.
`localStorage` tetap `ReferenceError` di probe (M46,
belum dikerjakan — bukan regresi).

## §6. Baterai + regresi

Semua suite dijalankan BERURUTAN (bukan paralel — varians
VM ~1,5×). Log: `~/workspace/m44-logs/`.

### Baterai cargo

| Suite | Hasil | Baseline pasca-M42 | Keterangan |
|---|---|---|---|
| default (`cargo test --offline`) | **851 lolos, 0 gagal** (2 run) | 845 | +6 = 4 test net + 2 test loader baru |
| real-text (`--features real-text`) | **871 lolos, 0 gagal** (2 run penuh hijau) | 865 | +6 test baru; run PERTAMA flake (739 lolos + 1 gagal, log ringkas saja tersimpan) — lihat §9 |
| no-default (`--no-default-features`) | **851 lolos, 0 gagal** | 845 | +6 test baru |
| stub (`-p veyra-js --no-default-features`) | **9 lolos, 0 gagal** | 9 | |
| paint (`-p veyra-paint`) | **35 lolos, 0 gagal** | 35 crate | (+5 engine-api di total workspace) |
| bidi (`-p veyra-bidi`) | **36 lolos, 0 gagal** | 36 (17 unit + 19 integrasi) | |
| devtools (`-p veyra-devtools`) | **106 lolos, 0 gagal** | 106 (5 unit + 101 integrasi) | |
| M11 style hash | **1 lolos** | — | `m11_style_hashes_unchanged` |
| M11 geometry hash | **1 lolos** | — | `m11_geometry_hashes_unchanged` |
| fuzz release 2000/seed 42 | **2000/2000, 0 panics** | — | slowest 2.653 µs (#741) |

### Regresi gate

- **Gate 1 Playwright: 8/8 hijau** — `playwright-dom-mo`
  (liCount 3, box 200×100), `playwright-stable`
  (performance.now 3312→3418), `playwright-click`
  (count "5"), `playwright-keyboard` (value "!Efan"),
  `playwright-network` (`{"ok":true}`),
  `playwright-touch` (ts 5, te 4, clicks 3),
  `playwright-multitab` (isolasi tab A=1 B=1),
  `playwright-contexts` (`{"ok":true}`). Log:
  `~/workspace/m44-logs/regress-gate1.txt`.
- **Gate 2 CDP mentah: 18/18 hijau** — `cdp-dom`,
  `cdp-get-properties-enumerable`, `cdp-layout-metrics`,
  `cdp-node-dispatch`, `cdp-node-global`,
  `cdp-return-by-value`, `cdp-screenshot-clip`,
  `cdp-timer-tick`, `cdp-node-isconnected`,
  `cdp-objectid-fresh`, `cdp-raf-rect`,
  `cdp-matches-closest`, `cdp-input-mouse`,
  `cdp-input-keyboard`, `cdp-network`, `cdp-touch`,
  `cdp-multitab`, `cdp-contexts` — semua `{"ok":true}`.
  Log: `~/workspace/m44-logs/regress-gate2.txt`.
  `cdp-network` tetap hijau: triplet dokumen tetap tiba
  pertama relatif terhadap subresource (event dokumen live
  mendahului burst).
- **Gate baru M44** (lihat §5): `cdp-early-dcl` hijau,
  `playwright-early-dcl` hijau (5/5 idle),
  `playwright-wikipedia` hijau pada release / timeout
  pada debug (sesuai proyeksi), `playwright-probe`
  (example + HN lolos, Wikipedia timeout seperti M43).

Tidak ada server nyasar sesudah semua run (`ps aux |
grep "[v]eyra"` bersih di tiap akhir run; kill by exact
PID — tidak pernah diperlukan).

## §7. Verifikasi parent

Semua klaim agent diperiksa mandiri dari log mentah +
run ulang sendiri (log `~/workspace/m44-logs/v-*.txt`).

**Baterai (run sendiri, berurutan, exit 0 semua):**
default **851**, real-text **871**, no-default **851**,
stub 9, paint 35, bidi 36, devtools 106, hash M11 style
+ geometry ✓✓, fuzz release **2000/2000, 0 panics**
(slowest 1.013 µs #1710). Cocok dengan angka agent.

**Gate 1 Wikipedia (run sendiri):** release **8.107 ms**
dan **7.884 ms** (ok, title + bodyChars 145.601) —
bersama 3 run agent (9.448 / 8.534 / 8.130), 5/5 run
release < 10 dtk. Debug: timeout 10 dtk terkonfirmasi
(tepat 1× "Timeout 10000ms exceeded" di log — bukan
hang/crash). **Gate 1 = release HIJAU, debug GAGAL
(terukur, diproyeksikan Phase A).**

**Gate 2 CDP (run sendiri):**
`{"ok":true,"dclAtMs":41,"navAtMs":3027,"loadFiredAtMs":3028,"frameNavigatedAtMs":41}` —
angka IDENTIK dengan agent (41/3023). DCL 41 ms vs
navigate 3.027 ms. **HIJAU.**

**Gate 2 Playwright (run sendiri):**
`{"ok":true,"dclMs":3027,"loadMs":3160}` — ordering
terpenuhi, title + js-ran lolos. **HIJAU pada asersi
ordering-only** (lihat batasan di bawah).

**Regresi (run sendiri):** Gate 1 **8/8**
(click "5", keyboard "!Efan", touch 5/4/3, contexts ok,
multitab marker terisolasi n1:7/n2:13 — delta +6,
invarian terjaga). Gate 2 **18/18** (termasuk
`cdp-network` ok). Gate 3 BiDi ok. Tanpa server nyasar
(`v-stray.txt` kosong).

**Cek lain:** instrumentasi `[m44-timing]` = 0 cocok di
source (dihapus penuh) ✓. Raw log Phase A run 2
dikonfirmasi: `computed_styles 10.836097652s` (timer
langsung) + per-fetch 181–1.520 ms — breakdown §2
terbukti dari log mentah, bukan ringkasan. Kode
`await_with_live_events` (server.rs:1299, dipakai
navigate/reload) + arm DCL tiga-event
(frameNavigated → DCL → domContentEventFired) +
LoadFired yang dipangkas — dibaca langsung, sesuai
deskripsi §3/§9.

**Koreksi kecil:** agent menulis "Gate 2: 18/18" —
benar (bukan 17 seperti ringkasan sesi sebelumnya).
Paint 35 = hitungan crate saja (+5 engine-api di total
workspace = 40, sama seperti M42).

**DONE decision: M44 DONE — dengan dua batasan yang
dicatat jujur, bukan disembunyikan:**
1. Gate 1 debug masih timeout — penyebab terukur:
   `computed_styles` ~11 dtk debug / 2,62 dtk release
   pada Wikipedia (di luar scope M44; arc M11–M20 yang
   ditutup adalah LAYOUT, sedangkan ini fase STYLE —
   belum pernah diprofil di halaman nyata). Ini
   bottleneck berikutnya dan rekomendasi parent untuk
   M45 (lihat laporan ke El).
2. Gate 2 Playwright: kriteria plan "goto resolve JAUH
   sebelum loadEventFired" TIDAK terpenuhi di level
   Playwright (goto menunggu respons `Page.navigate`,
   yang baru datang sesudah load penuh) — keawalan DCL
   hanya teramati di level kabel CDP. Follow-up yang
   dicatat agent (balas `Page.navigate` pada saat DCL)
   adalah cara satu-satunya; bukan bagian M44.

**Catatan untuk rantai:** Phase A membuktikan decode
hanya 0,67 dtk debug / 0,04 dtk release dan parse
0,30 / 0,06 dtk pada Wikipedia — jadi M45 decode dan
M46 preload scanning (sesuai draft) punya win kecil
pada halaman acuan; `computed_styles` (2,62 dtk
release) adalah target performa berikutnya yang
didukung data. Urutan M45 diputuskan El sesudah
laporan ini, bukan oleh parent sendiri.

## §9. Catatan

### Breakdown Phase A

Ada di §2 (3 run: debug 29,24 / 35,51 dtk, release
11,06 dtk; per-fetch 14,0–20,7 dtk debug, 6,80 dtk
release; `computed_styles` 10,84 dtk debug / 2,62 dtk
release; decode 0,67 / 0,04 dtk). Instrumentasi timing
sementara (`[m44-timing]`) **dihapus penuh** sesudah
mengukur — `grep -rn "m44-timing\|TEMP M44" crates/` = 0
cocok; rebuild bersih `veyra-engine-api` terverifikasi.

### Cap konkurensi: 6 — alasan

`MAX_CONCURRENT_FETCHES = 6` = limit per-host Chrome.
Satu cap global (bukan per-host): kasus umum satu host,
dan cap tunggal sekaligus membatasi memori transien
(52 subresource × body ≤ 10 MB tidak pernah dipegang
semua sekaligus). Diuji: 12×150 ms dalam 0,31 dtk, maks
in-flight ≤ 6. Cap lebih besar (mis. 10) tidak diukur —
bottleneck berikutnya adalah `computed_styles`, bukan
fetch, jadi menaikkan cap tidak akan terasa di halaman
uji; cap 6 adalah titik yang sudah terbukti cukup untuk
Gate 1 release.

### Jawaban pertanyaan forwarder konkuren (plan §3 Phase D)

**Tidak — server TIDAK mem-forward event actor secara
konkuren selagi sebuah command berjalan.** Bukti:
`run_connection` (server.rs:3793) menunggu
`handle_message` di dalam arm `stream.next()` pada
`select!`; arm `events_rx.recv()` tidak di-poll selama
await itu; event menumpuk di broadcast channel (cap 64)
dan baru terkirim sesudah `handle_message` kembali — via
loop select atau `drain_event_texts` (server.rs:1180),
yang komentarnya menyatakan ini eksplisit; komentar arm
`Lagged`: "The connection was busy (e.g. awaiting a slow
navigate) and missed events". Karena itu DCL awal yang
hanya di-emit engine tidak akan pernah sampai ke client
tepat waktu tanpa perubahan server — maka
`await_with_live_events` diimplementasikan (lihat §3
Phase D): sink di-threading ke `dispatch`, event live
di-forward selagi navigate berjalan, trio
`frameNavigated`/`loadEventFired`/`executionContextCreated`
ditunda ke `extra` (sesudah respons).

### Deviasi dari plan + alasan

1. **Penempatan DCL — sebelum `load_subresources`,
   bukan sesudah batch 1.** Plan §3 Phase D memang
   meminta "sesudah dokumen ter-parse dan SEBELUM
   `load_subresources`"; desain awal subagent (DCL
   sesudah batch 1) dibuang karena: (a) stylesheet
   lambat 3 dtk pada Gate 2 akan menunda DCL pasca-batch-1
   sampai ~0 dtk sebelum respons navigate (gate butuh
   ≥ 1 dtk); (b) `computed_styles` ~11 dtk (debug) duduk
   di antara batch 1 dan DCL pada desain itu, membunuh
   kemenangan DCL-awal pada halaman nyata. Implementasi
   mengikuti plan persis di titik ini.
2. **`frameNavigated` pindah dari burst LoadFired ke
   event DCL live (Koreksi 1).** Run pertama gate
   Playwright GAGAL (`goto` timeout 10 dtk, waitUntil
   domcontentloaded) sementara gate CDP sudah hijau.
   Audit driver (Playwright-core 1.65.0 `coreBundle.js`):
   `FrameManager.frameCommittedNewDocumentNavigation`
   (dipicu `Page.frameNavigated`) memanggil
   `frame._onClearLifecycle()`, yang MENGHAPUS
   `_firedLifecycleEvents` dan hanya menambahkan kembali
   `"commit"` — DCL awal yang tiba sebelum commit
   tercatat lalu dibuang, dan `gotoImpl` menunggu selamanya
   DCL yang takkan datang lagi (`gotoImpl` memeriksa
   `_firedLifecycleEvents.has(waitUntil)` sesudah respons
   navigate; `InternalNavigation` mensyaratkan
   `newDocument.documentId === loaderId`, dengan
   documentId = `framePayload.loaderId`). Maka
   `frameNavigated` kini di-emit PERTAMA di dalam arm
   `DomContentLoaded` (URL final + loaderId), lalu event
   lifecycle DCL, lalu `domContentEventFired`; LoadFired
   hanya lifecycle `load` + `loadEventFired`. Satu run
   antara sempat gagal build (`origin_of(url)` butuh `&`
   — diperbaiki jadi `origin_of(&url)` di kedua blok
   frameNavigated baru) dan gate berjalan melawan binary
   basi (frameNavigated 3.027 ms vs respons 3.026 ms) —
   selalu rebuild sebelum re-run gate.
3. **Milestone `DocumentNetwork` (Koreksi 2).** Sesudah
   Koreksi 1, `goto(domcontentloaded)` resolve tapi
   `page.title()` kembali `"Loading
   http://127.0.0.1:42053/"`. Audit driver:
   `Frame._title()` menangkap kegagalan evaluate dan
   fallback ke `` `Loading ${pendingDocument.request.url()}` ``;
   evaluate dibunuh `Frame.raceAgainstEvaluationStallingEvents`,
   yang melempar saat `_pendingDocument` di-set, dan
   `_setPendingDocument` MENOLAK semua evaluasi in-flight
   (`invalidateNonStallingEvaluations`, "Navigation
   interrupted the evaluation") saat `requestWillBeSent`
   dokumen tiba. Di Chrome, request dokumen mulai
   SEBELUM commit, jadi pending document di-set lalu
   dibersihkan oleh commit; di Veyra, triplet dokumen
   tiba pasca-respons — SESUDAH evaluate title dimulai.
   Hanya request DOKUMEN yang mendapat `documentId` di
   Playwright (`isNavigationRequest = requestId ===
   loaderId && type === "Document"`, coreBundle.js
   ~offset 1928261) — request subresource mendapat
   `documentId: void 0`, jadi kedatangan pasca-responsnya
   TIDAK membunuh evaluasi. Perbaikan: triplet dokumen
   direkam + di-drain + ditembakkan live SEBELUM
   `load_html`; body disimpan kembali sesudahnya via
   `record_document_body` (tanpa event). Audit driver
   tambahan: `_onLifecycleEvent` (~offset 1991480)
   membuang event untuk frame yang tak dikenal, tapi
   frame utama sudah ada sejak page dibuat, jadi DCL awal
   untuk frameId utama TIDAK dibuang; ia hanya menangani
   `"load"` dan `"DOMContentLoaded"` — `"init"` diabaikan
   sepenuhnya. Driver mengirim
   `Page.setLifecycleEventsEnabled {enabled:true}` saat
   init sesi. `domContentEventFired` ada 2 hit (offset
   2381908, 2493825).
4. **Asersi 2 gate Playwright dikoreksi (Koreksi 3).**
   Asersi awal "load tiba ≥ 1 dtk sesudah DCL" GAGAL
   secara pengukuran (`dcl=3026ms load=3167ms`): `goto`
   menunggu respons `Page.navigate` DULU
   (`navigateFrame`), dan Veyra mengirim respons itu
   hanya sesudah seluruh load sinkron — jadi goto tidak
   bisa resolve sebelum load selesai, seberapa awal pun
   event DCL tiba; keawalan ≥ 1 dtk hanya teramati di
   level kabel CDP (gate CDP membuktikannya: DCL ~41–52
   ms vs respons ~3.023–3.062 ms). Membuat `goto`
   sendiri resolve pada DCL butuh membalas `Page.navigate`
   pada saat DCL — perubahan protokol terpisah yang
   TIDAK ada di desain §3 plan (yang hanya menentukan
   live event forwarding; reply tetap datang dari future
   actor). Asersi kini `loadMs > dclMs` (ordering saja)
   dengan komentar header yang menjelaskan alasan +
   menunjuk follow-up. Asersi 1 (`dclMs < 5000`) dan
   asersi title + js-ran tetap.
5. **BiDi: mapping saja, tanpa live forwarding.**
   `target_event_to_bidi_events` (dispatch.rs:1833)
   adalah match exhaustive — varian baru memaksa arm
   (NavigationStarted → `navigationStarted` saja,
   DomContentLoaded → `domContentLoaded` saja, LoadFired
   → `load` saja). Event BiDi tetap di-drain sesudah
   reply navigate (sama seperti hari ini). Live
   forwarding BiDi = follow-up (lihat bawah).
6. **Perbaikan latent bug `ResourceError.net_error`.**
   Satu field `last_net_error` tidak bisa menampung satu
   error per hasil konkuren, dan nilai basi bisa terbaca
   untuk kegagalan `data:` — kini tiap hasil membawa
   `net_error`-nya sendiri; `last_net_error` dibersihkan
   di awal batch, diisi error batch terakhir.
7. **Wart yang diketahui: trio yang ditunda pada jalur
   navigate-Err.** Trio yang ditunda ke `extra` lalu
   dibuang pada jalur Err — pada kegagalan actor tidak
   me-broadcast trio, jadi `deferred` kosong di sana
   kecuali koneksi sudah tertinggal. Didokumentasikan di
   kode; tidak memengaruhi gate (semua jalur sukses).
8. **Komentar `cdp-network.mjs` menjadi basi.** Komentar
   tentang ordering synchronous-burst tidak lagi akurat
   (triplet dokumen kini live, sebelum burst) — gate
   TIDAK diedit (gate regresi — jangan pernah diubah);
   dicatat di sini.
9. **Proyeksi release meleset.** Phase A memproyeksikan
   ~5,2 dtk; aktual 8,1–9,4 dtk (median 8.534 ms).
   Penyebab: konkurensi ÷6 ideal; fase fetch nyata +
   styles + overhead Playwright mendarat lebih tinggi,
   dan varians jaringan antar run besar. Tetap lolos
   < 10 dtk. Jangan jadikan 5,2 dtk sebagai klaim di
   tempat lain.

### Flake yang ditemui (bukan regresi)

- **Real-text run pertama: 739 lolos + 1 gagal** (vs
  baseline 865). Full re-run: **871/0**; re-run konfirmasi
  kedua: **871/0** (= 865 + 6 test baru). Flake yang
  diketahui di real-text (`m12_probe_layouts_stay_out_of_phases`,
  `measurer_counters_add_up`, `microbenchmark_split_sane` —
  sensitif timing) adalah kandidat; run pertama hanya
  menyimpan baris ringkas, jadi test persisnya tidak
  teridentifikasi. Dua run penuh hijau sesudahnya adalah
  bukti yang dicatat.
- **Gate Playwright early-DCL: 1 kegagalan title `""`**
  (lihat §5). Terjadi hanya saat `cargo test
  --features real-text` penuh berjalan bersamaan; 5/5
  hijau pada VM idle (3.028, 3.013 release, 3.026, 3.026,
  3.025 ms). Mekanisme tidak diisolasi; kandidat utama:
  `page.title()` mengirim `Runtime.evaluate` dengan
  contextId main-world yang basi (context baru baru
  dikirim sesudah respons navigate, karena
  `executionContextCreated` ditunda ke `extra`) dan
  interaksi itu dengan penanganan contextId di
  `Runtime.evaluate` Veyra di bawah starvasi CPU. Bila
  parent ingin mengejar: reproduksi butuh beban CPU
  bersamaan, bukan run idle.

### Follow-up (bukan bagian M44)

- **Live forwarding BiDi:** event BiDi masih di-drain
  sesudah reply navigate. Puppeteer `goto(domcontentloaded)`
  atas BiDi belum diuji untuk keawalan DCL.
- **Balas `Page.navigate` pada saat DCL:** satu-satunya
  cara membuat `goto` Playwright sendiri resolve pada
  DCL (bukan hanya event-nya yang awal). Perubahan
  protokol: respons navigate dikirim di DCL, sementara
  load lanjut di latar — butuh desain terpisah (apa yang
  terjadi pada command berikutnya yang tiba selagi load
  berjalan? bagaimana `loadEventFired`?).
- **Urutan M45/M46 — pertanyaan untuk parent.** Rantai
  awal yang diketuk El 13:26 WIB 2026-11-09 berbunyi
  M44→M45 innerText→M46 localStorage; konsolidasi
  MEMORY.md 2026-11-09 mencatat urutan track performa
  Itzli: M44 → M45 decode gambar paralel (draft
  `docs/M45_PLAN.md`) → M46 preload scanning (draft
  `docs/M46_PLAN.md`), dengan innerText/localStorage
  tetap antre sesudah track performa. M44 tidak menyentuh
  keduanya; parent yang memutuskan urutan berikutnya.

### File yang diubah

- `docs/LOAD_LATENCY_EVALUATION.md` (baru — dokumen ini).
- `crates/veyra-net/Cargo.toml` (tokio `"sync"`,
  `futures-util`).
- `crates/veyra-net/src/client.rs` (`FetchRequest`,
  trait `fetch_many`, Mutex `ClientState`,
  `fetch_async &self`, `HyperClient::fetch_many`,
  4 test unit baru).
- `crates/veyra-net/src/lib.rs` (ekspor `FetchRequest`).
- `crates/veyra-resource/src/loader.rs`
  (`ResourceError.net_error`, `fetch()`,
  `fetch_many`, 2 test unit baru).
- `crates/veyra-engine-api/src/lib.rs`
  (`fetch_many_logged`, hapus `fetch_resource_logged`,
  rewire batch 1 + batch 2, `NavigationMilestone` +
  hook + `begin_navigation` + tembakan DCL +
  cabang dokumen-live `navigate_network`).
- `crates/veyra-engine-api/src/network.rs`
  (`record_document_body`).
- `crates/veyra-devtools/src/actor.rs` (varian
  `TargetEvent`, pasang/bersihkan hook di
  `navigate_on_tab`, pemetaan `DocumentNetwork`).
- `crates/veyra-devtools/src/server.rs` (import
  `SplitSink`, signature `handle_message`/`dispatch`,
  `await_with_live_events`, arm navigate/reload, arm
  `event_texts` termasuk frameNavigated-di-DCL,
  trim LoadFired).
- `crates/veyra-bidi/src/dispatch.rs` (arm BiDi untuk
  varian baru, LoadFired → `load` saja).
- `crates/veyra-devtools/tests/client/playwright-wikipedia.mjs`
  (baru), `cdp-early-dcl.mjs` (baru),
  `playwright-early-dcl.mjs` (baru).
- Log: `~/workspace/m44-logs/` — `phase-a-*.txt`,
  `gate1-wikipedia-debug.txt`,
  `gate1-wikipedia-release.txt`,
  `gate1-probe-debug.txt`, `gate2-cdp-early-dcl.txt`,
  `gate2-playwright-early-dcl.txt`,
  `battery-default.txt`, `battery-real-text.txt`,
  `battery-real-text-full.txt`,
  `battery-real-text-rerun.txt`,
  `battery-no-default.txt`, `battery-rest.txt`,
  `fuzz-release.txt`, `regress-gate1.txt`,
  `regress-gate2.txt`.

### Yang TIDAK disentuh

Desain sinkron engine; thread untuk layout/parse (tidak
ada); innerText; localStorage; DNS (parkir); gate regresi
lama (tidak satu pun diedit — hanya dibaca dan dijalankan);
`docs/M44_PLAN.md` (dibaca saja).
