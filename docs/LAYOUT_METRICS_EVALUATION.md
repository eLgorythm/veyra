# `Page.getLayoutMetrics` (CDP) — Milestone 25 evaluation

Status: DIGAS El 2026-11-08 07:50 WIB (widget M24). Implementasi
oleh subagent; verifikasi mandiri oleh parent (seperti M21–M24).

## 1. Ringkasan

`Page.getLayoutMetrics` diimplementasikan penuh di CDP — keenam
field, angka nyata dari layout engine, tanpa ada yang ditebak.
Gate 1 M24 (`Protocol error (Page.getLayoutMetrics): Method not
found`) tertutup; Playwright `page.screenshot()` kini maju satu
langkah dan berhenti di gap berikutnya yang sudah bernama sejak
awal: `clip` di `Page.captureScreenshot` (`clip is not
supported`) — itu M26, bukan M25.

## 2. Desain + definisi content size

Tiga lapis, masing-masing satu tanggung jawab:

- **`Engine::layout_metrics()`** (baru, `crates/veyra-engine-api/src/lib.rs`,
  dekat `viewport()` / `paint()`) mengembalikan struct kecil
  `LayoutMetrics { viewport: LayoutSize, content_size: LayoutSize }`.
  Seperti `paint()`, ia me-layout dulu bila dirty — tidak pernah
  membaca tree basi. Read-only terhadap dokumen: tidak mengubah
  viewport, tidak memicu navigasi, tidak menjalankan JS.
- **`EngineCommand::LayoutMetrics` + `EngineActor::layout_metrics`**
  (`crates/veyra-devtools/src/actor.rs`, pola M21) — switch ke
  target dulu (pola `Screenshot`); target hilang → `Err("no such
  target: {id}")`.
- **Arm `"Page.getLayoutMetrics"`** (`crates/veyra-devtools/src/server.rs`,
  tepat setelah `Page.captureScreenshot`): tidak ada parameter
  (field ekstra diabaikan — Playwright tidak mengirim apa-apa);
  respons keenam field dengan angka `f64` polos; error mengikuti
  pola `captureScreenshot` (`INVALID_PARAMS` untuk target hilang,
  `INVALID_REQUEST` "DevTools server is shutting down" bila
  engine thread mati).

**Definisi content size (kontrak plan §3, diterapkan apa adanya):**
scrollable area = `overflow_size` root layout node
(`LayoutNode.overflow_size`, `tree.rs`: "Scrollable overflow
size (content size incl. overflowing descendants), relative to
the content-box origin; at least the content size"), dihitung
nyata di `layout.rs:compute_overflow` (union border box + semua
descendant + fragment). Bila tidak ada layout tree → viewport.

**Invarian kunci:** `deviceScaleFactor` Veyra SELALU 1 — dijamin
oleh handler Emulation (nilai lain = error). Maka device pixel
== CSS pixel, dan keenam field numerik IDENTIK antara varian
deprecated dan css*. Tidak ada dua set angka yang di-hardcode
berbeda.

**Nilai jujur untuk yang tidak dimiliki engine:** tidak ada
scrolling dan tidak ada pinch zoom (gap tercatat M1–M24) → semua
offset 0, `scale = 1`, `zoom = 1` (field opsional di spec, tapi
disertakan dengan nilai jujur). `Page.captureScreenshot` TIDAK
disentuh: `clip` tetap error, `captureBeyondViewport` tetap
error, `format != png` tetap error.

**Yang TIDAK dilakukan:** tidak ada dukungan `clip` / crop (M26),
tidak ada jpeg, tidak ada `captureBeyondViewport`, tidak ada
perubahan BiDi (WebDriver BiDi tidak punya metode setara —
jangan mengarang satu), tidak ada scrolling/zoom, tidak ada
perubahan pada `Emulation.setDeviceMetricsOverride`, tidak ada
perubahan pada `veyra-dom` / `veyra-layout` / `veyra-css`.

## 3. Tes Rust (6, `crates/veyra-devtools/tests/integration.rs`)

Semua lewat CDP mentah (raw WebSocket, pola `screenshot_content_via_raw_cdp`):

1. **`layout_metrics_basic_values`** — fixture 800×600, body
   `margin:0`, viewport default 800×600 →
   `layoutViewport = {0, 0, 800, 600}`,
   `visualViewport = {0, 0, 0, 0, 800, 600, scale 1, zoom 1}`,
   `contentSize = {0, 0, 800, 600}`, varian css* identik dengan
   varian deprecated (perbandingan `Value` persis).
2. **`layout_metrics_resize`** — tes kunci definisi §3:
   `Emulation.setDeviceMetricsOverride` 1280×720 lalu fixture
   yang sama → `clientWidth == 1280`, `clientHeight == 720`,
   `contentSize == {0, 0, 1280, 600}` (lebar ikut viewport,
   tinggi ikut konten).
3. **`layout_metrics_overflow`** — div 2000×100 di viewport
   1280×720 → `contentSize == {0, 0, 2000, 100}`. Lebar overflow
   ikut terhitung (itu gunanya `overflow_size`); tinggi 100 —
   root TIDAK meregang ke tinggi viewport.
4. **`layout_metrics_empty_document`** — tab blank startup
   (`about:blank`, dokumen kosong) → `contentSize == {0, 0, 800, 0}`,
   viewport 800×600. Nilai OBSERVASI yang dikunci, bukan tebakan:
   layout tree ADA (root html), jadi fallback "contentSize =
   viewport bila tidak ada tree" tidak terpicu — `overflow_size`
   root yang nyata adalah (800, 0): lebar 800 (blok html
   selebar viewport), tinggi 0 (tidak ada konten sama sekali).
   Tidak diklaim menyamai Chrome (tidak ada bukti ke arah itu).
5. **`layout_metrics_no_params`** — request TANPA kunci `params`
   sama sekali → sukses (bukan INVALID_PARAMS). Memakai helper
   baru `send_recv_text` (refactor kecil dari `send_recv`,
   call site lama tidak berubah).
6. **`layout_metrics_missing_target_is_an_error`** — buat tab
   kedua, attach, tutup via `Target.closeTarget`, lalu panggil
   di session tab yang sudah mati (socket masih terbuka) →
   error berisi `no such target`, bukan panic dan bukan sukses
   basi.

Helper pendukung: `fixture_server_body(body)` (refactor kecil
dari `fixture_server`, call site lama tidak berubah) dan
`get_layout_metrics` / `num` untuk assertion.

## 4. Real-client results (Fase 3)

- **Gate 1 — Playwright `page.screenshot()`** (script yang sama,
  `playwright-screenshot-mo.mjs`): MASIH MERAH, exit 1, persis
  seperti ekspektasi plan §5.2:
  `FAIL flow: page.screenshot: Protocol error (Page.captureScreenshot): clip is not supported`.
  Error menyebut `Page.captureScreenshot` + `clip` — BUKAN
  `getLayoutMetrics` lagi. Injected script kini melewati
  `new MutationObserver(...)`, semua `window.addEventListener`,
  `dispatchEvent(new CustomEvent(...))`, DAN
  `Page.getLayoutMetrics`. Gap berikutnya yang bernama: `clip`
  (M26).
- **Gate 2 — smoke CDP mentah** (baru,
  `crates/veyra-devtools/tests/client/cdp-layout-metrics.mjs`):
  HIJAU, exit 0:
  `{"ok":true,"layoutViewport":{"clientHeight":600,"clientWidth":800,"pageX":0,"pageY":0},"contentSize":{"height":600,"width":800,"x":0,"y":0},"scale":1}`.
  Spawn `veyra devtools --port 0`, `Page.enable`, navigate ke
  fixture lokal 800×600, assert keenam field ada +
  layoutViewport 800×600 + contentSize {0,0,800,600} +
  scale 1 + css* identik + satu panggilan tanpa kunci `params`.
  Modul `ws` TIDAK ada di node_modules devtools (hanya
  playwright-core) — dimuat via `createRequire` ke
  `crates/veyra-bidi/tests/client/node_modules/ws` (path relatif
  dari file script, dikomentari di script).
- **Gate 3 — tidak ada.** Tidak ada hot path yang disentuh
  (pembacaan layout yang sudah dihitung; tanpa alokasi baru yang
  berarti). Alasan dicatat, bukan diukur.

## 5. Bug yang ditemukan & diperbaiki

1. **Tes 6 pertama gagal karena asumsi yang salah, bukan bug
   produk.** Tes awal menutup tab startup lalu memanggil
   `getLayoutMetrics` — tapi `Browser::close_tab`
   (`veyra-core/src/browser.rs:170`) MENOLAK menutup tab
   terakhir (`tabs.len() <= 1` → `false`), jadi `closeTarget`
   mengembalikan `{"success": false}` dan metrik tetap sukses
   secara sah. Tes ditulis ulang: buat tab kedua dulu, attach,
   tutup tab itu, baru panggil di session-nya. Selama
   penyelidikan ini juga ditemukan bahwa `/json/list` memakai
   field `id` (ListEntry), bukan `targetId` (itu field CDP
   `TargetInfo`) — tes diperbaiki ke `id`.
2. **Tidak ada bug produk yang ditemukan.** Implementasi
   pertama langsung lolos 5 dari 6 tes; yang ke-6 gagal karena
   (1) di atas. Tidak ada perubahan ekspektasi tes lama.

## 6. Baterai penuh (§6 plan) — semua run saya sendiri

- `cargo test --offline` (default): **572/572**, exit 0,
  **0 warning** (566 + 6 baru).
- `cargo test --offline --features real-text`: **592/592**
  (586 + 6 baru). 2 baris warning = 1 warning pre-existing
  (`veyra-paint/tests/raster.rs:241` `unused_mut`).
- `cargo test --offline --no-default-features`: **572/572**.
  16 baris warning = 15 warning pre-existing helper fuzz
  `veyra-cli` (`bench.rs` / `image_fuzz.rs` /
  `resource_fuzz.rs`, dead code) + ringkasan.
- `cargo test --offline --features real-text -p veyra-paint`:
  **40/40**.
- `cargo test --offline -p veyra-bidi`: **28/28**.
- `cargo test --offline -p veyra-devtools`: **23** total
  (5 unit + 18 integration, termasuk 6 baru).
- `cargo test --offline -p veyra-js --no-default-features`:
  **9/9** (cek stub yang benar, pola M23).
- M11 hash byte-identik di ketiga run workspace
  (`m11_style_hashes_unchanged`,
  `m11_geometry_hashes_unchanged` — keduanya ok di default,
  real-text, dan no-default).
- Layout-fuzz release: **2000/2000, 0 panic**
  (terlambat 386 µs #1430).
- Warning baru di file yang disentuh = 0.

Catatan proses: satu run rantai baterai terpotong di tengah
(`bidi.txt` hanya berisi baris `Compiling`, `stub.txt` tidak
terbentuk) — pengiriman runtime belakangan mengonfirmasi rantai
itu dimatikan SIGTERM (`subprocess.sigterm`, 541 detik), bukan
kegagalan tes; kedua command diulang sendiri dan hijau (bidi
28/28, stub 9/9). Angka di atas adalah hasil run ulang
tersebut.

Log lengkap tiap command: `~/workspace/m25-logs/`
(`default.txt`, `realtext.txt`, `nodefault.txt`, `paint.txt`,
`bidi.txt`, `stub.txt`, `devtools.txt`, `gate1.txt`,
`gate2.txt`, `fuzz.txt`).

## 7. Verifikasi mandiri parent (2026-11-08, run sendiri — bukan angka subagent)

Baterai penuh diulang: default **572/572** exit 0, 0 warning;
real-text **592/592**; no-default **572/572**; paint real-text
**40/40**; bidi **28/28**; devtools integration **18/18**
(termasuk 6 tes layout_metrics baru); stub `-p veyra-js
--no-default-features` **9/9**; M11 hash byte-identik (kedua tes
ok). Warning tersisa pre-existing (paint `raster.rs:241`,
helper fuzz no-default). Layout-fuzz release diulang:
**2000/2000, 0 panic** (terlambat 362 µs #1381 — angka subagent
386 µs #1430 adalah variansi VM, keduanya 0 panic).

Gate 1 diulang sendiri: RED, exit 1,
`FAIL flow: page.screenshot: Protocol error (Page.captureScreenshot):
clip is not supported` — persis ekspektasi plan, bukan lagi
`getLayoutMetrics`. Gate 2 diulang sendiri: HIJAU, exit 0, JSON
identik dengan laporan subagent (`layoutViewport 800×600`,
`contentSize 800×600`, `scale: 1`). Catatan: run pertama Gate 2
gagal exit 1 karena parent salah path skrip (`MODULE_NOT_FOUND`)
— bukan kegagalan gate; run ulang dengan path benar hijau.

Diverifikasi dari source: `Engine::layout_metrics()`
(lib.rs:1213) layout dulu bila dirty (pola `paint()`), lalu
`content_size = root.overflow_size`, fallback viewport bila
tidak ada tree — sesuai kontrak plan §3. Arm server (server.rs:1519)
mengembalikan keenam field, `zoom: 1`, offset 0, scale 1, angka
`f64` polos. `captureScreenshot` TIDAK disentuh (clip tetap
error). File yang berubah di jendela M25 (07:50–08:15 WIB) hanya
`engine-api/lib.rs` + `devtools/{actor,server}.rs` +
`devtools/tests/integration.rs` — `veyra-dom`/`veyra-layout`/
`veyra-css` tidak tersentuh (file-file yang tampak "berubah hari
ini" di kedua crate itu berasal dari kerja M21/M22 00:50–02:23
WIB, bukan M25). Tes dokumen kosong mendokumentasikan nilai
observasi `{0,0,800,0}` dengan komentar eksplisit "tidak diklaim
sama dengan Chrome" — penanganan yang benar.

## 8. Gap analysis — apa selanjutnya

Urutan blocker Playwright screenshot sesudah M25:

1. **`clip` di `Page.captureScreenshot`** (CDP) — gap bernama
   berikutnya (M26). Playwright SELALU mengirim `clip` di
   `takeScreenshot` (dengan `scale`, dan `captureBeyondViewport:
   true` bila `fitsViewport` false). M26 butuh: crop raster ke
   rect clip + `scale` + (untuk full-page) stitching di luar
   viewport — yang terakhir butuh scrolling, yang tidak dimiliki
   engine.
2. **`document.createTreeWalker` / `NodeFilter`** — dipakai
   snapshotter Playwright sesudah screenshot jalan.
3. **Input** (click/fill/type/keyboard/mouse) — untuk interaksi
   Playwright yang sebenarnya, bukan hanya screenshot.
4. Tetap merah: DOM/Network/Input/Fetch/Accessibility domains,
   `Runtime.getProperties`, object previews, real isolated
   worlds, screenshot jpeg, `captureBeyondViewport`, downloads,
   auth token, TLS.
