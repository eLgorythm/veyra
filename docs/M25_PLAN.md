# Milestone 25 — `Page.getLayoutMetrics` (CDP)

Status: DONE (2026-11-08). Implementasi + 6 tes Rust + Gate 1/2
selesai; verifikasi mandiri parent: default 572/572, real-text
592/592, no-default 572/572, paint 40/40, bidi 28/28, devtools
18/18, stub 9/9, fuzz 2000/2000 0 panic, M11 hash byte-identik.
Gate 1 MASIH MERAH di gap berikutnya (`clip is not supported` —
M26); Gate 2 HIJAU exit 0.

## 0. Kenapa milestone ini

Gate 1 M24 (Playwright `page.screenshot()` via CDP) berhenti di:

```
FAIL flow: page.screenshot: Protocol error (Page.getLayoutMetrics): Method not found
```

Itu blocker screenshot berikutnya setelah `window.addEventListener`
(M24). M25 menutup gap itu — dan hanya itu.

**Scope tegas: `Page.getLayoutMetrics` saja.** Yang sudah diaudit
berdiri TEPAT di belakangnya adalah `clip` di `Page.captureScreenshot`
(server.rs: `clip is not supported` → INVALID_PARAMS) — Playwright
SELALU mengirim `clip` di `takeScreenshot`, jadi Gate 1 sesudah M25
diharapkan MASIH MERAH di clip. Clip adalah milestone berikutnya
(M26), BUKAN bagian M25. Jangan kejar screenshot hijau di M25.

## 1. Audit — apa yang sebenarnya dibaca Playwright

Sumber: `playwright-core 1.65.0`, `lib/coreBundle.js`
(Chromium session `takeScreenshot`) + `types/protocol.d.ts`.

```js
async takeScreenshot(progress, format, documentRect, viewportRect, quality, fitsViewport, scale) {
  const { visualViewport, contentSize, cssContentSize } =
    await progress.race(this._mainFrameSession._client.send("Page.getLayoutMetrics"));
  if (!documentRect) {
    documentRect = {
      x: visualViewport.pageX + viewportRect.x,
      y: visualViewport.pageY + viewportRect.y,
      ...helper.enclosingIntSize({
        width: viewportRect.width / visualViewport.scale,
        height: viewportRect.height / visualViewport.scale
      })
    };
  }
  const clip = { ...documentRect, scale: viewportRect ? visualViewport.scale : 1 };
  if (scale === "css") {
    const deviceScaleFactor = this._mainFrameSession._metricsOverride?.deviceScaleFactor
      || contentSize.width / cssContentSize.width || 1;
    clip.scale /= deviceScaleFactor;
  }
  const result = await progress.race(this._mainFrameSession._client.send(
    "Page.captureScreenshot", { format, quality, clip, captureBeyondViewport: !fitsViewport }));
  ...
}
```

Field yang DIBACA Playwright dari respons getLayoutMetrics:

| Field | Dipakai untuk |
|---|---|
| `visualViewport.pageX`, `visualViewport.pageY` | origin clip (default screenshot: 0, 0) |
| `visualViewport.scale` | ukuran clip + `clip.scale` |
| `contentSize.width`, `cssContentSize.width` | HANYA bila `scale === "css"` (rasio = deviceScaleFactor) |

Gate memanggil `page.screenshot()` tanpa opsi → `scale` default
`"device"` → cabang `contentSize.width / cssContentSize.width`
TIDAK dieksekusi. Tapi keenam field tetap harus ADA dan jujur
(destructuring field yang hilang = `undefined`, dan `contentSize`
yang hilang akan meledak bila suatu saat ada caller `scale: "css"`).

**Alur sebelum screenshot di gate:** Playwright mengirim
`Emulation.setDeviceMetricsOverride` saat page/context dibuat
(viewport default konteks = 1280×720). Handler Veyra (server.rs:1954,
M21) memetakannya JUJUR ke `Engine::resize` — engine benar-benar
re-layout di 1280×720, `deviceScaleFactor` harus 1 (selain itu error),
`mobile: true` error. Jadi saat `getLayoutMetrics` dipanggil, viewport
engine SUDAH 1280×720, bukan 800×600. Jangan asumsikan 800×600.

## 2. Bentuk respons (CDP, dari protocol.d.ts playwright-core 1.65.0)

```ts
export type getLayoutMetricsReturnValue = {
  layoutViewport: LayoutViewport;    // DEPRECATED, device pixels
  visualViewport: VisualViewport;    // DEPRECATED, device pixels
  contentSize: DOM.Rect;             // DEPRECATED, "size of scrollable area", DP
  cssLayoutViewport: LayoutViewport; // CSS pixels
  cssVisualViewport: VisualViewport; // CSS pixels
  cssContentSize: DOM.Rect;          // "size of scrollable area", CSS pixels
}
export interface LayoutViewport {
  pageX: number; pageY: number;      // offset relatif dokumen (CSS px)
  clientWidth: number; clientHeight: number; // lebar/tinggi, tanpa scrollbar
}
export interface VisualViewport {
  offsetX: number; offsetY: number;  // offset relatif layout viewport
  pageX: number; pageY: number;      // offset relatif dokumen
  clientWidth: number; clientHeight: number;
  scale: number;                     // skala relatif ideal viewport
  zoom?: number;                     // page zoom factor (opsional)
}
DOM.Rect = { x: number; y: number; width: number; height: number; }
```

**Invarian kunci (bukan tebakan):** `deviceScaleFactor` Veyra SELALU
1 — dijamin oleh handler Emulation (nilai lain = error). Maka
device pixel == CSS pixel, dan keenam field numerik IDENTIK antara
varian deprecated dan css*. Tulis invarian ini di doc, jangan
hardcode dua set angka yang berbeda.

## 3. Sumber nilai — semua sudah ada di engine, tinggal dibaca

| Nilai | Sumber (sudah ada) | Catatan |
|---|---|---|
| Viewport (w, h) | `Engine::viewport()` (engine-api lib.rs:1185) — "Current viewport in CSS px" | Layout viewport = viewport engine. `pageX = pageY = 0`. |
| Content size | Layout tree root: `Engine::layout_tree()` (lib.rs:1247) → `LayoutTree.root: Option<LayoutNode>` (layout/tree.rs:244) | Lihat definisi di §4. |
| Scroll/zoom | TIDAK ADA di engine (no scrolling, no pinch zoom — gap tercatat M1–M24) | Semua offset 0, `scale = 1`, `zoom = 1`. Jujur, bukan ditebak. |
| deviceScaleFactor | Selalu 1 (Emulation handler) | DP == CSS px. |

**Definisi content size (kontrak):** scrollable area =
`overflow_size` root node (`LayoutNode.overflow_size`, tree.rs:87–90:
"Scrollable overflow size (content size incl. overflowing
descendants), relative to the content-box origin; at least the
content size"), dihitung nyata di `layout.rs:compute_overflow`
(layout.rs:880–905: union border box + semua descendant +
fragment, `overflow_w/h = max(union - content origin, content size)`).
`contentSize = { x: 0, y: 0, width: root.overflow_size.width,
height: root.overflow_size.height }`.

Perilaku terverifikasi dari definisi ini (uji dengan fixture,
bukan asumsi):

- Fixture gate (div 800×600, `body margin:0`, viewport 1280×720):
  html block selebar viewport → contentSize **1280×600**.
  (Bukan 800×600: block box html selebar viewport; ini sama dengan
  `documentElement.scrollWidth/scrollHeight` Chrome untuk halaman
  yang sama.)
- Div overflow 2000px lebar di viewport 1280: contentSize.width
  **2000** (overflow ikut terhitung — itu gunanya `overflow_size`).
- **Tidak ada layout tree** (belum navigasi / `about:blank` tanpa
  layout): contentSize = **viewport** (dokumen kosong mengisi
  viewport). Subagent WAJIB menguji nilai observasi untuk dokumen
  kosong dan mendokumentasikannya di eval doc — jangan klaim
  menyamai Chrome tanpa bukti.

**Tidak ada fallback ke angka palsu.** Bila layout tree `None`,
pakai viewport (definisi di atas). Bila root ada, pakai
`overflow_size`-nya. Jangan pernah mengarang angka dari viewport
untuk content yang sudah ter-layout.

## 4. Desain implementasi

### 4.1 `Engine::layout_metrics()` (baru, `veyra-engine-api`)

Metode publik baru di `Engine` (lib.rs, dekat `viewport()` /
`paint()`), mengembalikan struct kecil, mis.:

```rust
pub struct LayoutMetrics {
    pub viewport: LayoutSize,      // CSS px, dari layout_engine.viewport
    pub content_size: LayoutSize,  // CSS px, definisi §3
}
pub fn layout_metrics(&mut self) -> LayoutMetrics
```

- `&mut self`: seperti `paint()`, pastikan layout segar dulu
  (panggil jalur layout bila dirty — jangan baca tree basi;
  `paint()` sudah melakukan pola ini: `layout(w, h)` sebelum baca).
- Isi `content_size` dari `layout_tree().root` bila ada, else
  viewport. Satu tempat, satu definisi — supaya BiDi kelak bisa
  reuse tanpa duplikasi logika.
- **Jangan sentuh `veyra-dom`, `veyra-layout`, atau `veyra-css`.**
  Ini pembacaan, bukan perubahan layout.

### 4.2 Actor + command (M21 pattern)

- `EngineCommand::LayoutMetrics { target_id, reply }` di
  `veyra-engine-api` (atau tempat command didefinisikan) +
  `EngineActor::layout_metrics(target_id)` di `veyra-devtools`
  `actor.rs` (dekat `screenshot()`, actor.rs:383).
- Perintah ini READ-ONLY terhadap dokumen: tidak mengubah
  viewport, tidak memicu navigasi, tidak menjalankan JS.

### 4.3 Server CDP (`veyra-devtools` `server.rs`, dekat `Page.captureScreenshot` ~1465)

Arm baru `"Page.getLayoutMetrics"`:

- Tidak ada parameter (spec: `getLayoutMetricsParameters = {}`).
  Abaikan parameter ekstra bila ada (jangan error untuk field
  yang tidak dikenal — Playwright tidak mengirim apa-apa).
- Respons: keenam field (§2). `zoom: 1` (sertakan — field
  opsional di spec, tapi Playwright tidak membacanya; menyertakan
  1 adalah nilai jujur engine tanpa zoom).
- Semua angka adalah `f64` JSON (viewport 1280 → `1280`, bukan
  string). `pageX/pageY/offsetX/offsetY = 0`.
- Bila engine thread mati / target hilang: error pattern yang sama
  seperti `captureScreenshot` (`INVALID_REQUEST` "DevTools server
  is shutting down" / target tidak ditemukan) — jangan buat pola
  error baru.
- **Tidak ada perubahan pada `Page.captureScreenshot`.**
  `clip` tetap error, `captureBeyondViewport: true` tetap error,
  `format != png` tetap error. M25 tidak menyentuh itu.

### 4.4 Yang TIDAK dilakukan

- Tidak ada dukungan `clip` / crop (M26).
- Tidak ada format jpeg (M21 gap).
- Tidak ada `captureBeyondViewport` (butuh scrolling/stitching).
- Tidak ada perubahan BiDi (WebDriver BiDi tidak punya metode
  setara `getLayoutMetrics` — jangan mengarang satu).
- Tidak ada scrolling/zoom (gap engine, bukan M25).
- Tidak ada perubahan pada `Emulation.setDeviceMetricsOverride`.

## 5. Tes

### 5.1 Tes Rust (baru)

File baru, mis. `crates/veyra-devtools/tests/layout_metrics.rs`
(atau unit test di server bila pola itu yang dipakai M21 — ikuti
pola yang ada; jangan buat pola baru tanpa alasan):

1. **Nilai dasar:** navigasi fixture 800×600 di viewport default
   800×600 → `layoutViewport.clientWidth == 800`,
   `clientHeight == 600`, `contentSize == {0, 0, 800, 600}`,
   `visualViewport.scale == 1`, `zoom == 1`, semua offset 0,
   varian css* identik dengan varian deprecated.
2. **Resize:** `Emulation.setDeviceMetricsOverride` 1280×720
   lalu fixture yang sama → `clientWidth == 1280`,
   `contentSize == {0, 0, 1280, 600}` (lebar ikut viewport,
   tinggi ikut konten — ini tes kunci definisi §3).
3. **Overflow:** div 2000px lebar di viewport 1280 → 
   `contentSize.width == 2000`.
4. **Dokumen kosong / belum navigasi:** nilai observasi
   didokumentasikan (lihat §3); tes mengunci nilai yang
   teramati, bukan nilai yang ditebak.
5. **Tidak ada parameter:** panggil tanpa params → sukses
   (bukan error INVALID_PARAMS).
6. **Target hilang / server shutdown:** error, bukan panic
   (ikuti pola `captureScreenshot`).

Tes di level engine (`layout_metrics()` langsung) BOLEH
ditambah bila membantu, tapi tes CDP di atas yang wajib.

### 5.2 Gate 1 (PRIMER — ekspektasi berubah dari M24)

Script yang sama: `crates/veyra-devtools/tests/client/playwright-screenshot-mo.mjs`
(`chromium.connectOverCDP` → `newPage` → goto fixture lokal →
`page.screenshot()` → assert PNG magic + panjang non-trivial).

**Ekspektasi M25: MASIH MERAH, tapi error HARUS menyebut clip:**

```
FAIL flow: page.screenshot: Protocol error (Page.captureScreenshot): clip is not supported
```

(Format persisnya mengikuti pembungkus error Playwright; yang
penting: method `Page.captureScreenshot` + pesan `clip`.)
Bila error menyebut method LAIN (`getLayoutMetrics`, `Runtime.*`,
`Emulation.*`, …) → itu bug M25, bukan gap berikutnya.
Bila Gate 1 entah bagaimana HIJAU → laporkan sebagai kejutan
(bukan target), dan verifikasi PNG-nya benar-benar valid
(magic + dimensi) sebelum mengklaimnya.

### 5.3 Gate 2 (baru — smoke CDP mentah)

Script Node baru `crates/veyra-devtools/tests/client/cdp-layout-metrics.mjs`
(pola `ws` raw seperti smoke M21/M22 — modul `ws` ada di
`crates/veyra-bidi/tests/client/node_modules/`; jalankan dari
direktori itu bila perlu):

- Spawn `veyra devtools --port 0`, buka WS, `Page.enable`,
  `Page.navigate` ke fixture lokal 800×600, tunggu `Page.loadEventFired`,
  kirim `Page.getLayoutMetrics`, assert keenam field ada +
  `layoutViewport.clientWidth == 800`,
  `contentSize == {x:0, y:0, width:800, height:600}`,
  `visualViewport.scale == 1`.
- Exit 0, output JSON ringkas `{"ok":true, ...}`.

### 5.4 Gate 3 — tidak ada

Tidak ada hot path yang disentuh (pembacaan layout yang sudah
dihitung; tanpa alokasi baru yang berarti). Alasan dicatat,
bukan diukur.

## 6. Baterai penuh (§7 baseline — harus hijau semua)

- `cargo test --offline` (default): 566 + baru, 0 warning.
- `cargo test --offline --features real-text`: 586 + baru.
- `cargo test --offline --no-default-features`: 566 + baru.
- `cargo test --offline --features real-text -p veyra-paint`: 40/40.
- `cargo test --offline -p veyra-bidi`: 28/28.
- `cargo test --offline -p veyra-devtools`: 17 + baru.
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

## 7. Dokumen

- Baru: `docs/LAYOUT_METRICS_EVALUATION.md` — §1 ringkasan,
  §2 desain + definisi content size, §3 hasil Gate 1/2/3,
  §4 deviasi + batasan (scroll/zoom tidak ada, clip M26, dsf
  selalu 1), §5–§6 seperti pola M24, **§7 Verifikasi mandiri
  parent — DIKOSONGKAN untuk parent**.
- Update: `DEVTOOLS_EVALUATION.md` §3.7 (getLayoutMetrics) + §4
  (status metode Page), `COMPATIBILITY.md` (tambah baris
  `Page.getLayoutMetrics` + clip tetap merah),
  `ARCHITECTURE.md` §3.29, `ROADMAP.md` (M25 DONE),
  `ENGINE_DECISIONS.md` §34.
- `M25_PLAN.md` ini → DONE (status line di atas diperbarui
  setelah verifikasi parent, bukan oleh subagent).
- **JANGAN sentuh `~/MEMORY.md`.** Itu urusan parent.
- Jangan ubah ekspektasi tes lama tanpa komentar yang
  menjelaskan alasannya (pola M23).

## 8. Catatan untuk subagent

- Baca `docs/DEVTOOLS_EVALUATION.md` §3.6 + `M21` sebelum
  menyentuh server.rs — pola dispatch, error code, dan
  `require_target` sudah ada; ikuti, jangan ciptakan baru.
- Baca `crates/veyra-engine-api/src/lib.rs` sekitar
  `viewport()` (1185), `layout_tree()` (1247), `paint()`
  (layout-segar-dulu) sebelum menambah `layout_metrics()`.
- Angka di respons HARUS `f64` polos (1280, bukan "1280").
- Bila `layout_tree().root` adalah `None` padahal dokumen
  sudah dinavigasi — cari tahu kenapa (bukan ditebak);
  laporkan bila definisi §3 tidak bisa diterapkan apa adanya.
- Log lengkap (stdout+stderr) tiap command verifikasi ke
  `~/workspace/m25-logs/` (buat direktorinya bila belum ada).
