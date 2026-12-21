# WebDriver BiDi Evaluation (M22)

Status: DONE (2026-11-08, diverifikasi independen — lihat §4–§6).
El: "Gas BiDi" 04:11 WIB (+ tambah Puppeteer yang sudah mendukung
BiDi; Playwright tetap target via jalur BiDi). CDP (M21) tetap BEKU
— tidak dihapus, tidak dikembangkan.

## 1. Design

- **Crate `veyra-bidi`**: `protocol.rs` (serde types tulisan tangan —
  spec W3C adalah REFERENSI, bukan kode yang disalin), `server.rs`
  (WS root endpoint, loopback-only), `session.rs` (sesi + langganan),
  `dispatch.rs` (method → actor / session layer).
- **Transport**: `tokio-tungstenite` 0.28.0 (dipakai ulang dari M21 —
  satu-satunya transport; tidak ada dep baru).
- **Actor reuse (fakta, bukan rencana)**: server BiDi adalah front-end
  tipis di atas `EngineActor` (`veyra-devtools/src/actor.rs`) YANG
  SAMA dengan CDP — engine thread yang sama, command serial, tidak
  ada engine thread baru, tidak ada duplikasi logika engine.
  `veyra-bidi` depend ke `veyra-devtools` untuk `EngineActor` +
  tipe actor, dan ke `veyra-engine-api` untuk tipe nilai JS
  (`JsValue`, `CallArgument`, `JsError`, `ConsoleLevel`,
  `ConsoleEntry`) — alasannya di §8 butir 5: tipe-tipe itu adalah
  parameter dari tipe publik actor sendiri (`EvaluateOutcome`,
  `console_new`), dan memetakan nilai hasil ke `RemoteValue` BiDi
  berarti mencocokkan varian `JsValue` — tidak ada jalan lewat
  tipe publik actor saja.
- **Endpoint**: `ws://127.0.0.1:9223/` (root; default port 9223, beda
  dari CDP 9222 supaya keduanya bisa jalan bersamaan). TIDAK ada
  endpoint HTTP `/json/*` (itu pola CDP). CLI `veyra bidi [--port
  9223]`, loopback-only, opt-in, satu blank page, Ctrl-C atau
  `browser.close` berhenti.
- **Bentuk pesan BiDi** (jangan tertukar dengan CDP): request
  `{id, method, params}`, sukses `{type: "success", id, result}`,
  error `{type: "error", id, error, message}`, event `{type:
  "event", method, params}`. Satu koneksi WS = satu sesi.
- **Session**: id `session-{n}` (counter process-wide) — nyata,
  unik, dilacak di `SessionStore`. Command tanpa sesi yang valid →
  error `invalid session id` (kecuali `session.new` /
  `session.status`). `session.subscribe` mencatat langganan per
  sesi; event yang tidak disubscribe TIDAK dikirim (Fase 1).
- **Browsing context**: id konteks = id tab engine sebagai string
  (opaque buat klien, nyata buat server — sama seperti `frame id
  == target id` di M21). Satu konteks per tab; tidak ada frame
  dokumen terpisah (`children: []` selalu).
- **User context**: Veyra punya tepat SATU — `"default"`.
  `browser.getUserContexts` mengembalikan itu, jujur.
- **RemoteValue mapping (Fase 1)**: seperti M21 — primitif →
  type+value; undefined/null → type saja (BiDi tidak punya
  `subtype` untuk ini); angka integral dikirim sebagai integer
  JSON (`2`, bukan `2.0` — beda konvensi dari CDP M21 yang
  mengirim float); NaN/±Infinity/−0 sebagai STRING `value`;
  object → type "object" + `handle` nyata (bukan `value`/`preview`
  yang difabrikasi); throwing expression → hasil `type: "exception"`
  dengan `exceptionDetails`, bukan transport error.
- **Ordering event (Fase 3, §7 butir 4–5)**: event pengumuman yang
  dibuat sebuah command (`contextCreated`/`realmCreated` dari
  `browsingContext.create`) dikirim SEBELUM response-nya —
  Puppeteer `newPage()` menyelesaikannya dari map yang diisi event
  itu; event penyelesaian (`navigationStarted`/`domContentLoaded`/
  `load` dari `navigate`) dikirim SESUDAH response.
- **Yang lain → error BiDi `unknown method`**, jangan pernah fake
  success.

## 2. Fase 0 — handshake log (otoritas scope)

Stub: server BiDi log-only (`veyra bidi --port 9333`), menjawab
`unknown method` untuk semua method engine — KECUALI bootstrap
yang HARUS dijawab supaya klien tidak berhenti sebelum log
lengkap (setiap pelebaran dicatat di bawah dengan alasannya;
tidak ada SATU PUN hasil engine yang difabrikasi).

### 2.1 Puppeteer-core 25.16.0 (`connect({ browserWSEndpoint, protocol: 'webDriverBiDi' })`)

Urutan mentah (10 command, dari `server.err` — verbatim):

```
[bidi-stub] {"id":1,"method":"session.status","params":{}}
[bidi-stub] {"id":2,"method":"session.new","params":{"capabilities":{"alwaysMatch":{"acceptInsecureCerts":false,"unhandledPromptBehavior":{"default":"ignore"},"webSocketUrl":true,"goog:prerenderingDisabled":true,"goog:disableNetworkDurableMessages":true}}}}
[bidi-stub] {"id":3,"method":"browser.getUserContexts","params":{}}
[bidi-stub] {"id":4,"method":"browsingContext.getTree","params":{}}
[bidi-stub] {"id":5,"method":"session.subscribe","params":{"events":["browsingContext","network","log","script","input"]}}
[bidi-stub] {"id":6,"method":"network.addDataCollector","params":{"dataTypes":["request"],"maxEncodedDataSize":20000000}}
[bidi-stub] {"id":7,"method":"network.addDataCollector","params":{"dataTypes":["response"],"maxEncodedDataSize":20000000}}
[bidi-stub] {"id":8,"method":"browsingContext.create","params":{"type":"tab","userContext":"default"}}
[bidi-stub] {"id":9,"method":"browser.close","params":{}}
[bidi-stub] {"id":10,"method":"browser.close","params":{}}
```

Hasil capture: `connect: OK`, `newPage: FAILED` di
`browsingContext.create` (unknown method — titik itulah log
berhenti), `close: OK`. Alur penuh (goto/evaluate/screenshot)
belum teramati — metodenya (`browsingContext.navigate`,
`script.evaluate`, `browsingContext.captureScreenshot`) sudah
ada di floor §2.3 rencana; Fase 1 mengimplementasi dan Fase 3
membuktikan alurnya.

Pelebaran stub yang terpaksa dilakukan (semua di lapisan
sesi/browser — TIDAK ADA hasil engine yang difabrikasi):

1. `session.new` → sukses dengan sessionId nyata + capabilities
   echo. Alasan: tanpa ini protokol tidak bisa jalan sama sekali
   (BiDi tidak punya koneksi tanpa sesi, beda dari CDP).
2. `browser.getUserContexts` → `{"userContexts":
   [{"userContext": "default"}]}`. Alasan: Puppeteer menanyakannya
   saat connect dan abort bila error; jawabannya adalah fakta
   (Veyra punya satu user context).
3. `browsingContext.getTree` → dibaca dari engine LIVE (actor
   `list_targets`): satu konteks per tab. Alasan: Puppeteer
   menanyakannya saat connect dan abort bila error.
4. `session.subscribe` / `unsubscribe` → diterima dan DILACAK
   (state server-side nyata). Alasan: Puppeteer subscribe modul
   `browsingContext`, `network`, `log`, `script`, `input` saat
   connect dan abort bila error. Menerima langganan bukan klaim
   engine — eventnya baru dikirim Fase 1, dan hanya yang
   disubscribe.
5. `network.addDataCollector` (×2: `request` + `response`,
   `maxEncodedDataSize` 20.000.000) → TETAP `unknown method`.
   Klien MENERIMA errornya dan lanjut ke `browsingContext.create`
   (terbukti di log) — jadi tidak ada alasan menerimanya
   pura-pura. Ini adalah BiDi+ extension (Chromium) untuk
   pengumpulan data network; Veyra tidak punya network
   interception, jadi tidak ada data yang bisa dikumpulkan.
   Dicatat sebagai follow-up, bukan gap yang memblokir.

### 2.2 Playwright-core 1.65.0 — GAP TERCATAT

**Playwright TIDAK BISA attach ke endpoint BiDi arbitrer di
versi ini.** Bukti (grep `lib/coreBundle.js` yang terinstal):

- Satu-satunya API "connect ke browser yang sudah jalan" adalah
  `chromium.connectOverCDP` (CDP saja).
- Jalur BiDi yang ada HANYA *launch*: channel `bidi-chromium` /
  `bidi-chrome*` (launch Chrome asli, didrive via mapper BiDi→CDP
  di dalam driver — `BidiChromium.connectToTransport` memakai
  `bidiOverCdp` wrapper) dan `moz-firefox*` (launch Firefox asli,
  `BidiFirefox.connectToTransport` → `BidiBrowser.connect` ke
  remote agent Firefox). Keduanya men-spawn binary browser asli
  dengan CLI args browser itu.
- Tidak ada `connectOverBiDi`, tidak ada opsi `protocol` /
  `wsEndpoint` BiDi di API publik. `browserType.connect`
  (`wsEndpoint`) terhubung ke server *driver* Playwright, bukan
  ke browser.

Percobaan kandidat (b) dari rencana — hasil verbatim:

```
[capture] firefox moz-firefox @ veyra: FAILED: browserType.launch: Failed to launch the browser process.
[capture] chromium bidi-chromium @ veyra: FAILED: browserType.launch: Failed to launch the browser process.
```

Mekanisme kegagalan (dibuktikan langsung): Playwright men-spawn
binary dengan args browser itu (`--remote-debugging-port=0`,
`--headless`, `--user-data-dir=...`); CLI Veyra menolaknya
(`veyra: unknown command '--remote-debugging-port=0'`) dan exit —
jadi proses browser tidak pernah jalan.

### `firefox.connect()` — BUKAN jalur BiDi (probe negatif empiris)

Koreksi (04:31 WIB, dari dokumentasi Playwright):
`browserType.connect()` / `firefox.connect({ wsEndpoint })`
menempel ke Playwright SERVER (protokol Playwright sendiri —
endpoint dari `browserServer.wsEndpoint()` hasil `launchServer`),
BUKAN ke endpoint BiDi browser. Dibuktikan empiris dengan
mengarahkan `firefox.connect()` ke server WS mentah log-only
(bukan Veyra) di 127.0.0.1:9334
(`crates/veyra-bidi/tests/client/probe-playwright-connect.mjs`,
log mentah `/tmp/m22-f0/playwright-connect.log`).

Pesan pertama (dan satu-satunya) yang dikirim, verbatim:

```json
{"id":"tuop@2","guid":"","method":"initialize","params":{"sdkLanguage":"javascript","supportsLoneSurrogates":true},"metadata":{"internal":true,"timeout":0}}
```

Itu pesan PROTOKOL PLAYWRIGHT (`guid`, `method: "initialize"`,
`sdkLanguage`, `metadata.internal`) — tidak ada satu pun pesan
BiDi, tidak ada `session.new`. Playwright lalu menunggu balasan
`initialize` dan gagal sesudah timeout 5000ms
(`browserType.connect: Timeout 5000ms exceeded`), lalu menutup WS
(code 1005). **Kesimpulan: `firefox.connect()` TIDAK BOLEH
dijadikan kandidat attach ke endpoint BiDi arbitrer — ia tidak
berbicara BiDi sama sekali.**

Bandingkan dengan klien BiDi ASLI (Puppeteer, §2.1): pesan
pertamanya adalah pesan BiDi — `session.status` (id 1), langsung
diikuti `session.new` (id 2). `session.new` adalah handshake yang
menuntut jawaban sukses + sessionId nyata, dan itulah yang log
Fase 0 tangkap.

**Konsekuensi (sesuai rencana §Fase 3): gate kedua Fase 3 adalah
raw-WS BiDi client tulisan tangan (Node, tanpa lib klien) + gap
ini tercatat. Raw client TIDAK dipresentasikan sebagai tes
Playwright.**

## 3. Tabel cakupan method

19 method terimplementasi (semua dibuktikan tes Fase 3 — unit,
integrasi Rust, atau klien nyata §4). Yang lain → error
`unknown method`, tidak pernah fake success.

| Modul | Method | Status & catatan |
|---|---|---|
| session | `new` | ✅ sessionId nyata `session-{n}` + capabilities echo |
| session | `status` | ✅ `{"ready": true, "message": "Veyra BiDi server"}`; tanpa sesi |
| session | `subscribe` / `unsubscribe` | ✅ dilacak per sesi; event hanya dikirim bila disubscribe (modul atau method persis) |
| session | `end` | ✅ sesi dihapus; command sesudahnya → `invalid session id` |
| browser | `getUserContexts` | ✅ tepat satu: `[{"userContext": "default"}]` |
| browser | `close` | ✅ shutdown graceful (listener berhenti) |
| browsingContext | `create` | ✅ tab baru; event `contextCreated`+`realmCreated` SEBELUM response (§7 butir 4) |
| browsingContext | `getTree` | ✅ konteks live dari actor; `children: []` selalu |
| browsingContext | `navigate` | ✅ `wait` none/interactive/complete diterima (selalu terpenuhi — engine sinkron); hasil `{"navigation": loader_id, "url"}` |
| browsingContext | `reload` | ✅ via actor |
| browsingContext | `activate` | ✅ via actor (`bringToFront`) |
| browsingContext | `close` | ✅ via actor |
| browsingContext | `captureScreenshot` | ✅ PNG saja (`image/png`); `clip` / `origin` ≠ viewport / format lain → error; data base64 |
| script | `evaluate` | ✅ target `context` atau `realm` (`realm-{n}`); `sandbox` → unsupported; `awaitPromise`, `resultOwnership` root/none; serialisasi `json`/`deep` → unsupported |
| script | `callFunction` | ✅ `this`/`arguments` via `handle` nyata atau nilai; handle basi → `no such handle` |
| script | `addPreloadScript` | ✅ NYATA via `Engine::add_init_script` (beda dari `createIsolatedWorld` CDP yang tidak terisolasi); `removePreloadScript` menghapusnya |
| script | `getRealms` | ✅ satu realm window per konteks (`realm-{n}`) |
| — | (semua yang lain) | ❌ `unknown method` — termasuk `network.*`, `input.*`, `storage.*`, `browsingContext.locateNodes`, `browsingContext.print`, `browsingContext.setViewport`, `browser.createUserContext`, `browser.removeUserContext`, `session.subscribe` ke modul yang tidak ada eventnya tetap diterima (langganan dicatat) tapi tidak ada event yang dikirim |

Event yang dikirim (hanya bila disubscribe):

| Event | Pemicu | Catatan |
|---|---|---|
| `browsingContext.contextCreated` | `browsingContext.create` | params = `BrowsingContextInfo` FLAT (§7 butir 5); SEBELUM response create |
| `browsingContext.contextDestroyed` | `browsingContext.close` | params `{"context": id}` — menyimpang dari `Info` flat spek (§8 butir 9); handler Puppeteer hanya membaca `info.context` |
| `browsingContext.navigationStarted` | `navigate` | params flat `NavigationInfo` (context, navigation=loader_id, timestamp, url); SEBELUM domContentLoaded — tanpa ini `page.goto` Puppeteer timeout (§7 butir 6) |
| `browsingContext.domContentLoaded` | `navigate` | params flat + `timestamp` |
| `browsingContext.load` | `navigate` | params flat + `timestamp` |
| `script.realmCreated` | `create` / navigasi | params = `RealmInfo` FLAT (§7 butir 5); navigasi mengirim pasangan destroy+create (id realm sama) |
| `script.realmDestroyed` | `close` / navigasi | params `{"realm": id}` — sesuai spek |
| `log.entryAdded` | `console.*` di halaman | dari `console_new` actor (tanpa polling); level Log/Info→info, Warn→warn, Error→error |

Yang TIDAK ada (sengaja, sesuai floor rencana): `network.*`
(tidak ada interception), `input.*`, `storage.*`,
`browsingContext.locateNodes` (butuh DOM domain), `print`,
`setViewport` (kecuali klien memaksa — tidak ada yang memaksa
di Fase 0/3), user context tambahan, auth token, TLS, `--url`.

## 4. Hasil klien nyata (Fase 3)

Dua gate, keduanya HIJAU (2026-11-08):

### 4.1 Puppeteer-core 25.16.0 — GATE UTAMA ✅

`crates/veyra-bidi/tests/client/puppeteer-test-bidi.mjs`
(spawn debug `veyra bidi --port 0` → `puppeteer.connect({
browserWSEndpoint, protocol: 'webDriverBiDi' })`):

```
connect: OK
newPage: OK
goto (fixture lokal, waitUntil domcontentloaded): OK
evaluate 1+1: 2
title: "Veyra BiDi Fixture"
screenshot: PNG magic OK, >1000 byte
close: OK
summary: {"ok":true,"evaluate":2,"title":"Veyra BiDi Fixture"}
```

Urutan pesan dari klien (terbukti lewat proxy logging saat
debug, §7 butir 7): `session.status` → `session.new` →
`browser.getUserContexts` → `browsingContext.getTree` →
`session.subscribe` (browsingContext, network, log, script,
input) → `network.addDataCollector` ×2 (tetap `unknown method`,
ditolerir) → `browsingContext.create` → `browsingContext.navigate`
(`wait: "interactive"`) → `script.evaluate` (target realm) →
`browsingContext.captureScreenshot` → `browser.close`.

### 4.2 Raw-WS BiDi client tulisan tangan — GATE KEDUA ✅

`crates/veyra-bidi/tests/client/raw-bidi-test.mjs` (Node
`WebSocket` bawaan, tanpa lib klien — alur yang sama dengan
§4.1: status → new → create → subscribe → navigate →
navigationStarted+domContentLoaded+load → evaluate 1+1 →
document.title → screenshot PNG → close). Summary:
`{"ok":true,"evaluate":2,"title":"Veyra BiDi Fixture"}`.

Ini BUKAN tes Playwright dan tidak pernah dipresentasikan
sebagai tes Playwright (§2.2: Playwright 1.65.0 tidak bisa
attach ke endpoint BiDi arbitrer).

### 4.3 Yang TIDAK dibuktikan

- Playwright atas BiDi: tidak bisa attach (§2.2) — gap tetap.
- `page.screenshot()` ALA PLAYWRIGHT (bukan protokol):
  Playwright `page.screenshot()` memakai `MutationObserver`
  (tidak ada di engine) — yang dibuktikan di sini adalah
  screenshot level protokol via Puppeteer + raw client.
- Screenshot CONTENT di klien nyata: isi piksel dibuktikan
  tes Rust `screenshot_content_via_raw_bidi` (§6), bukan oleh
  Puppeteer (ia hanya memeriksa magic PNG + panjang).

## 5. Latensi

Diukur 2026-11-08, binary RELEASE
(`target/release/veyra`), median 7 start server (evaluate /
screenshot: 7×7 = 49 sampel) —
`crates/veyra-bidi/tests/client/latency-bench.mjs`:

| Metrik | Median | Rentang semua sampel |
|---|---|---|
| Startup (spawn → balasan `session.status` pertama) | **23,11 ms** | 13,08–60,91 ms (start pertama lebih lambat) |
| Evaluate round-trip (`script.evaluate('1+1')`, raw WS) | **0,89 ms** | 0,58–5,18 ms |
| Screenshot round-trip (`captureScreenshot`, raw WS) | **26,89 ms** | 23,05–86,58 ms |

Perbandingan dengan CDP M21 (diukur sendiri, median 7):
startup 13,41 ms / evaluate 2,19 ms / screenshot 27,29 ms.
Screenshot praktis identik (26,89 vs 27,29 — pekerjaan
paint/composite yang sama). Evaluate BiDi tampak lebih cepat
(0,89 vs 2,19) — TAPI jalur ukurnya beda: M21 mengukur lewat
Playwright `page.evaluate`, M22 lewat raw WS; selisihnya adalah
jalur ukur, bukan klaim engine lebih cepat. Startup BiDi lebih
lambat (23,11 vs 13,41) — ukurannya termasuk handshake WS +
round-trip `session.status`, sementara CDP hanya GET HTTP
`/json/version`; variansi spawn proses di VM ini juga besar
(13–61 ms).

## 6. Tests

`cargo test --offline -p veyra-bidi` (2026-11-08, sesudah
semua perbaikan §7): **13 unit + 15 integrasi = 28/28 HIJAU,
exit 0, 0 warning** (lihat juga baterai penuh di bawah).

Unit (13, `src/`): envelope BiDi vs CDP, session id unik,
subscription gating, `getTree` blank page, `create`→`navigate`→
`close` round-trip, `session.end`, `getRealms`, unknown method,
evaluate mapping semua bentuk, preload script nyata + removable,
subscribe gating log, screenshot PNG-only.

Integrasi (15, `tests/integration.rs`):
unknown method + koneksi tetap hidup; `session.new` shape +
capabilities echo + id unik + `getUserContexts`; routing sesi
(tanpa sesi → `invalid session id`; sesudah `session.end` juga);
malformed message → error + koneksi tetap hidup; loopback-only
bind; shutdown langsung 20 siklus (regresi race M21);
`browser.close` mematikan listener; `script.evaluate` mapping
(angka integer `2`, undefined/null, object+handle, NaN string,
throw → exception); `callFunction` round-trip handle + handle
basi → error; subscribe gating log (`log.entryAdded` hanya bila
disubscribe); **`create_announces_before_its_response`** (event
sebelum response — kunci §7 butir 4); **`navigate_emits_load_events_after_the_response`**
(tiga event berurutan + navigation id sama dengan hasil navigate
— kunci §7 butir 6); **`screenshot_content_via_raw_bidi`**
(PNG di-decode crate `image`: 800×600, >1 warna, `#FF4136` di
(50,50), `#5B8CFF` di (400,300)); **`puppeteer_flow`** (§4.1);
**`raw_bidi_flow`** (§4.2).

Baterai verifikasi penuh M22 (independen, 2026-11-08, exit 0
semua): default **506/506** (baseline M21 478 + 28 tes baru
veyra-bidi), real-text **526/526** (498 + 28), no-default
workspace **506/506**, paint real-text **40/40**, build **0
warning** (default + real-text CLI), layout-fuzz 2000 release
**0 panic** (iterasi terlambat 1065 µs, #578), M11 hash
byte-identik (tes hash geometri ada di dalam 506 — bila hash
bergerak, run akan merah; tidak ada hash yang diubah).

## 7. Bugs found & fixed

1. **Kompilasi: `veyra-engine-api` tidak ada di `Cargo.toml`**
   (Tugas 1). `dispatch.rs` memakai `JsValue`/`CallArgument`/
   `JsError`/`JsObjectId`/`ConsoleLevel`/`ConsoleEntry` dari
   crate itu. Diperiksa dulu: tidak ada jalan lewat tipe publik
   actor saja — tipe-tipe itu adalah parameter dari tipe publik
   actor (`EvaluateOutcome.result: Result<JsValue, JsError>`,
   `console_new: Vec<ConsoleEntry>`). Perbaikan: tambah dep
   `veyra-engine-api = { path = "../veyra-engine-api" }` di
   `crates/veyra-bidi/Cargo.toml` + komentar alasannya. Server
   CDP M21 mengimpor tipe yang sama dengan cara yang sama.
2. **Kompilasi: `TargetInfo` bukan publik dari `actor`.**
   Perbaikan: impor dari `veyra_devtools::TargetInfo`
   (re-export di `lib.rs`).
3. **Kompilasi: `s.wants(method)` tidak ada.** Method sebenarnya
   di `session.rs` adalah `subscribed_to`. Perbaikan: pakai nama
   itu.
4. **Kompilasi: lifetime error closure test** (baris ~1492):
   closure `|expr: &str|` mengembalikan async block yang memegang
   referensi. Perbaikan: `expr.to_owned()` di awal closure.
5. **Angka integral diserialisasi sebagai float** (test
   `evaluate_mapping_covers_all_shapes` + `preload_script...`):
   `1+1` menghasilkan `{"type": "number", "value": 2.0}` padahal
   ekspektasi `2`. Penyebab: `JsValue::Number` adalah f64.
   Perbaikan IMPLEMENTASI (ekspektasi tes tidak diubah):
   `js_value_to_remote_value` mengirim f64 integral finit dalam
   rentang i64 sebagai integer JSON — seperti browser asli.
   NaN/±Infinity/−0 tetap string (dicek dulu).
6. **`Session::subscribed_to` hanya exact-match** (test
   `subscribe_gates_log_events`): subscribe `"log"` tidak
   mengaktifkan `"log.entryAdded"`, padahal doc comment-nya
   menjanjikan prefix modul. Perbaikan IMPLEMENTASI:
   `subscribed_to` kini cocok exact ATAU `method.starts_with
   ("{sub}.")`; doc comment diperbarui.
7. **Broadcast drain HILANG dari server** (temuan kritis Fase 3):
   `target_event_to_bidi_events` ada dan `pub`, tapi
   `run_connection` TIDAK PERNAH memanggil `state.actor.events()`
   — event `TargetEvent` diproduksi lalu dibuang. Akibatnya
   `contextCreated`/`domContentLoaded`/`load` TIDAK PERNAH
   terkirim; `page.goto(waitUntil: domcontentloaded)` Puppeteer
   akan timeout. Perbaikan: `run_connection` subscribe ke
   broadcast channel sesudah handshake WS, lalu drain
   (`try_recv`) sesudah frame response tiap command — response
   dulu, event sesudahnya (pelajaran ordering M21); `Lagged` →
   lewati (klien bisa `getTree` ulang).
8. **Koneksi tidak berakhir saat shutdown** (hang Fase 3):
   suite integrasi menggantung >6 menit tanpa output. Penyebab:
   `serve_async` menunggu `conns.join_next()` sampai semua
   koneksi selesai, tapi `run_connection` BiDi hanya berakhir
   bila KLIEN menutup koneksi — sementara tes memanggil
   `server.shutdown()` dengan WS masih terbuka. Perbaikan
   (cerminan persis CDP M21): `run_connection` subscribe ke
   `shutdown_tx`, cek di tiap puncak loop, dan `select!` pada
   `shutdown_rx.changed()` vs pesan berikutnya — shutdown kini
   menutup koneksi segera.
9. **Ordering create: event harus SEBELUM response** (Puppeteer
   `newPage()` gagal: "failing to create a browsing context
   correctly"). Penyebab: `UserContext.createBrowsingContext`
   (puppeteer-core 25.16.0) mencari konteks baru di map yang
   diisi handler `contextCreated` — SECARA SINKRON sesudah
   response tiba. Server mengirim response dulu, event
   sesudahnya → map masih kosong → assert gagal. Perbaikan:
   `handle_text` mengembalikan flag `events_first` untuk
   `browsingContext.create` yang sukses; `run_connection` drain
   broadcast SEBELUM mengirim frame response untuk command itu
   (command lain tetap response-dulu). Dikunci tes
   `create_announces_before_its_response`.
10. **Params event BERSARANG, bukan flat (spec)** (penyebab
    kedua kegagalan `newPage()` di atas — terbukti lewat proxy
    logging): `contextCreated` dikirim sebagai
    `{"context": {Info}}` dan `realmCreated` sebagai
    `{"realm": {RealmInfo}}`, padahal tipe spek
    (`webdriver-bidi-protocol`) adalah `params: BrowsingContext.Info`
    dan `params: Script.RealmInfo` — FLAT. Puppeteer membaca
    `info.context` sebagai string id langsung dari params;
    objek bersarang membuat lookup gagal. Perbaikan:
    `contextCreated` → `context_info(target)` flat;
    `realmCreated` → `realm_info(target)` flat;
    `context_info` ditambah `"originalOpener": null` (jujur —
    tab Veyra tanpa opener). `contextDestroyed` TETAP
    `{"context": id}` (lihat §8 butir 9).
11. **`navigationStarted` tidak pernah dikirim** (Puppeteer
    `page.goto` timeout 10 detik). Penyebab: `Frame.goto`
    Puppeteer `Promise.all([waitForNavigation, navigate])` —
    `waitForNavigation` menunggu emisi `'navigation'` di
    BrowsingContext, yang hanya dibuat handler
    `navigationStarted`. Server hanya mengirim
    domContentLoaded+load. Perbaikan: `LoadFired` kini
    menerjemahkan TIGA event berurutan —
    `navigationStarted` (navigation = loader_id yang sama
    dengan hasil navigate) → `domContentLoaded` → `load`;
    domContentLoaded/load juga ditambah `"timestamp": epoch_ms()`
    (sebelumnya absen). Dikunci tes
    `navigate_emits_load_events_after_the_response`.
12. **Harness tes Node memakai binary debug STALE**: helper
    `veyra_bin()` di `tests/integration.rs` hanya build bila
    binary tidak ada — tes Node jalan melawan binary 2026-11-07
    (bentuk event lama + ordering lama) sementara tes Rust
    hijau melawan kode baru. Perbaikan: `veyra_bin()` SELALU
    `cargo build --offline -p veyra-cli` (incremental, no-op
    bila tidak ada perubahan). Pelajaran: harness yang tidak
    rebuild adalah harness yang berbohong.
13. **Fase 0 scaffolding dibersihkan**: eprintln `[bidi-stub]`
    per pesan dihapus dari `run_connection` (server CDP M21
    tidak punya logging per pesan); komentar "FASE 0: dispatch
    adalah stub" diperbarui. Log Fase 0 di §2 TIDAK diubah.

## 8. Penyimpangan dari rencana

1. **Bootstrap stub melebar** (§2.1 butir 1–4): `session.new`,
   `browser.getUserContexts`, `browsingContext.getTree`,
   `session.subscribe`/`unsubscribe` diimplementasi NYATA
   (bukan stub) selama Fase 0, karena klien BiDi abort bila
   method bootstrap error — beda dari CDP M21 yang mentolerir
   -32601. Tidak ada hasil engine yang difabrikasi; keempatnya
   tetap bagian dari floor §2.3 rencana.
2. **`network.addDataCollector` tetap `unknown method`** (§2.1
   butir 5): klien mentolerir errornya. Rencana menyebut
   "subscribe-accept bila klien memaksa" untuk `network.*` —
   klien TIDAK memaksa (ia lanjut tanpa data network), jadi
   tidak ada accept-only.
3. **Playwright tidak bisa attach** (§2.2): GAP TERCATAT, bukan
   alasan mengganti gate diam-diam. Gate kedua Fase 3 = raw-WS
   BiDi client tulisan tangan.
4. **`firefox.connect()` bukan kandidat attach** (§2.2, probe
   04:31 WIB): pesan pertamanya adalah protokol Playwright
   (`initialize`), bukan BiDi — dibuktikan empiris, bukan asumsi.
5. **Dep `veyra-engine-api` ditambahkan** (§7 butir 1): rencana
   menghendaki dependensi actor SAJA; diperiksa dan tidak ada
   jalan lewat tipe publik actor — pemetaan `JsValue` →
   `RemoteValue` butuh varian-variannya. CDP M21 mengimpor tipe
   yang sama dengan cara yang sama; crate CDP tidak disentuh.
6. **Broadcast drain + shutdown-watch ditambahkan di Fase 3**
   (§7 butir 7–8): rencana berasumsi drain sudah ada dari Fase 1
   ("connection loop drains them AFTER the response") — ternyata
   tidak pernah ditulis; dan `run_connection` tidak memutus saat
   shutdown (tidak seperti CDP M21). Keduanya diperbaiki dengan
   meniru pola CDP.
7. **Ordering event create vs navigate dibedakan** (§7 butir
   9, 11): rencana hanya mencatat ordering M21 (response dulu).
   Puppeteer membuktikan dua arah ordering dibutuhkan: event
   pengumuman SEBELUM response (create), event penyelesaian
   SESUDAH response (navigate).
8. **Params event flat, bukan bersarang** (§7 butir 10): rencana
   tidak merinci bentuk params; implementasi awal membungkus
   `Info`/`RealmInfo` dalam `{"context": ...}` /
   `{"realm": ...}`. Spek (`webdriver-bidi-protocol`) + handler
   Puppeteer membuktikan params-nya flat. Diperbaiki untuk
   `contextCreated`/`realmCreated`.
9. **`contextDestroyed` tetap `{"context": id}`**: menyimpang
   dari `Info` flat spek — `Destroyed` hanya membawa id, dan
   melengkapinya butuh mengubah `TargetEvent` di crate CDP yang
   BEKU. Handler Puppeteer hanya membaca `info.context`, jadi
   bentuk ini bekerja; dicatat jujur, bukan disembunyikan.
10. **`clientWindow` ABSEN dari `BrowsingContextInfo`**: spek
    menandainya wajib, tapi Veyra tidak punya konsep window
    (tanpa UI/shell) — mengarang id adalah kebohongan. Puppeteer
    hanya menyimpannya sebagai `windowId` dan tidak memakainya
    di alur yang dibuktikan. Dicatat, bukan diisi palsu.
11. **`navigationStarted` ditambahkan** (§7 butir 11): tidak ada
    di floor rencana §2.3 — Fase 0 tidak bisa menangkapnya
    (log berhenti di `create`), dan kebutuhannya baru terbukti
    dari kode `Frame.goto` Puppeteer di Fase 3.
12. **Eprintln `[bidi-stub]` dihapus** (§7 butir 13): scaffolding
    Fase 0, bukan perilaku. Log §2 tidak diubah.
13. **Serialisasi hasil object inline (M23, menggantikan klaim
    "no object introspection")**: M22 memetakan setiap object ke
    RemoteObject handle-only tanpa `value`. Gate 1 M23 membuktikan
    Puppeteer `page.evaluate(fn)` butuh `value` inline (ia membaca
    `result.result` langsung dengan `resultOwnership: 'none'`).
    Kini object berbentuk JSON di-serialisasi inline (depth cap
    512, budget node 100k; DOM node/function/Date/Map/Set tetap
    handle) — lihat `docs/MUTATION_EVALUATION.md` §4. Primitif
    byte-identik; fallback None = perilaku handle-only M22.
    Tes integrasi `script_evaluate_mapping` diperbarui dengan
    sengaja (asersi "no fabricated value" mengunci limitasi M22).

## 9. Gap analysis — kompatibilitas penuh dengan skrip Playwright standar

Target jangka panjang (El, 04:33 WIB): **kompatibilitas penuh
dengan skrip Playwright standar/umum.** Ini TIDAK mengubah exit
criteria M22 (server BiDi + alur dasar connect/newPage/goto/
evaluate/screenshot — tetap itu). Seksi ini hanya PETA JALAN:
fitur mana yang jalan sesudah M22, mana yang butuh milestone
engine berikutnya. **Tidak ada satu pun fitur di bawah ini yang
dibangun di M22.**

PREMIS: tabel ini memetakan kemampuan ENGINE terhadap skrip
Playwright standar — dengan asumsi jalur attach Playwright ke
endpoint BiDi arbitrer SUDAH ADA. Hari ini jalur itu BELUM ADA
(§2.2): tanpa attach, tidak satu pun skrip Playwright bisa jalan
via Playwright, apapun status engine-nya. "JALAN" di bawah
berarti: protokol + engine-nya sudah ada dan dibuktikan klien
BiDi nyata (Puppeteer); via Playwright masih terhalang gap
attach.

### Jalan sesudah M22

| Fitur skrip Playwright | Status |
|---|---|
| `browser.newPage()` | JALAN — `browsingContext.create` (tab). |
| `page.goto(url)`, `page.reload()` | JALAN — `navigate`/`reload`, engine sinkron. |
| `page.evaluate()`, `page.title()` | JALAN — `script.evaluate`. |
| Screenshot level protokol (PNG) | JALAN — `captureScreenshot`, dibuktikan Puppeteer (Fase 3). |
| `MutationObserver` (Web API) | JALAN (M23) — observe/disconnect/takeRecords + merging + transient + delivery microtask; dibuktikan 29 tes Rust + Gate 1 Puppeteer (4 record). |
| `setTimeout` / `setInterval` firing while a client waits | JALAN (M32) — the engine thread ticks JS timers on a 10 ms `recv_timeout` cadence, so callbacks fire between commands on BOTH CDP and BiDi (same `EngineActor`); no new command, no new thread. Dibuktikan 4 tes Rust + raw-CDP Gate 2 `cdp-timer-tick.mjs`. Note: only the ACTIVE tab ticks; a long-running script still blocks ticks (synchronous engine). |
| Hasil object dari `script.evaluate` / `script.callFunction` | JALAN (M23) — object berbentuk JSON di-serialisasi inline (`value` + handle) bila `resultOwnership` none; DOM node/function/Date/Map/Set tetap handle. |
| `window.addEventListener` / `removeEventListener` / `dispatchEvent`, `Event` / `CustomEvent` (Web API) | JALAN (M24) — window capture PALING AWAL + bubble PALING AKHIR, `detail`, dedupe, `once`, `stopPropagation`, InvalidStateError; dibuktikan 20 tes Rust + Gate 2 Puppeteer (`puppeteer-test-window-events.mjs`, exit 0). |

### Butuh milestone engine berikutnya

Tiap baris: apa yang kurang di ENGINE, bukan di protokol.

| Fitur skrip Playwright | Yang kurang (engine) | Milestone berikutnya |
|---|---|---|
| `page.screenshot()` (Playwright) + auto-waiting | ~~`MutationObserver`~~ — M23 SELESAI. ~~`window.addEventListener`/`removeEventListener`~~ — M24 SELESAI (Gate 1 M24: injected script lolos konstruksi + semua `addEventListener` + `dispatchEvent(new CustomEvent(...))`, lalu mati di **`Page.getLayoutMetrics`** — `Protocol error (Page.getLayoutMetrics): Method not found`, CDP gap M21 — `takeScreenshot` memanggilnya sebelum `captureScreenshot`) | Milestone berikutnya: `Page.getLayoutMetrics` (CDP); lalu DOM/`locateNodes`, Input |
| `page.$`, locator, `waitForSelector` | DOM: identitas node + serialisasi — engine punya `querySelector` internal (M7) tapi tidak ada lapisan node-id yang bisa dipetakan `locateNodes`; `waitForSelector` juga butuh MutationObserver (sudah ada sejak M23) — dan sejak M32 timer JS di-tick saat client menunggu, jadi elemen yang ditambah `setTimeout` kini muncul. Blocker Gate 1 CDP saat ini: **`Node.isConnected` belum ada** (M33) — `elementState` Playwright memeriksa `!element.isConnected` sebelum `computeBox` | Milestone DOM domain |
| `click` / `fill` / `type` / keyboard / mouse | Input sintetis: hit-testing (elemen di x,y), manajemen fokus, dispatch event keyboard/mouse tepercaya ke halaman — engine hanya punya listener click/input/submit (M7), tanpa jalur input sintetis | Milestone Input (`input.performActions` + hit test + fokus) |
| `page.on('request')` / `page.on('response')`, `networkidle` / `waitForLoadState('networkidle')` | Observasi network: resource loader sinkron/blocking tanpa event stream; tidak ada lifecycle request/response maupun pelacak in-flight untuk `networkidle` | Milestone Network domain |
| `browser.newContext()` | User context sungguhan: cookie jar + storage terisolasi per konteks — hari ini tepat satu `"default"` tanpa isolasi | Milestone user-context (isolasi cookie/storage) |
| `page.goBack()` / `page.goForward()` | Riwayat navigasi: engine `navigate` hanya memuat URL, tidak ada stack back/forward | Milestone riwayat navigasi |
