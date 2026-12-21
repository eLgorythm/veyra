# Milestone 26 — `clip` di `Page.captureScreenshot` (CDP)

Status: DONE (2026-11-08). Implementasi + 11 tes Rust + Gate 1/2
selesai; verifikasi mandiri parent: default 583/583, real-text
603/603, no-default 583/583, paint 40/40, bidi 28/28, devtools
29/29, stub 9/9, fuzz 2000/2000 0 panic, M11 hash byte-identik.
Gate 1 HIJAU (screenshot Playwright pertama), Gate 2 HIJAU.

## 0. Kenapa milestone ini

Gate 1 M25 (Playwright `page.screenshot()` via CDP) berhenti di:

```
FAIL flow: page.screenshot: Protocol error (Page.captureScreenshot): clip is not supported
```

`getLayoutMetrics` (M25) sudah lolos. Playwright SELALU mengirim
`clip` di `takeScreenshot` — bahkan untuk screenshot default —
jadi tanpa dukungan clip, screenshot Playwright tidak akan pernah
hijau. M26 menutup gap itu — dan hanya itu.

**Scope tegas: `clip` di CDP `Page.captureScreenshot` saja.**
Yang tetap di luar scope: `captureBeyondViewport: true`
(butuh scrolling/stitching — milestone terpisah),
format jpeg/webp (gap M21), `clip` di BiDi
`browsingContext.captureScreenshot` (sudah tercatat sebagai
kemampuan yang tidak dimiliki di `dispatch.rs` header — jangan
sentuh BiDi di M26), scrolling/zoom engine.

## 1. Audit — apa yang dikirim Playwright

Sumber: `playwright-core 1.65.0`, `lib/coreBundle.js`
(Chromium session `takeScreenshot`, sudah dibedah di M25) +
`types/protocol.d.ts`.

```js
const clip = { ...documentRect, scale: viewportRect ? visualViewport.scale : 1 };
const result = await progress.race(this._mainFrameSession._client.send(
  "Page.captureScreenshot", { format, quality, clip, captureBeyondViewport: !fitsViewport }));
```

Untuk screenshot default di gate (`page.screenshot()` tanpa opsi):
`documentRect` = viewport penuh, `visualViewport.scale` = 1 (Veyra
melaporkan scale 1 — M25), `fitsViewport` = true →
`captureBeyondViewport: false`, `format: "png"`, `quality`
tidak dikirim (png). Jadi clip yang tiba di gate adalah
`{x: 0, y: 0, width: 1280, height: 720, scale: 1}` — persis
viewport (viewport engine sudah 1280×720 berkat
`Emulation.setDeviceMetricsOverride` Playwright, M21/M25).
Crop-nya dalam kasus gate adalah no-op — tapi implementasinya
harus crop BENARAN, bukan mengabaikan clip (mengabaikan clip =
fake success untuk clip yang lebih kecil dari viewport).

Bentuk parameter (protocol.d.ts):

```ts
export type captureScreenshotParameters = {
  format?: "jpeg" | "png" | "webp";   // default png
  quality?: number;                    // jpeg only
  clip?: Viewport;                     // "Capture the screenshot of a given region only."
  fromSurface?: boolean;               // default true
  captureBeyondViewport?: boolean;     // default false
  optimizeForSpeed?: boolean;          // default false
}
export interface Viewport {
  x: number; y: number;                // offset, device independent pixels (dip = CSS px)
  width: number; height: number;       // ukuran rect, dip
  scale: number;                       // "Page scale factor"
}
```

## 2. Jalur screenshot saat ini (sudah ada — jangan bangun ulang)

- Server: `"Page.captureScreenshot"` di
  `crates/veyra-devtools/src/server.rs` (~1465): `format != png`
  → error; `captureBeyondViewport == true` → error;
  `clip` ada → error `"clip is not supported"` (ini yang dihapus
  M26); lalu `actor.screenshot(target_id)`.
- Actor: `EngineCommand::Screenshot { target_id, reply }`
  (actor.rs:168, handler ~588): `switch_to_tab`, lalu
  `engine.composite_png(vp.width, vp.height)`.
- Engine: `Engine::composite_png(w, h)` (engine-api lib.rs:1410,
  `#[cfg(feature = "skia")]`; stub `None` bila skia off):
  `layout(w, h)` → `composite_now()` → `encode_png(&out.pixmap)`.
  `composite_now()` (lib.rs:1393) mengembalikan `FrameOutput
  { pixmap: Pixmap, ... }` (compositor.rs:32) — pixmap tiny-skia
  ukuran viewport penuh.
- Dev-dep `image = "0.25"` SUDAH ADA di `veyra-devtools`
  (Cargo.toml, komentar: "Screenshot content test: decode the
  captured PNG and assert real rendered colors") — pakai itu
  untuk assert warna piksel di tes, jangan tambah decoder baru
  tanpa alasan.

## 3. Desain implementasi

### 3.1 Semantik clip (kontrak — tulis di eval doc)

Semua dalam DIP (CSS px); Veyra `deviceScaleFactor` selalu 1,
jadi DIP == piksel pixmap 1:1.

1. **Crop nyata di level pixmap** (bukan decode/re-encode PNG,
   bukan mengabaikan clip): sesudah `composite_now()`, salin
   region irisan ke `Pixmap` baru seukuran irisan, lalu
   `encode_png` pixmap hasil crop itu. Konfirmasi API
   tiny-skia yang dipakai dari versi yang ter-vendor
   (`Pixmap::new`, `data()`/`data_mut()`, `width()`/`height()`;
   ikuti pola yang sudah ada di `veyra-paint` bila ragu).
2. **Irisan dengan viewport** `(0, 0, vp_w, vp_h)`:
   clip yang sebagian di luar viewport → crop ke irisan
   (ini perilaku Chrome dengan `captureBeyondViewport: false`).
   Clip yang SELURUHNYA di luar viewport → error
   `INVALID_PARAMS` ("clip is outside the viewport") — jangan
   fabrikasi gambar kosong.
3. **Koordinat pecahan** (float): dibulatkan ke rect integer
   yang MELINGKUPI: `ix = floor(x)`, `iy = floor(y)`,
   `iw = ceil(x + w) - ix`, `ih = ceil(y + h) - iy`
   (sama seperti helper `enclosingIntSize` Playwright).
   Dokumentasikan pilihan ini.
4. **Validasi** → `INVALID_PARAMS` bila: `w <= 0` atau `h <= 0`,
   `x/y/w/h` NaN/infinite, `scale` NaN/infinite/`<= 0`.
   (Validasi SEBELUM render — jangan buang satu frame raster
   untuk clip yang pasti ditolak.)
5. **`scale`**: harus 1 (atau absen → default 1). Nilai lain →
   error `INVALID_PARAMS` ("clip scale != 1 is not supported").
   Alasan: Veyra raster 1x dan tidak punya resampling;
   menolak jujur mengikuti pola yang sama dengan
   `Emulation.setDeviceMetricsOverride` (dsf != 1 = error, M21).
   Playwright selalu mengirim scale 1 untuk Veyra (karena
   `visualViewport.scale` Veyra = 1 — M25), jadi ini tidak
   menghalangi gate. Skala ulang (resize) adalah pekerjaan
   milestone terpisah bila kelak dibutuhkan.
6. **`captureBeyondViewport: true` → tetap error** (tidak berubah).
   **`format != png` → tetap error** (tidak berubah).
   **`quality` → tetap diabaikan untuk png.**
   **`fromSurface` / `optimizeForSpeed` → diterima dan diabaikan**
   (tidak mengubah output di Veyra: tidak ada beda
   surface/view, tidak ada tradeoff kecepatan encoder).
   Dokumentasikan ketiganya sebagai diterima-diabaikan, bukan
   didukung.

### 3.2 Tempat kode

- **Engine (`veyra-engine-api`)**: metode baru, mis.
  `composite_png_clipped(width, height, clip: ClipRect) ->
  Option<Vec<u8>>` — atau `composite_png` dengan parameter
  `Option<ClipRect>`; pilih yang paling sedikit duplikasi
  jalur layout+composite (jangan duplikasi `composite_png`
  utuh). `ClipRect` struct kecil `{ x, y, width, height }`
  (integer piksel sesudah pembulatan §3.1.3 — pembulatan di
  server atau engine, SATU tempat, bukan dua). Ikuti pola
  `#[cfg(feature = "skia")]` yang sama: stub `None` bila skia
  off. **Jangan sentuh `veyra-dom`, `veyra-layout`,
  `veyra-css`, `veyra-paint`** (crop adalah operasi pixmap di
  engine-api, bukan perubahan paint/layout).
- **Actor (`veyra-devtools` actor.rs)**: `EngineCommand::Screenshot`
  mendapat field clip opsional (mis. `clip: Option<ClipRect>`);
  handler meneruskannya ke `composite_png_clipped` (atau
  `composite_png` tanpa clip bila `None` — perilaku lama utuh).
- **Server (`server.rs`, arm `Page.captureScreenshot`)**: parse
  `clip` (objek `x/y/width/height/scale` numerik), validasi
  §3.1.4–5, HAPUS error `"clip is not supported"`, teruskan ke
  actor. Jangan ubah error lain di arm ini.
- **BiDi: TIDAK DISENTUH.**

### 3.3 Yang TIDAK dilakukan

- Tidak ada `captureBeyondViewport` (butuh scrolling/stitching).
- Tidak ada jpeg/webp.
- Tidak ada resize skala (`scale != 1` = error, §3.1.5).
- Tidak ada perubahan BiDi.
- Tidak ada perubahan pada `getLayoutMetrics` atau
  `Emulation.setDeviceMetricsOverride`.

## 4. Tes

### 4.1 Tes Rust (baru, `crates/veyra-devtools/tests/integration.rs` — pola M25)

Fixture: yang sama dengan gate — halaman lokal
`body margin:0`, div 800×600 `#5B8CFF`, di dalamnya div
100×100 `#FF4136` di pojok kiri atas. Viewport default
800×600 (atau 1280×720 sesudah override — sebutkan di tiap
tes mana yang dipakai). Decode PNG hasil dengan dev-dep
`image` 0.25; assert DIMENSI + WARNA PIKSEL, bukan hanya
panjang byte.

1. **Clip = viewport penuh** → PNG 800×600 (atau 1280×720),
   piksel (0,0) merah `#FF4136`, piksel (400,300) biru `#5B8CFF`.
2. **Clip sub-rect** `{x:0, y:0, width:100, height:100}` →
   PNG 100×100, SEMUA piksel merah (div merah menutupi penuh).
3. **Clip sub-rect biru** `{x:100, y:0, width:100, height:100}` →
   PNG 100×100, semua piksel biru.
4. **Clip sebagian di luar** `{x:700, y:0, width:200, height:600}`
   di viewport 800×600 → PNG **100×600** (irisan), piksel biru.
5. **Clip sepenuhnya di luar** `{x:900, y:0, width:100, height:100}`
   → error (bukan PNG kosong).
6. **Clip tidak valid** → error: `width: 0`, `width: -5`,
   `x: NaN` (JSON tidak bisa membawa NaN lewat wire — uji
   validasi di level fungsi bila perlu; di level CDP uji
   `width: 0` + negatif + `height` hilang).
7. **`scale: 2`** → error (deviasi terdokumentasi §3.1.5).
8. **Tanpa clip** → perilaku lama utuh (PNG viewport penuh).
9. **`captureBeyondViewport: true`** → tetap error.
   **`format: "jpeg"`** → tetap error.
10. **Koordinat pecahan** `{x:0.5, y:0.5, width:99.2, height:99.2}` →
    PNG 100×100 (enclosing: floor 0, ceil 99.7 → 100).

### 4.2 Gate 1 (PRIMER — ekspektasi berubah dari M25)

Script yang sama: `crates/veyra-devtools/tests/client/playwright-screenshot-mo.mjs`.

**Ekspektasi M26: HIJAU, exit 0:**

```
{"ok":true,"screenshotBytes":<N>,"title":"Veyra MO Fixture"}
```

dengan N ≥ 1000 dan PNG magic OK (assert sudah ada di script).
Ini akan menjadi **screenshot Playwright pertama yang hijau**
dalam sejarah Veyra. Bila Gate 1 MASIH MERAH di method LAIN
yang bernama jelas → itu gap berikutnya, M26 tetap DONE
(clip dibuktikan tes Rust + Gate 2); JANGAN kejar gap itu di
M26. Bila merah di `captureScreenshot` dengan pesan selain
clip → itu bug M26.

### 4.3 Gate 2 (baru — smoke CDP mentah)

Script Node baru `crates/veyra-devtools/tests/client/cdp-screenshot-clip.mjs`
(pola `cdp-layout-metrics.mjs` M25; `ws` via createRequire ke
node_modules bidi):

- Spawn `veyra devtools --port 0`, WS, `Page.enable`,
  `Page.navigate` ke fixture lokal, tunggu load.
- `Page.captureScreenshot` dengan `clip {x:0, y:0, width:100,
  height:100, scale:1}` → decode base64, assert PNG magic +
  **dimensi IHDR == 100×100** (byte 16–24 big-endian — tanpa
  decoder), exit 0, output `{"ok":true, "width":100,
  "height":100, ...}`.
- Satu kasus tambahan di script yang sama: clip sepenuhnya di
  luar viewport → respons error (bukan data).

### 4.4 Gate 3 — tidak ada

Crop adalah salinan baris pixmap (memcpy region) — biayanya
trivial dibanding rasterisasi satu frame. Tidak ada hot path
baru. Alasan dicatat, bukan diukur.

## 5. Baterai penuh (§7 baseline — harus hijau semua)

- `cargo test --offline` (default): 572 + baru, 0 warning.
- `cargo test --offline --features real-text`: 592 + baru.
- `cargo test --offline --no-default-features`: 572 + baru.
- `cargo test --offline --features real-text -p veyra-paint`: 40/40.
- `cargo test --offline -p veyra-bidi`: 28/28.
- `cargo test --offline -p veyra-devtools`: 23 + baru.
- `cargo test --offline -p veyra-js --no-default-features`: 9/9
  (cek stub yang BENAR — lihat temuan M23: run workspace
  `--no-default-features` TIDAK menguji stub).
- M11 hash byte-identik (`m11_style_hashes_unchanged`,
  `m11_geometry_hashes_unchanged` — bila hash bergerak, perubahan
  SALAH, revert).
- Layout-fuzz release 2000 iterasi, 0 panic.
- Warning baru di file yang disentuh = 0 (warning pre-existing
  di `raster.rs:241` / helper fuzz / stub loader BOLEH tetap —
  catat, jangan klaim sebagai milikmu, jangan sembunyikan).

## 6. Dokumen

- Baru: `docs/SCREENSHOT_CLIP_EVALUATION.md` — §1 ringkasan,
  §2 desain + semantik clip (§3.1), §3 hasil Gate 1/2/3,
  §4 deviasi + batasan (scale != 1, captureBeyondViewport,
  BiDi clip), §5–§6 seperti pola M25, **§7 Verifikasi mandiri
  parent — DIKOSONGKAN untuk parent**.
- Update: `DEVTOOLS_EVALUATION.md` §3.8 (clip) + §4
  (status metode Page), `COMPATIBILITY.md` (baris
  `Page.captureScreenshot` + clip; Playwright screenshot),
  `ARCHITECTURE.md` §3.30, `ROADMAP.md` (M26 DONE),
  `ENGINE_DECISIONS.md` §35.
- `M26_PLAN.md` ini → DONE (status line di atas diperbarui
  setelah verifikasi parent, bukan oleh subagent).
- **JANGAN sentuh `~/MEMORY.md`.** Itu urusan parent.
- Jangan ubah ekspektasi tes lama tanpa komentar yang
  menjelaskan alasannya (pola M23).

## 7. Catatan untuk subagent

- Baca `docs/LAYOUT_METRICS_EVALUATION.md` + `M25_PLAN.md`
  sebelum menyentuh server.rs — pola dispatch, error code, dan
  `require_target` sudah ada; ikuti, jangan ciptakan baru.
- Baca `crates/veyra-engine-api/src/lib.rs` sekitar
  `composite_png` (1410), `composite_now` (1393), dan
  `encode_png` sebelum menambah metode clip. Konfirmasi API
  `Pixmap` dari tiny-skia yang ter-vendor, bukan dari ingatan.
- Validasi clip SEBELUM render (jangan buang satu frame untuk
  clip yang pasti ditolak).
- Bila `composite_now()` mengembalikan pixmap 1×1 (compositor
  belum ada — lihat `composite_now` fallback), pikirkan apa
  arti clip di situ; laporkan bila definisi §3 tidak bisa
  diterapkan apa adanya.
- Log lengkap (stdout+stderr) tiap command verifikasi ke
  `~/workspace/m26-logs/` (buat direktorinya bila belum ada).
