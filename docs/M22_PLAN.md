# M22 — WebDriver BiDi Server — PLAN

Status: DONE (2026-11-08, diverifikasi independen — `cargo test -p veyra-bidi` 28/28, baterai penuh 506/506 default, 526/526 real-text, fuzz 2000 0 panic; Puppeteer + raw-WS hijau). El: "Gas BiDi" 04:11 WIB (+ tambah Puppeteer yang sudah mendukung BiDi; Playwright tetap target via jalur BiDi).
CDP (M21) tetap BEKU — tidak dihapus, tidak dikembangkan.

## 0. Keputusan yang sudah dibuat (bukan untuk dinegosiasi ulang)

- Protokol: **WebDriver BiDi (W3C Working Draft)** — bukan CDP. Alasan El: spek jelas &
  terstruktur; browser-agnostic → pemetaan ke struktur Rust Veyra lebih natural
  (CDP terikat model tab/memori Chromium — M21 mesti emulasi `frame id == target id`,
  `createIsolatedWorld` palsu); pesan JSON lebih bersih. Klaim efisiensi memori
  dari protokol DINILAI LEMAH — protokol bukan bottleneck memori Veyra.
- **CDP tetap ada dan beku di M21.** Jangan hapus crate `veyra-devtools`, jangan ubah
  perilaku CDP, jangan kejar konformansi CDP lagi. Alasan: BiDi belum terbukti buat
  Veyra; CDP adalah satu-satunya jalur automation yang jalan hari ini.
- **Actor reuse (fakta audit 04:11 WIB):** `EngineActor` di `veyra-devtools/src/actor.rs`
  adalah facade lengkap yang protocol-agnostic dan publik: `start`, `events()`,
  `get_version`, `list_targets`, `get_target`, `create_target`, `close_target`,
  `navigate`, `reload`, `evaluate`, `call_function_on`, `screenshot`, `bring_to_front`,
  `add_init_script`, `remove_init_script`, `resize`, `set_color_scheme`,
  `set_reduced_motion`, `ping`. Server BiDi adalah front-end tipis di atas actor
  YANG SAMA — jangan tulis engine thread baru, jangan duplikasi logika engine.
- **Puppeteer KEMBALI sebagai target test** (dicabut dari CDP di M21 03:33 WIB karena
  Playwright dominan — keputusan itu BERLAKU UNTUK CDP SAJA). Alasan kembali:
  Puppeteer dukung BiDi sejak v23, default buat Firefox di v24+, dan punya API
  connect eksplisit ke endpoint BiDi arbitrer: `puppeteer.connect({ browserWSEndpoint,
  protocol: 'webDriverBiDi' })` (terverifikasi dari referensi Puppeteer 25.12.0).
  Buat BiDi, Puppeteer adalah gate yang PALING MUDAH — kebalikan dari M21.
- **Playwright tetap target, dengan status TERBUKA.** Fakta terverifikasi: Playwright
  punya driver sendiri (proses driver `playwright-core` yang ngomong CDP/BiDi
  langsung ke browser — tanpa chromedriver/geckodriver; beda dari Selenium) dan
  BISA pakai BiDi via jalur Firefox (`moz-firefox*` channels, eksperimental).
  TAPI: tidak ada `connectOverBiDi` setara `connectOverCDP` yang terdokumentasi.
  Cara attach Playwright ke endpoint BiDi arbitrer HARUS dibuktikan Fase 0 —
  bukan diasumsikan. Kalau ternyata tidak bisa, itu GAP TERCATAT, bukan alasan
  mengganti gate secara diam-diam (lihat Fase 3).

## 1. Audit (sudah dilakukan 04:11 WIB — jangan diulang, verifikasi saja)

- Node v24.22.1 + npm 10.9.4 tersedia (terbukti M21). `playwright-core` 1.65.0 sudah
  terinstal di `crates/veyra-devtools/tests/client/node_modules/` (M21) — pakai ulang.
- `puppeteer-core` 25.16.0 di-pin di M21 Fase 0 lalu DIHAPUS dari `package.json` M21
  (keputusan El 03:33 WIB, CDP-only). M22 menginstal ULANG `puppeteer-core` (pin
  exact versi yang terinstal, disiplin yang sama seperti M21) — kali ini sebagai
  target test BiDi.
- `tokio-tungstenite` 0.28.0 sudah di lockfile (M21) — transport WS dipakai ulang.
- Engine surface yang dibutuhkan SUDAH ADA dari M21: `Engine::evaluate_js`,
  `evaluate_js_awaited`, `call_function_on`, `add_init_script` / `remove_init_script`,
  `viewport()`, `set_color_scheme`, `set_reduced_motion`, `CoreBrowser` tabs.
  `script.addPreloadScript` BiDi memetakan ke `Engine::add_init_script` yang NYATA
  (beda dari `createIsolatedWorld` CDP yang palsu — jangan ulangi pola itu).
- CLI hand-rolled arg parsing (`match` pada `args.first()`) — `veyra bidi` mengikuti
  pola yang sama seperti `veyra devtools`.

## 2. Scope M22 — server WebDriver BiDi

### 2.1 Crate baru `veyra-bidi`

- `crates/veyra-bidi/`: `protocol.rs` (serde types tulisan tangan per modul yang
  diimplementasi — spec W3C adalah REFERENSI, bukan kode yang disalin),
  `server.rs` (WS + HTTP minimal bila perlu), `session.rs` (manajemen sesi),
  `dispatch.rs` (method → actor), `lib.rs`.
- Dependensi: `veyra-devtools` (HANYA untuk `EngineActor` + tipe actor — jangan
  depend ke server/dispatch CDP), `tokio`, `tokio-tungstenite`, `serde`,
  `serde_json`. JANGAN tambah dep baru tanpa mencatat alasannya di evaluasi.
- Bentuk pesan BiDi (jangan tertukar dengan CDP): request `{id, method, params}`,
  sukses `{type: "success", id, result}`, error `{type: "error", id, error, message}`,
  event `{type: "event", method, params}`. Satu koneksi WS = satu sesi.

### 2.2 Endpoint & CLI

- `veyra bidi [--port 9223]` — default port **9223** (beda dari CDP 9222 supaya
  keduanya bisa jalan bersamaan). Bind **127.0.0.1 saja** (loopback-only, opt-in;
  tidak ada listener saat mati). Satu blank page target (`about:blank`).
  Cetak WS URL saat start, blokir sampai Ctrl-C atau `browser.close`.
- WS endpoint adalah root pada port BiDi (`ws://127.0.0.1:9223/`). TIDAK ada
  endpoint HTTP `/json/version` / `/json/list` untuk BiDi (itu pola CDP —
  jangan bawa ke sini kecuali klien nyata di Fase 0 terbukti membutuhkannya;
  kalau begitu, catat sebagai penyimpangan).
- Keamanan (tetap): loopback-only + opt-in adalah kontrol spek. Tanpa auth token
  di M22 (follow-up tercatat, sama seperti M21).

### 2.3 Modul yang diimplementasi (floor — log Fase 0 adalah otoritas)

- **session**: `new` (terima capabilities, kembalikan `sessionId` nyata),
  `status`, `subscribe`, `unsubscribe`, `end`.
- **browsingContext**: `create` (type `tab`), `navigate`, `getTree` (jujur:
  satu konteks per tab; tidak ada frame dokumen terpisah — sama seperti
  `getFrameTree` M21), `close`, `captureScreenshot` (PNG-only via
  composite/paint_png base64 — `jpeg` → error, jangan diam-diam kirim PNG),
  `reload`, `activate`.
- **script**: `evaluate` (via `Engine::evaluate_js`; mapping RemoteObject jujur
  seperti M21: primitif → type+value; undefined/null → type+subtype; object →
  type "object" + description, TANPA `value`/`preview` yang difabrikasi;
  throwing expression → error BiDi, bukan transport error),
  `callFunction`, `addPreloadScript` (NYATA via `Engine::add_init_script`),
  `removePreloadScript`, `getRealms`.
- **browser**: `close` (graceful server shutdown).
- **log**: event `log.entryAdded` — tersambung dari `console_logs` engine
  (seperti `consoleAPICalled` M21 — tanpa polling).
- **Events**: `browsingContext.contextCreated` / `contextDestroyed`,
  `browsingContext.load` + `browsingContext.domContentLoaded` (fire SETELAH
  respons navigate — urutan jujur engine sinkron, seperti M21),
  `script.realmCreated` / `realmDestroyed`.
- **Yang lain → error BiDi `unknown method`**, jangan pernah fake success.
  Secara khusus TIDAK di M22: `network.*` (selain subscribe-accept bila klien
  memaksa), `input.performActions`, `storage.*`, `browsingContext.locateNodes`
  (butuh DOM domain), `browsingContext.print`, `browsingContext.setViewport`
  (kecuali bila log Fase 0 menunjukkan klien membutuhkannya — lalu implementasi
  nyata via `Engine::resize`, bukan vakum).

### 2.4 Enabling work (hanya bila dibutuhkan — jangan spekulasi)

- Tidak ada enabling work engine yang diketahui dibutuhkan. `Engine::evaluate_js`,
  `add_init_script`, tabs, screenshot semuanya sudah ada dari M21. Kalau Fase 0
  menunjukkan kebutuhan baru, catat dulu di evaluasi sebelum membangun.

## 3. Fase-fase

### Fase 0 (WAJIB, literal — log adalah otoritas scope)

- Bangun **stub BiDi WS server** (log-only): terima koneksi, log setiap command
  yang dikirim klien nyata, jawab error standar (`unknown method`) untuk semua
  method. Stub TIDAK boleh menjawab sukses palsu.
- Jalankan DUA klien nyata melawan stub:
  1. **Puppeteer** (`puppeteer-core`, `connect({ browserWSEndpoint:
     'ws://127.0.0.1:<port>/', protocol: 'webDriverBiDi' })` → newPage → goto
     fixture lokal → `evaluate('1+1')` → screenshot → close).
  2. **Playwright** — TUGAS FASE 0 ADALAH MENEMUKAN CARANYA. Kandidat yang harus
     diperiksa (berurutan): (a) opsi connect/internal `bidi` di `playwright-core`
     1.65.0 yang terinstal (grep `node_modules/playwright-core` untuk jalur
     koneksi BiDi); (b) `firefox.launch({ channel: 'moz-firefox', ... })` dengan
     executable yang diarahkan ke Veyra (kemungkinan kecil berhasil — catat
     hasilnya apa adanya); (c) bila tidak ada jalur attach yang ditemukan,
     CATAT SEBAGAI GAP: Playwright tidak bisa attach ke endpoint BiDi arbitrer
     di versi ini — gate Fase 3 menjadi Puppeteer + raw-WS BiDi client tulisan
     tangan (lihat Fase 3). JANGAN klaim Playwright terhubung bila tidak.
- Log Fase 0 MENDEFINISIKAN method set minimum. Daftar modul §2.3 adalah floor;
  log adalah otoritas. Simpan log mentah + ringkasan urutan method di
  `docs/BIDI_EVALUATION.md` §2 (seperti `DEVTOOLS_EVALUATION.md` §2 M21).

### Fase 1 — server + dispatch + sesi

- Implementasi crate sesuai §2.1–§2.3. Session management: `session.new`
  membuat sesi (satu sesi per koneksi WS); command tanpa sesi yang valid →
  error `invalid session id`; `session.subscribe` mengatur langganan event
  per sesi (event yang tidak disubscribe JANGAN dikirim — itu bagian dari spek,
  bukan optimasi).
- Engine actor dipakai ulang mentah-mentah (§0). Command dieksekusi SERIAL
  (engine sinkron — sama seperti M21).

### Fase 2 — CLI + wiring

- `veyra bidi [--port 9223]` mengikuti pola `veyra devtools` (arg parsing
  hand-rolled; hanya `--port` yang didukung; arg tak dikenal ditolak).
  Help text diperbarui. Satu blank page; Ctrl-C atau `browser.close` berhenti.

### Fase 3 — integration test klien nyata (gate)

- **Puppeteer (gate UTAMA):** `puppeteer-test-bidi.mjs` — connect webDriverBiDi
  → newPage → goto fixture lokal (tiny Node http server) → `evaluate('1+1')`
  === 2 + `document.title` === fixture title → screenshot PNG magic + panjang
  non-trivial; exit 0. Screenshot CONTENT diverifikasi di Rust (test
  `screenshot_content_via_raw_bidi` di `tests/integration.rs`: PNG didekode
  via crate `image`, >1 warna + warna fixture ada — sama seperti M21).
- **Playwright (gate BERSYARAT):** hanya bila Fase 0 menemukan jalur attach.
  Bila ya: `playwright-test-bidi.mjs` dengan alur yang sama (connect → newPage
  → goto → evaluate → title). Bila TIDAK: gate kedua adalah **raw-WS BiDi
  client** tulisan tangan (Node, tanpa lib klien) yang menjalankan alur dasar
  yang sama langsung di atas protokol — dan ketidakmampuan Playwright attach
  dicatat sebagai gap di evaluasi. JANGAN presentasikan raw client sebagai
  tes Playwright.
- `node_modules/` TIDAK di-commit / di-ship.

## 4. Rust tests (wajib)

- Dispatch: method tak dikenal → error `unknown method` (bukan sukses palsu).
- `session.new` shape (sessionId nyata, capabilities gema yang jujur).
- Session routing: command dengan session id tak dikenal → error.
- Loopback-only bind (assert `local_addr().ip().is_loopback()`).
- Pesan WS malformed → error + koneksi tetap hidup.
- `browser.close` mematikan server.
- `script.evaluate` mapping (primitif / undefined / null / object / throwing).
- `session.subscribe` gating: event yang tidak disubscribe tidak dikirim.

## 5. Baterai verifikasi (independen, oleh Itzli — bukan subagent)

- Standar: default **478+baru**, real-text **498+baru**, no-default **171+**,
  real-text paint **40**, **0 warning** di semua build.
- `cargo test -p veyra-bidi` hijau.
- Tes integrasi Node (Puppeteer hijau; Playwright hijau ATAU gap tercatat +
  raw-WS client hijau).
- `veyra layout-fuzz --iterations 2000` (release) 0 panic.
- Smoke manual: start `veyra bidi`, raw WS `session.new` → `browsingContext.navigate`
  → `script.evaluate`, cek listener loopback-only (ss) + IP luar ditolak.
- M11 hashes byte-identik (bagian dari suite default — bila bergerak, revert).

## 6. Dokumen

- BARU `docs/BIDI_EVALUATION.md` (desain + log handshake Fase 0 + tabel cakupan
  method implemented / unknown-method / follow-up + hasil klien nyata +
  latensi terukur: startup server ms, evaluate round-trip median ms,
  screenshot round-trip median ms — median 7).
- `docs/BENCHMARKS.md` (seksi latensi M22), `docs/ARCHITECTURE.md`,
  `docs/ROADMAP.md` (M22 done; BiDi jadi jalur automation utama),
  `docs/ENGINE_DECISIONS.md` §31, `docs/COMPATIBILITY.md` (baris BiDi),
  `docs/M22_PLAN.md` → DONE.
- Catat JELAS di evaluasi: CDP tetap beku di M21 (bukan dihapus, bukan
  dikembangkan); Puppeteer kembali sebagai target BiDi (bukan CDP).

## 7. Di luar scope (catat, jangan bangun)

- Domain network/input/storage, `browsingContext.locateNodes` (DOM),
  `browsingContext.print`, intercept network, user contexts,
  `script.evaluate` dengan `awaitPromise` di luar yang Boa dukung,
  serialisasi object `returnByValue: true` untuk object, auth token, TLS di
  port BiDi, flag `--url`, headless shell, target multi-proses, kompresi WS.
- Konformansi BiDi penuh TIDAK diklaim (Working Draft — target bergerak;
  yang diklaim hanya tabel cakupan + tes klien nyata).
- JANGAN ubah perilaku CDP M21 dalam bentuk apa pun.
