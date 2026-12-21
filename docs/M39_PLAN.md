# M39 — Network events (`page.on('request')`, `networkidle`)

Status: **DONE** — diverifikasi mandiri parent 2026-11-09
~05:50 WIB. Gate 1 + Gate 2 hijau, regresi hijau,
baterai 768/788/768, fuzz 2000/2000. Detail:
`docs/NETWORK_EVALUATION.md` §7.

Digas El 2026-11-09 04:48 WIB ("Gas M39 — network
events (page.on('request'), networkidle)"). Plan ditulis
parent sesudah audit driver. Implementasi oleh subagent;
verifikasi mandiri oleh parent (seperti M21–M38).

## 1. Tujuan

Playwright bisa mengamati jaringan Veyra lewat CDP:
`page.on('request' | 'response' | 'requestfinished' |
'requestfailed')` + `page.goto(..., { waitUntil:
'networkidle' })` + `page.waitForLoadState('networkidle')`
+ `response.body()`.

## 2. Bukti driver (playwright-core 1.65.0, diverifikasi parent)

- `page.on(...)` ← CDP `Network.requestWillBeSent` /
  `responseReceived` / `loadingFinished` / `loadingFailed`
  (CRNetworkManager, coreBundle.js:37741–37747).
- **`_onRequest`** (:37940, handler gabungan):
  - URL `data:` dilewati (`request.url.startsWith("data:")`
    → return) — Veyra TIDAK perlu emit untuk `data:`.
  - **Redirect: requestId yang SAMA dipakai ulang**; hop
    N+1 membawa `redirectResponse` (response hop N) dan
    driver lookup request lama by requestId
    (`_handleRequestRedirect`). BUKAN requestId baru per
    hop.
  - **Frame WAJIB**: `frameId` harus resolve lewat
    `frameNavigated`, atau `frameId === targetId` →
    `frameAttached`. Veyra sudah emit `Page.frameNavigated`
    dengan `frame_id(target_id)` = target id sebagai
    string (server.rs:122) — pakai id yang SAMA di Network
    events.
  - **`isNavigationRequest = requestId === loaderId &&
    type === "Document"`** — requestId dokumen HARUS sama
    dengan loaderId. LoaderId saat ini dibuat di ACTOR
    SESUDAH `engine.navigate` (actor.rs:1249) — engine
    tidak tahu saat fetch. Perubahan struktural §3.2.
  - `initiator` hanya dibaca bila interception nyala —
    kirim selalu `{type: "other"}` (subresource: `"parser"`,
    fetch(): `"other"`).
  - Request object: `{url, method, headers}` + `type` +
    `timestamp` + `loaderId` + `documentURL`.
- **`_onResponseReceived`**: butuh request yang sudah ada
  (dari requestWillBeSent); `response.body()` memanggil
  **`Network.getResponseBody` secara lazy** — harus ada +
  body harus disimpan engine (§3.4).
- **networkidle adalah driver-side**: pelacakan in-flight
  + timer tenang 500 ms (`_recalculateNetworkIdle`,
  `_startNetworkIdleTimer`). Veyra hanya perlu triplet
  event yang benar; TIDAK ADA timer networkidle di Veyra.
- **`Network.enable`** dikirim saat session start;
  `Network.setCacheDisabled` / `setExtraHTTPHeaders`
  HANYA bila interception nyala / `clearCache()` /
  user set header — biarkan unarmed (-32601), driver
  mentolerir. `requestWillBeSentExtraInfo` /
  `responseReceivedExtraInfo` di-subscribe tapi absennya
  ditolerir — JANGAN emit.
- `loadingFinished` butuh `encodedDataLength`;
  `loadingFailed` butuh `errorText` (driver teruskan apa
  adanya ke `RequestFailure`).

## 3. Desain

### 3.1 veyra-net: rekam redirect hops

`HttpResponse` saat ini: status/headers/body/final_url —
TANPA rantai redirect. Tambah `redirects:
Vec<RedirectHop { url, status, location }>` (nama field
bebas, bentuk tercatat di eval), diisi di loop fetch
(client.rs:446–508) tiap hop yang diikuti. Tanpa ini
engine tidak bisa emit rantai redirect dengan jujur.

### 3.2 LoaderId harus dikenal SEBELUM fetch (perubahan struktural)

Actor saat ini mint `loader_id` sesudah navigate. Ubah:
actor mint `loader_id` DULU, teruskan ke
`engine.navigate_with_loader(url, loader_id)` (atau
setter sebelum navigate — pilih yang paling sesuai
dengan bentuk `navigate_on_tab`), engine memakai
loaderId itu sebagai **requestId dokumen** DAN
`loaderId` di semua Network event navigasi itu. Actor
tetap mengembalikannya di `NavigateReply` + `LoadFired`
(seperti sekarang). Bila engine dipanggil tanpa
loaderId (path lain), engine mint sendiri dengan
pola yang sama.

### 3.3 Engine `NetworkLog` + event queue

- Engine punya `NetworkLog`: `request_id` monotonik
  (`"req-N"`, string; dokumen = loaderId), store
  `request_id → NetworkRecord { url, method, type,
  status, headers, mime_type, body, from_cache, error }`
  (body disimpan untuk `getResponseBody`, §3.4), dan
  `pending_network_events: Vec<NetworkEvent>` (bentuk
  event CDP yang sudah diserialisasi, atau enum internal
  yang diserialisasi server — pilih yang konsisten
  dengan `TargetEvent`).
- Titik perekaman (SEMUA fetch engine, tidak ada yang
  lolos):
  1. Dokumen di `navigate_network` (engine-api
     lib.rs:1171 — HttpResponse lengkap tersedia).
  2. Subresource via `resource_loader.fetch(req)` di
     `load_subresources` (stylesheet/script) +
     `load_images` (image) — SATU wrapper helper
     `fetch_resource_logged(req)` di engine-api, bukan
     perekaman tersebar di tiap call site.
  3. `fetch()` JS API via `loader.fetch_api` (hook
     lib.rs:423 — sudah bawa headers).
  4. Module import via module hook (lib.rs:452 →
     `loader.fetch`, kind Script — lewat wrapper yang
     sama).
- `LoadedResource` TIDAK punya headers (hanya
  status/body/content_type) — teruskan `headers:
  Vec<(String, String)>` lewatnya (loader punya
  HttpResponse di loader.rs:328). JANGAN kirim headers
  kosong `{}` untuk subresource bila headers asli
  tersedia.
- Actor drain `pending_network_events` sesudah SETIAP
  call engine yang bisa fetch (navigate, evaluate,
  call_function_on, reload) lalu broadcast sebagai
  `TargetEvent::Network*` baru (actor.rs:37, pola
  `LoadFired`); server teruskan hanya ke session dengan
  `network_enabled` (flag session baru, pola
  `page_enabled`). Event yang terjadi saat TIDAK ADA
  session dengan Network enabled: tetap direkam di
  `NetworkLog` (untuk `getResponseBody`), event-nya
  tidak di-broadcast ulang (Chrome: event hanya untuk
  yang subscribe).
- Urutan dalam satu burst sinkron: untuk tiap request,
  `requestWillBeSent` → `responseReceived` →
  `loadingFinished` (atau `loadingFailed`); request
  dokumen dulu, lalu subresource dalam urutan load.
  Semua event tiba sesudah response `Page.navigate`
  (sama seperti `LoadFired` — tercatat di M21, jujur
  untuk engine sinkron).

### 3.4 `Network.getResponseBody` + batas store

- Store body di `NetworkLog`, dibatasi caps yang SUDAH
  ADA (64 resource/dokumen, 5 MiB/resource, 32 MiB
  total — pakai ulang; dokumen + subresource + fetch()
  dihitung; kelebihan → body TIDAK disimpan dan
  `getResponseBody` error jujur `"body not retained"`).
  Dikosongkan tiap navigasi (dokumen baru).
- `getResponseBody({requestId})` → `{body,
  base64Encoded}` (base64 bila bukan UTF-8 — Chrome:
  `base64Encoded: true` + body base64; teks → string
  biasa dengan `base64Encoded: false`). requestId tak
  dikenal → error.

### 3.5 Bentuk event (setia ke Chrome)

- `requestWillBeSent`: `{requestId, loaderId,
  documentURL, request: {url, method, headers: {...},
  initialPriority}, timestamp, wallTime, initiator:
  {type}, type, frameId, hasUserGesture: false,
  redirectResponse?}`. Headers diserialisasi sebagai
  objek (last-wins; duplikat `set-cookie` collapse —
  tercatat). `initialPriority`: Document → "VeryHigh",
  Script/Stylesheet → "High", Image → "Low", Fetch →
  "High". `timestamp` + `wallTime` = `epoch_now()`
  (konsisten dengan Page events yang sudah ada).
- `responseReceived`: `{requestId, loaderId, timestamp,
  type, response: {url, status, statusText, headers:
  {...}, mimeType, fromDiskCache, encodedDataLength},
  frameId}`. `statusText`: dari reason phrase HTTP
  bila ada (hyper menyediakan?), bila tidak ada →
  teks standar per status (200 "OK", 404 "Not Found",
  dst — tabel kecil, JANGAN tebak di luar tabel).
- `loadingFinished`: `{requestId, timestamp,
  encodedDataLength}` (= body.len() — tanpa info
  kompresi; hyper tidak dekompresi, jadi ini panjang
  yang diterima).
- `loadingFailed`: `{requestId, timestamp, type,
  errorText, canceled: false}`. `errorText` =
  `net::ERR_*`: petakan varian `NetError` (DNS →
  `ERR_NAME_NOT_RESOLVED`, TLS →
  `ERR_CERT_AUTHORITY_INVALID`, refused →
  `ERR_CONNECTION_REFUSED`, timeout → `ERR_TIMED_OUT`,
  downgrade → `ERR_FAILED`, default `ERR_FAILED`).
  Agen WAJIB verifikasi dari source driver bagaimana
  `errorText` dipakai sebelum memetakan; JANGAN
  pernah laporkan sukses untuk fetch yang gagal.
- Tipe CDP: Document / Stylesheet / Script / Image /
  Fetch (dari `ResourceKind` + konteks; fetch() →
  "Fetch", module → "Script").

### 3.6 DevTools — `crates/veyra-devtools/src/server.rs`

- Arm **`Network.enable`**: set `session.network_enabled
  = true`, reply `{}` (terima + abaikan param apa pun).
- Arm **`Network.disable`**: clear flag, reply `{}`.
- Arm **`Network.getResponseBody`**: param `requestId`
  (string wajib) → baca store engine via actor →
  `{body, base64Encoded}` / error bila tak dikenal /
  tak disimpan.
- Method Network lain TETAP unarmed (-32601).

## 4. Tes (baru)

- `crates/veyra-engine-api/tests/network.rs` (baru) —
  via `Engine` + server HTTP loopback lokal
  (`std::net::TcpListener`, hermetic, JANGAN internet):
  navigate mencatat triplet dokumen; subresource
  (css+js+img) tercatat dengan tipe benar; redirect
  302 mencatat 2 requestWillBeSent dengan requestId
  SAMA + `redirectResponse`; host tak terjangkau
  mencatat loadingFailed `net::ERR_CONNECTION_REFUSED`;
  `getResponseBody` mengembalikan body dokumen;
  store dikosongkan sesudah navigasi kedua.
- `crates/veyra-devtools/tests/integration.rs` (+N) —
  raw CDP: `Network.enable` → navigate → kumpulkan
  ketiga event + `getResponseBody` dokumen +
  subresource; `Network.disable` menghentikan event;
  `getResponseBody` id tak dikenal → error.
- Tes veyra-net (+N): `HttpResponse.redirects`
  terisi untuk 302 (bila belum ada tes redirect).

## 5. Gate

- **Gate 1 — `crates/veyra-devtools/tests/client/
  playwright-network.mjs` (BARU, pola
  `playwright-click.mjs` — server HTTP lokal di
  dalam script):**
  1. Fixture: `/` (HTML + `<link css>` + `<script>` +
     `<img>`), `/redir` (302 → `/final`), `/final`,
     `/notfound` (404). Semua asset diberi ukuran
     eksplisit bila perlu (pola M37/M38).
  2. `page.on('request')` kumpulkan URL;
     `page.on('response')` kumpulkan `{url, status}` +
     `response.body()` dokumen mengandung marker;
     `page.on('requestfinished')` hitung;
     `page.on('requestfailed')` kumpulkan.
  3. `page.goto(base + '/', { waitUntil: 'networkidle'
     })` → resolve; assert: request terlihat untuk
     dokumen + css + js + img; semua response 200;
     `requestfinished` == jumlah request;
     `requestfailed` kosong.
  4. `page.goto(base + '/redir', { waitUntil:
     'networkidle' })` → resolve ke `/final`; assert
     request `/final` terlihat, `requestfailed` tetap
     kosong.
  5. `page.goto(base + '/notfound')` → resolve (404
     BUKAN failure — `loadingFinished` dengan status
     404); assert response 404 tercatat, `requestfailed`
     tetap kosong.
  6. `page.goto('http://127.0.0.1:1/', { timeout:
     5000 })` → reject; assert `requestfailed` berisi
     1 entry dengan `errorText` mengandung `ERR_`.
  7. `page.waitForLoadState('networkidle')` sesudah
     goto biasa → resolve.
  Exit 0 + `{"ok":true}` bila semua lolos.
- **Gate 2 — `cdp-network.mjs` (BARU)**: raw CDP
  `Network.enable` → `Page.navigate` → kumpulkan
  `requestWillBeSent` / `responseReceived` /
  `loadingFinished` untuk dokumen + 1 subresource →
  `Network.getResponseBody` dokumen mengandung marker
  → `{"ok":true}`.
- **Regresi**: `playwright-dom-mo.mjs` +
  `playwright-stable.mjs` + `playwright-click.mjs` +
  `playwright-keyboard.mjs` TIDAK DIUBAH, harus tetap
  hijau byte-identik.

## 6. Dokumen

- `docs/NETWORK_EVALUATION.md` (baru, §7 untuk parent).
- `DEVTOOLS_EVALUATION.md` §3.19, `ENGINE_DECISIONS.md`
  §48, `ARCHITECTURE.md` §3.43, `ROADMAP.md`,
  `COMPATIBILITY.md`.

## 7. Kriteria DONE

Gate 1 hijau + Gate 2 hijau + regresi hijau + baterai
penuh tidak turun (baseline pasca-M38: default 757,
real-text 777, no-default 757, paint 40, bidi 28,
devtools 87, stub 9, window 20, node_dispatch 12,
node_global 12, raf_rect 9, matches_closest 8,
mouse_event 10, computed_style 9, element_from_point 5,
hit_test 4, keyboard_event 8, focus 11, input_value 8,
keyboard 14) + fuzz 2000/2000 + M11 hash identik. TIDAK
ADA klaim kompatibilitas di luar yang dibuktikan gate.

## 8. Batasan (tercatat, bukan disembunyikan)

- TIDAK ADA interception (Fetch domain), TIDAK ADA
  event WebSocket, TIDAK ADA `Network.setCacheDisabled`
  / `setExtraHTTPHeaders` (unarmed, driver mentolerir
  karena hanya dipanggil on-demand).
- TIDAK ADA `requestWillBeSentExtraInfo` /
  `responseReceivedExtraInfo` (driver mentolerir).
- TIDAK ADA `Network.getRequestPostData` (Veyra tidak
  POST), TIDAK ADA service worker.
- `data:` URL tidak di-emit (driver melewatinya juga).
- Header duplikat collapse (last-wins) di objek headers.
- Semua Network event tiba sesudah response
  `Page.navigate` (burst sinkron — sama seperti
  `LoadFired` sejak M21).
- `encodedDataLength` = panjang body yang diterima
  (tanpa info kompresi).
