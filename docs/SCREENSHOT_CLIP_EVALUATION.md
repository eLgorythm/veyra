# Screenshot clip — `clip` di `Page.captureScreenshot` (M26)

## 1. Ringkasan

M26 mengimplementasi parameter `clip` di CDP
`Page.captureScreenshot`: Playwright selalu mengirim `clip` di
`takeScreenshot` — bahkan untuk screenshot default — sehingga
tanpa ini screenshot Playwright tidak pernah hijau. Sesudah M26,
Gate 1 (`playwright-screenshot-mo.mjs`) **HIJAU untuk pertama
kalinya dalam sejarah Veyra**:
`{"ok":true,"screenshotBytes":13754,"title":"Veyra MO Fixture"}`,
exit 0.

Crop-nya NYATA di level pixmap: sesudah `composite_now()`,
region irisan disalin baris demi baris ke `Pixmap` baru, lalu
`encode_png` — bukan decode/re-encode PNG, bukan mengabaikan
clip. Clip dalam DIP (CSS px); `deviceScaleFactor` selalu 1,
jadi DIP == piksel pixmap 1:1.

## 2. Desain + semantik clip

### 2.1 Jalur kode

- **Engine (`veyra-engine-api`)**: `ClipRect { x, y, width,
  height }` (integer piksel, sudah dibulatkan) + metode baru
  `composite_png_clipped(width, height, clip) ->
  Result<Option<Vec<u8>>, String>` di samping `composite_png`
  (tidak ada duplikasi jalur layout+composite). `ClipRect::
  intersect_viewport(vp_w, vp_h) -> Option<ClipRect>` adalah
  satu-satunya tempat logika irisan berada.
- **Actor (`veyra-devtools` actor.rs)**: `EngineCommand::
  Screenshot` mendapat field `clip: Option<ClipRect>`; `None`
  = perilaku lama (`composite_png`), `Some` =
  `composite_png_clipped`.
- **Server (`server.rs`)**: `parse_clip(params)` mem-parse +
  memvalidasi clip SEBELUM render; error lama `"clip is not
  supported"` DIHAPUS. `Page.captureScreenshot` selain itu
  tidak berubah.
- **BiDi tidak disentuh** — kecuali satu call site
  `actor.screenshot(target_id, None)` di
  `browsing_context_capture_screenshot` (dispatch.rs:955):
  perubahan mekanis agar tetap kompilasi, perilaku BiDi
  tidak berubah (clip BiDi tetap `unsupported operation`).

### 2.2 Semantik (kontrak)

1. **Crop nyata di level pixmap.** Sesudah `composite_now()`,
   region irisan disalin ke `Pixmap` baru seukuran irisan
   (copy per baris dari `rgba`), lalu `encode_png` pixmap
   hasil crop itu.
2. **Irisan dengan viewport** `(0, 0, vp_w, vp_h)`:
   dilakukan SEBELUM rasterisasi (di
   `composite_png_clipped`, sebelum `layout()`), jadi clip
   yang sepenuhnya di luar viewport error TANPA membuang satu
   frame. Clip sebagian di luar → crop ke irisan (perilaku
   Chrome dengan `captureBeyondViewport: false`). Clip yang
   SELURUHNYA di luar → `INVALID_PARAMS` ("clip is outside
   the viewport") — tidak ada gambar kosong yang difabrikasi.
   Irisan kedua (defensif) terhadap ukuran pixmap nyata
   sesudah composite — pixmap == viewport pada dsf 1.
3. **Koordinat pecahan**: dibulatkan ke rect integer yang
   MELINGKUPI — `ix = floor(x)`, `iy = floor(y)`,
   `iw = ceil(x+w) - ix`, `ih = ceil(y+h) - iy` (sama seperti
   helper `enclosingIntSize` Playwright). Origin negatif
   legal (overlap sebagian): origin digeser ke 0 dan extent
   dikurangi jumlah yang sama; bila bagian yang terlihat
   kosong → error "clip is outside the viewport".
4. **Validasi** → `INVALID_PARAMS` bila: `w <= 0` atau
   `h <= 0`, `x/y/w/h` NaN/infinite, `scale` NaN/infinite/
   `<= 0`, clip bukan objek, field wajib hilang. Semua
   divalidasi SEBELUM render.
5. **`scale`**: harus 1 (atau absen → default 1). Nilai lain
   → `INVALID_PARAMS` ("clip scale != 1 is not supported").
   Veyra raster 1x dan tidak punya resampling; menolak jujur
   mengikuti pola `Emulation.setDeviceMetricsOverride`
   (dsf != 1 = error, M21). Playwright selalu mengirim
   scale 1 untuk Veyra (karena `visualViewport.scale` = 1,
   M25), jadi ini tidak menghalangi gate.
6. **`captureBeyondViewport: true` → tetap error.**
   **`format != png` → tetap error.** **`quality` → tetap
   diabaikan untuk png.** **`fromSurface` /
   `optimizeForSpeed` → diterima dan diabaikan** (tidak ada
   beda surface/view, tidak ada tradeoff kecepatan encoder
   di Veyra). Ketiganya didokumentasikan sebagai
   diterima-diabaikan, bukan didukung.
7. **JSON `null` untuk clip = absen** (seperti pembacaan
   `Option` di serde): `clip: null` berperilaku seperti
   tanpa clip.

### 2.3 Catatan pixmap 1×1 (plan §7)

`composite_now()` mengembalikan `Pixmap::new(1, 1)` bila
tidak ada compositor — tetapi `composite_now()` memanggil
`ensure_compositor()` dulu, yang selalu membuat compositor,
sehingga cabang 1×1 tidak terjangkau dalam praktik. Bila
suatu saat terjangkau, irisan kedua terhadap batas pixmap
akan menyusutkan region ke 1×1 (tidak pernah membesar) —
perilaku yang jujur terhadap isi pixmap yang sebenarnya.
Tidak ada perubahan definisi yang dibutuhkan.

## 3. Tes Rust (11 baru, `crates/veyra-devtools/tests/integration.rs`)

Fixture: sama dengan gate — `body margin:0`, div 800×600
`#5B8CFF`, di dalamnya div 100×100 `#FF4136` di pojok kiri
atas, viewport default 800×600. PNG didekode dengan dev-dep
`image` 0.25; DIMENSI + WARNA PIKSEL di-assert, bukan hanya
panjang byte.

| Tes | Clip | Hasil |
|---|---|---|
| `screenshot_clip_full_viewport` | `{0,0,800,600,scale:1}` (+ varian tanpa `scale`) | 800×600, (0,0) merah, (400,300) biru |
| `screenshot_clip_red_subrect` | `{0,0,100,100}` | 100×100, SEMUA piksel merah |
| `screenshot_clip_blue_subrect` | `{100,0,100,100}` | 100×100, semua piksel biru |
| `screenshot_clip_partial_outside` | `{700,0,200,600}` | **100×600** (irisan), semua biru |
| `screenshot_clip_negative_origin` | `{x:-50,0,100,100}` | **50×100** (irisan), semua merah |
| `screenshot_clip_fully_outside` | `{900,0,100,100}` | error "clip is outside the viewport" |
| `screenshot_clip_invalid` | `width: 0`, `width: -5`, `height` hilang | ketiganya error |
| `screenshot_clip_scale_2` | `scale: 2` | error ("scale") |
| `screenshot_no_clip_unchanged` | (tanpa clip) | 800×600, perilaku M21 utuh |
| `screenshot_beyond_viewport_and_jpeg_still_error` | `captureBeyondViewport: true`, `format: "jpeg"` | keduanya tetap error |
| `screenshot_clip_fractional` | `{0.5,0.5,99.2,99.2}` | 100×100 enclosing, semua merah |

Tes sub-rect merah/biru adalah tes kunci: clip yang
diabaikan akan mengembalikan gambar 800×600 berisi piksel
biru — tes ini menangkapnya. JSON tidak bisa membawa NaN
lewat wire, jadi pemeriksaan finite di `parse_clip` tidak
diuji lewat CDP (dicatat, bukan disembunyikan).

## 4. Real-client results (Fase 3)

- **Gate 1 (PRIMER)** — Playwright `page.screenshot()`
  (`playwright-screenshot-mo.mjs`, playwright-core 1.65.0,
  `connectOverCDP`): **HIJAU, exit 0** —
  `{"ok":true,"screenshotBytes":13754,"title":"Veyra MO Fixture"}`,
  "screenshot 13754 bytes, PNG magic OK". Ini screenshot
  Playwright pertama yang hijau dalam sejarah Veyra. Clip
  yang dikirim Playwright di gate adalah viewport penuh
  `{x:0, y:0, width:1280, height:720, scale:1}` (viewport
  engine sudah 1280×720 berkat
  `Emulation.setDeviceMetricsOverride`), jadi crop-nya
  no-op di kasus gate — tetapi crop BENARAN dibuktikan
  tes Rust §3 (sub-rect merah/biru).
- **Gate 2** — smoke CDP mentah
  (`tests/client/cdp-screenshot-clip.mjs`, pola
  `cdp-layout-metrics.mjs` M25; `ws` via createRequire ke
  node_modules bidi): **HIJAU, exit 0** —
  `{"ok":true,"width":100,"height":100}` (clip 100×100 →
  IHDR 100×100 + PNG magic OK; clip di luar viewport →
  error).

## 5. Bug yang ditemukan & diperbaiki

Tidak ada bug produk yang ditemukan. Implementasi pertama
langsung lolos 11/11 tes baru + kedua gate. Tidak ada
perubahan ekspektasi tes lama. Satu-satunya perubahan di
luar jalur clip adalah call site BiDi
(`actor.screenshot(target_id, None)`) — mekanis, perilaku
BiDi tidak berubah.

## 6. Baterai penuh (§5 plan) — semua run saya sendiri

- `cargo test --offline` (default): **583/583**, exit 0,
  **0 warning** (572 + 11 baru).
- `cargo test --offline --features real-text`: **603/603**
  (592 + 11 baru). 2 baris warning = 1 warning pre-existing
  (`veyra-paint/tests/raster.rs:241` `unused_mut`).
- `cargo test --offline --no-default-features`: **583/583**.
  16 baris warning = 15 warning pre-existing helper fuzz
  `veyra-cli` (`bench.rs` / `image_fuzz.rs` /
  `resource_fuzz.rs`, dead code) + ringkasan.
- `cargo test --offline --features real-text -p veyra-paint`:
  **40/40**.
- `cargo test --offline -p veyra-bidi`: **28/28**.
- `cargo test --offline -p veyra-devtools`: **34** total
  (5 unit + 29 integration, termasuk 11 baru).
- `cargo test --offline -p veyra-js --no-default-features`:
  **9/9** (cek stub yang benar, pola M23).
- M11 hash byte-identik di ketiga run workspace
  (`m11_style_hashes_unchanged`,
  `m11_geometry_hashes_unchanged` — keduanya ok di default,
  real-text, dan no-default).
- Layout-fuzz release: **2000/2000, 0 panic** (terlambat
  644 µs #578).

## 7. Verifikasi mandiri parent (2026-11-08, run sendiri — bukan angka subagent)

Baterai penuh diulang: default **583/583** exit 0, 0 warning;
real-text **603/603**; no-default **583/583**; paint real-text
**40/40**; bidi **28/28**; devtools integration **29/29**
(termasuk 11 tes clip baru); stub `-p veyra-js
--no-default-features` **9/9**; M11 hash byte-identik (kedua tes
ok). Warning tersisa pre-existing (paint `raster.rs:241`,
helper fuzz no-default). Layout-fuzz release diulang:
**2000/2000, 0 panic** (terlambat 401 µs #68 — angka subagent
644 µs #578 adalah variansi VM, keduanya 0 panic).

Gate 1 diulang sendiri: **HIJAU, exit 0**,
`{"ok":true,"screenshotBytes":13754,"title":"Veyra MO Fixture"}`,
"PNG magic OK" — angka byte IDENTIK dengan run subagent
(13754; encoding PNG deterministik untuk fixture yang sama).
**Screenshot Playwright pertama yang hijau dalam sejarah Veyra.**
Gate 2 diulang sendiri: **HIJAU, exit 0**,
`{"ok":true,"width":100,"height":100}`.

Diverifikasi dari source: `ClipRect::intersect_viewport`
(lib.rs:240, saturating math, `None` bila kosong);
`composite_png_clipped` (lib.rs:1467) mengiris SEBELUM raster
(clip di luar → `Err`, tanpa buang frame), lalu row-copy region
ke `Pixmap` baru + `encode_png` — crop nyata di level pixmap.
`parse_clip` (server.rs:422) membulatkan enclosing (floor
origin, ceil far edge), menggeser origin negatif ke 0 dengan
menyusutkan extent, dan memvalidasi semua field SEBELUM render
(finite, w/h > 0, scale == 1). `captureScreenshot` tanpa clip
berperilaku seperti M21 (tes `no_clip_unchanged` hijau di run
parent). Catatan jujur yang ditegaskan ulang: clip yang dikirim
Playwright di Gate 1 adalah viewport penuh (no-op crop) — bukti
crop benaran adalah 11 tes Rust (warna piksel merah/biru
di-assert via `image` 0.25) + Gate 2, bukan Gate 1 saja.

## 8. Gap analysis — apa selanjutnya

Screenshot Playwright HIJAU — rantai blocker M23 → M24 →
M25 → M26 selesai: `MutationObserver` → `window.
addEventListener` → `Page.getLayoutMetrics` → `clip`.
Yang tetap merah / belum ada (bukan M26):

1. **`captureBeyondViewport: true`** — butuh scrolling/
   stitching (engine belum punya scrolling).
2. **Format jpeg/webp** — gap M21.
3. **`clip` di BiDi `browsingContext.captureScreenshot`**
   — tetap `unsupported operation` (Puppeteer BiDi
   screenshot memakai viewport penuh).
4. **Screenshot full-page** (`fullPage: true`) — butuh
   content size + scrolling/stitching.
5. **DOM/`locateNodes`, Input, network events,
   `browser.createUserContext`, navigation history** —
   milestone engine berikutnya menuju target jangka panjang
   El (kompatibilitas penuh skrip Playwright standar/umum).
