# M40 — touch (`page.touchscreen.tap`, `locator.tap`)

Status: **DONE — SELESAI & terverifikasi mandiri
2026-11-09.** Gate 1 `playwright-touch.mjs` HIJAU,
Gate 2 `cdp-touch.mjs` HIJAU, regresi dom-mo + stable +
click + keyboard + network hijau byte-identik, baterai
789/789 default, 809/809 real-text, 789/789 no-default,
devtools 95/95, fuzz 2000/2000, M11 hash identik.
Temuan parent (§7 eval): state JS antar-tab TIDAK
terisolasi (satu `js_runtime`, `setup_js` hanya saat
navigasi) — gap berikutnya, bukan bagian M40.

## 1. Tujuan

Playwright bisa men-tap Veyra: `page.touchscreen.tap(x, y)`
+ `locator.tap()` (dengan actionability yang sama seperti
click) + `browser.newContext({ hasTouch: true })` tidak
gagal di init + page script bisa memakai `Touch` /
`TouchEvent` / `navigator.maxTouchPoints`.

## 2. Bukti driver (playwright-core 1.65.0, diverifikasi parent)

- **`RawTouchscreenImpl.tap`** (~coreBundle.js:37630):
  dua `Input.dispatchTouchEvent` KONKUREN dalam satu
  `Promise.all` + `progress.race`, keduanya WAJIB sukses:
  `touchStart { touchPoints: [{x, y}] }` (hanya x,y —
  tanpa id/radius/force) lalu `touchEnd
  { touchPoints: [] }` (KOSONG — artinya "akhiri touch
  yang aktif"). `modifiers` dikirim sebagai mask.
- **`locator.tap()`** (~21804): `_retryPointerAction`
  `name: "tap"`, `waitForEnabled: true`, `waitAfter:
  "disabled"`, `perform: (progress, point) =>
  page.touchscreen.tap(point.x, point.y)`.
  Actionability = `checkElementStates(node, ["visible",
  "enabled", "stable", "non-inert"])` (sama seperti
  click), `DOM.scrollIntoViewIfNeeded` (no-op M27,
  terbukti), `_clickablePoint` via getContentQuads,
  `setupHitTargetInterceptor(node, "tap", hitPoint,
  trial)`. `waitAfter: "disabled"` — tap TIDAK menunggu
  sinyal navigasi (beda dengan click).
- **Interceptor tap** (injected, ~1139532):
  preliminary `expectHitTarget(hitPoint, element)`
  (M37 elementsFromPoint); tap set =
  `{"pointerdown", "pointerup", "touchstart",
  "touchend", "touchcancel"}`; listener MENGABAIKAN
  event dengan `!isTrusted &&
  !__pwTrustedSynthetic` — event sintetik Veyra tidak
  pernah mengeset `result`, jadi `stop()` mengembalikan
  `"done"`. Komputasi point: `window.TouchEvent &&
  event instanceof TouchEvent ? event.touches[0] :
  event` — TouchEvent HARUS ada supaya cabang
  `touches[0]` terpakai; di kedua cabang `clientX` /
  `clientY` dibutuhkan.
- **`Emulation.setTouchEmulationEnabled
  { enabled: true }`** — init session CR, HANYA bila
  `hasTouch: true` (~39418), dan `promises2` DI-AWAIT
  (`await Promise.all(promises2)`, :39446). **Veyra
  saat ini ERROR pada `enabled: true`** (server.rs:2807
  — "touch emulation is not supported") → konteks
  `hasTouch: true` GAGAL di init hari ini. Juga dikirim
  sesudah screenshot bila hasTouch + tidak muat (:39207).
  M40 membalik arm ini menjadi riil.
- **`Page.setTouchEmulationEnabled`** (:48740) adalah
  jalur **WebKit saja** (`_WKPage`) — Veyra tidak
  pernah melihatnya. Jangan kerjakan.
- **Injected `dispatchEvent` case `"touch"`**:
  membangun `new TouchEvent(type, eventInit)` — dipakai
  `locator.dispatchEvent('touchstart')`. Konstruktor
  TouchEvent harus ada.
- **Tidak ada** pembacaan driver atas
  `navigator.maxTouchPoints`; page yang membacanya.
  Konteks hasTouch Chrome melaporkan `1`.

## 3. Desain

### 3.1 veyra-js — `Touch` + `TouchEvent` + `navigator`

- **`Touch`** (konstruktor global, prototype mandiri —
  BUKAN Event): `new Touch({identifier, target, clientX,
  clientY, pageX, pageY, screenX, screenY, radiusX,
  radiusY, rotationAngle, force})`. `identifier` +
  `target` WAJIB (tidak ada → TypeError, spek).
  Default: `clientX/Y = pageX/Y = screenX/Y = 0`,
  `radiusX/Y = 1`, `rotationAngle = 0`, `force = 1`.
  Semua properti read-only (getter).
- **`TouchEvent`** (konstruktor global, prototype
  merantai ke `Event.prototype` — TIDAK ADA `UIEvent`,
  konsisten M38): `new TouchEvent(type, {touches,
  targetTouches, changedTouches, bubbles, cancelable,
  composed, ...})`. Default spek: `bubbles: true`,
  `cancelable: true`, `composed: true`.
  `touches` / `targetTouches` / `changedTouches`
  adalah **JS Array biasa** (deviasi tercatat, preseden
  M23: NodeList → Array) — berisi instance `Touch`.
  Entri dict polos di init DITERIMA dan dikonversi
  lewat konstruktor `Touch` (lebih longgar dari Chrome
  yang melempar — deviasi tercatat, lebih berguna).
  `altKey`/`ctrlKey`/`metaKey`/`shiftKey` diteruskan
  bila ada (default false).
- **Tipe event** `touchstart` / `touchmove` /
  `touchend` / `touchcancel` lewat SATU walk M28
  (`dispatch_event_at_node`, events.rs:64) — tidak ada
  walk kedua.
- **`BoaRuntime::dispatch_touch_event`** (baru, pola
  `dispatch_mouse_event` runtime.rs:1905): menerima
  target node + tiga daftar touch + tipe + init
  (client coords, modifiers) → bangun `TouchEvent`
  dengan `__touch_event_proto`, dispatch via walk M28,
  kembalikan `defaultPrevented: bool` (dipakai §3.2
  untuk supresi mouse kompatibel). Stub `js`-off tetap
  kompilasi (pola M23/M37).
- **`navigator`** (baru, MINIMAL dan jujur): object
  global dengan SATU properti, `maxTouchPoints`
  (getter). TIDAK ADA `userAgent` / `platform` / dll —
  jangan pernah memalsukannya. Nilai dibaca dari state
  emulasi (§3.3): `0` bila disabled, `N` bila enabled
  (default `1`).

### 3.2 Engine — dispatch + active touches + mouse kompatibel

- **`Engine::dispatch_touch_event`** (baru, pola
  `dispatch_mouse_event` lib.rs:1054): hit-test titik
  via `hit_test` M37 (dom.rs:341) untuk cari target;
  kelola **active touches** di engine
  (`HashMap<id, (TouchPoint, target_node)>`):
  - `touchStart`: titik baru → active; `touches` =
    semua active, `targetTouches` = active yang
    target-nya == target titik ini, `changedTouches` =
    titik baru. Dispatch `touchstart` di tiap target
    yang berbeda (satu titik → satu target).
  - `touchMove`: update posisi id yang cocok (id tak
    dikenal → abaikan titik itu, jangan error);
    `changedTouches` = titik yang bergerak.
  - `touchEnd`: `changedTouches` = titik yang berakhir
    (bila `touchPoints` kosong → akhiri SEMUA active —
    bentuk yang dikirim driver); `touches` = sisa
    active; hapus dari active. Dispatch `touchend`.
  - `touchCancel`: seperti end tapi tipe
    `touchcancel`, dan TIDAK PERNAH memicu mouse
    kompatibel.
- **Default titik CDP → Touch** (dipakai bila field
  absen — driver hanya kirim `{x, y}`): `id` = indeks
  titik dalam array (0 untuk tap satu titik),
  `radiusX/Y = 1`, `rotationAngle = 0`, `force = 1`.
  `pageX/Y = clientX/Y` (tanpa scrolling, tercatat),
  `screenX/Y = clientX/Y` (tanpa offset window,
  tercatat). `timestamp` param diterima + diabaikan.
- **Mouse kompatibel (perilaku Chrome, WAJIB untuk
  gate):** sesudah `touchEnd`, bila `touchstart` DAN
  `touchend` TIDAK di-cancel (`defaultPrevented ==
  false` keduanya), dispatch lewat jalur M37
  (`dispatch_mouse_event`): Moved → Pressed →
  Released (mousemove → mousedown → mouseup → click)
  di koordinat titik terakhir. Bila salah satu
  di-cancel → LEWATI mouse (supresi Chrome). Bila
  `touchstart` di-cancel, Chrome juga menekan mouse —
  aturan yang sama. `touchCancel` tidak pernah memicu
  mouse. Catatan: `pointerdown`/`pointerup` TIDAK
  disintesis (Veyra tidak punya PointerEvent —
  tercatat; interceptor mengabaikan event Veyra juga,
  jadi tidak ada dampak gate).

### 3.3 DevTools — arm `Input.dispatchTouchEvent` + balik `Emulation.setTouchEmulationEnabled`

- **Arm `Input.dispatchTouchEvent`** (riil, keluar dari
  blok unarmed server.rs:1996): param `type` wajib
  salah satu `touchStart` / `touchMove` / `touchEnd` /
  `touchCancel` (lainnya → error), `touchPoints`
  array (boleh kosong untuk end), `modifiers` diterima
  + diabaikan (tercatat). Route via actor ke engine
  (pola `DispatchMouseEvent` M37); reply `{}` apa pun
  hasil cancel-nya.
- **Balik `Emulation.setTouchEmulationEnabled`**
  (server.rs:2807): `enabled: true` kini SUKSES.
  State disimpan engine-side (pola `set_color_scheme`
  M21: `EngineCommand` baru + field engine +
  `setup_js` memasang nilai ke runtime/`navigator`).
  Param opsional `maxTouchPoints` disimpan bila ada;
  tanpa itu → `1`. `enabled: false` → `0`, reply `{}`.
  Komentar lama "Veyra has no focus model" di arm
  sebelahnya TIDAK disentuh (di luar scope).
- BiDi tidak disentuh (tanpa touch di scope ini).

## 4. Tes (baru)

- `crates/veyra-js/tests/touch_event.rs` (baru) —
  konstruktor `Touch` (wajib identifier/target,
  default radius/force), `TouchEvent` (tiga array,
  `instanceof Event`, default bubbles/cancelable true,
  dict → Touch), dispatch touchstart di node via
  runtime (listener menerima `touches[0].clientX`
  benar), `navigator.maxTouchPoints` default 0.
- `crates/veyra-engine-api/tests/touch.rs` (baru) —
  tap (touchstart + touchend + click kompatibel,
  hitung 1/1/1, koordinat benar), cancel touchstart
  menekan click, cancel touchend menekan click,
  `touchEnd` kosong mengakhiri touch, multi-point
  start/move/end, `touchCancel` tanpa click, tipe tak
  dikenal → error, emulasi on/off mengubah
  `maxTouchPoints` (0 → 1 → 0, eksplisit 5 → 5).
- `crates/veyra-devtools/tests/integration.rs` (+N) —
  `Input.dispatchTouchEvent` touchStart/touchEnd reply
  `{}`, tipe tak dikenal → error,
  `Emulation.setTouchEmulationEnabled` true/false
  reply `{}` + `maxTouchPoints` terbaca lewat
  evaluate.

## 5. Gate

- **Gate 1 — `crates/veyra-devtools/tests/client/
  playwright-touch.mjs` (BARU, pola
  `playwright-click.mjs` — server HTTP lokal di dalam
  script):**
  1. Fixture: `#btn` 200×100 (gaya eksplisit, pola
     M37) + `#out` pencatat. Listener: `touchstart` /
     `touchend` / `click` menambah counter + mencatat
     `touches[0].clientX/Y` dan `identifier`.
  2. `page.touchscreen.tap(100, 50)` (tengah tombol)
     → touchstart 1, touchend 1, click 1 (mouse
     kompatibel), koordinat (100,50).
  3. `locator('#btn').tap()` → counter naik lagi
     (touchstart 2, touchend 2, click 2).
  4. `locator('#btn2').tap()` dengan tombol disabled
     → throw "not enabled"; tombol hidden →
     "not visible".
  5. `browser.newContext({ hasTouch: true })` →
     konteks terbentuk (init tidak gagal) +
     `navigator.maxTouchPoints === 1` + tap jalan di
     sana.
  6. Tombol dengan `touchstart` preventDefault →
     tap TIDAK menghasilkan click (counter click
     tetap).
  7. `locator.dispatchEvent('touchstart')` (tanpa
     init) → listener touchstart bertambah (jalur
     konstruktor TouchEvent injected).
  Exit 0 + `{"ok":true}` bila semua lolos.
- **Gate 2 — `cdp-touch.mjs` (BARU)**: raw CDP
  `Emulation.setTouchEmulationEnabled {enabled: true}`
  → evaluate `maxTouchPoints === 1`; pasang listener
  touchstart/touchend/click via `Runtime.evaluate`;
  `Input.dispatchTouchEvent` touchStart + touchEnd →
  ketiga counter naik; `touchMove` pada touch aktif
  mengupdate; tipe tak dikenal → error;
  `{"ok":true}`.
- **Regresi**: `playwright-dom-mo.mjs` +
  `playwright-stable.mjs` + `playwright-click.mjs` +
  `playwright-keyboard.mjs` + `playwright-network.mjs`
  TIDAK DIUBAH, harus tetap hijau byte-identik.

## 6. Dokumen

- `docs/TOUCH_EVALUATION.md` (baru, §7 untuk parent).
- `DEVTOOLS_EVALUATION.md` §3.20, `ENGINE_DECISIONS.md`
  §49, `ARCHITECTURE.md` §3.44, `ROADMAP.md`,
  `COMPATIBILITY.md`.

## 7. Kriteria DONE

Gate 1 hijau + Gate 2 hijau + regresi hijau + baterai
penuh tidak turun (baseline pasca-M39: default 768,
real-text 788, no-default 768, paint 40, bidi 28,
devtools 90, stub 9, window 20, node_dispatch 12,
node_global 12, raf_rect 9, matches_closest 8,
mouse_event 10, computed_style 9, element_from_point 5,
hit_test 4, keyboard_event 8, focus 11, input_value 8,
keyboard 14, engine network 11, net 31) + fuzz
2000/2000 + M11 hash identik. TIDAK ADA klaim
kompatibilitas di luar yang dibuktikan gate.

## 8. Batasan (tercatat, bukan disembunyikan)

- TIDAK ADA `PointerEvent` (tap tidak mensintesis
  `pointerdown`/`pointerup`); TIDAK ADA gesture
  multi-touch (pinch/rotate); TIDAK ADA touch
  scrolling (Veyra tidak punya scrolling);
  `touch-action` CSS tidak dimodelkan.
- `touches` / `targetTouches` / `changedTouches`
  adalah JS Array biasa (bukan `TouchList` — tanpa
  `.item()`).
- `navigator` hanya punya `maxTouchPoints` — tidak
  ada properti lain, jangan pernah ditambah diam-diam.
- `pageX/Y == clientX/Y`, `screenX/Y == clientX/Y`
  (tanpa scrolling / offset window).
- `TouchEvent` init dict dikonversi longgar ke
  `Touch` (Chrome melempar — deviasi tercatat).
- BiDi tanpa touch; `document.createTouch`
  (deprecated) tidak ada; properti handler
  `ontouchstart` tidak ada (Veyra tidak punya properti
  `on*` secara umum).
