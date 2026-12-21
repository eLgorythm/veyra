# M37 — Full click (Input domain + getComputedStyle/checkVisibility + elementFromPoint)

Status: DONE (2026-11-09, diverifikasi mandiri parent).
DIGAS El 2026-11-09 02:14 WIB. Gate 1 click HIJAU
(`playwright-click.mjs` exit 0, `{"ok":true,"count":"5"}` —
locator.click, mouse.click, dblclick, inner.click, hover,
disabled → "not enabled", hidden → "not visible"); Gate 2
hijau; regresi hijau byte-identik.

## 1. Tujuan

`locator('#btn').click()` Playwright hijau end-to-end lewat
CDP: actionability → scroll → clickable point → hit-target
interceptor → `Input.dispatchMouseEvent` → DOM mouse events
nyata di elemen yang benar. Juga `page.mouse.click(x, y)`
langsung, `dblclick`, `hover`, dan dua negative gate
(disabled → "not enabled", display:none → "not visible").

## 2. Bukti driver (playwright-core 1.65.0, diverifikasi parent)

`ElementHandle._retryPointerAction` → `_performPointerAction`
(coreBundle.js:21630–21767):

1. `checkElementStates(node, ["visible","enabled","stable",
   "non-inert"])` — "stable" = M35/M36 (done). "visible" =
   `elementState` → `isElementVisible` → `computeBox`:
   `getElementComputedStyle` mengembalikan `undefined` bila
   `ownerDocument.defaultView` falsy → `{visible: true}`
   tanpa memeriksa rect. "enabled" = `getAriaDisabled` →
   `isNativelyDisabled`: tag BUTTON/INPUT/SELECT/TEXTAREA/
   OPTION/OPTGROUP + `hasAttribute("disabled")` (Veyra SUDAH
   punya) atau `closest("OPTGROUP[DISABLED]")` (M36 done) atau
   `closest("FIELDSET[DISABLED]")` + `querySelector(":scope >
   LEGEND")` + `legend.contains(el)` — dua terakhir TIDAK
   ADA di Veyra (`:scope`, `Node.contains`): HANYA kena bila
   elemen di dalam `<fieldset disabled>` — dicatat sebagai
   gap (§8), fixture gate menghindarinya.
   "non-inert" = `isElementInert`: walk `parentElement`
   + `hasAttribute("inert")` — Veyra SUDAH punya keduanya.
2. `DOM.scrollIntoViewIfNeeded` — **SUDAH ADA** (M27,
   server.rs:1959, dom.rs:564, honest no-op + error string
   persis). TIDAK ADA kerja di sini; cukup dibuktikan tes.
3. `_clickablePoint` — `DOM.getContentQuads` + viewport
   (M27/M25, done).
4. `_checkFrameIsHitTarget` — untuk main frame langsung
   return `{framePoint: point}` (tidak ada frame parent).
   TIDAK ADA kerja.
5. `injected.setupHitTargetInterceptor(node, "mouse",
   hitPoint, trial)` — **GERBANG UTAMA**. Preliminary
   `expectHitTarget(hitPoint, element)` memanggil:
   - `document.elementsFromPoint(x, y)` dan
     `document.elementFromPoint(x, y)` — **TIDAK ADA**,
     harus dibangun (hit-test via geometry_map M35).
   - `this.window.getComputedStyle(singleElement).display`
     (bila keduanya sepakat, kasus normal) — **TIDAK ADA**,
     harus dibangun.
   - Listener-nya mengabaikan event non-trusted TANPA
     marker (`!event.isTrusted && !event.__pwTrustedSynthetic`
     → return): event sintetis Veyra TIDAK PERLU pura-pura
     trusted — interceptor return `"done"`. JANGAN memalsukan
     `isTrusted` (itu bohong; event konstruktor memang
     untrusted per spec).
6. `action.perform` → `page.mouse.click` → `RawMouseImpl`
   `Input.dispatchMouseEvent`: `mouseMoved` (forClick),
   `mousePressed` + `mouseReleased` per `clickCount`
   (tanpa delay dikirim sebagai promise konkuren — urutan
   wire tetap move, down, up). `dblclick` = loop cc 1..2.

**JEBAKAN M35 — SEKARANG TERBUKTI DARI SOURCE DRIVER,
BUKAN DUGAAN.** `computeElementStyleVisibilityVisible`:
`style = getElementComputedStyle(element)`; `if (!style)
return true; if (!element.checkVisibility() && ...) return
false; if (style.visibility !== "visible") return false`.
`getElementComputedStyle` mengembalikan style nyata HANYA
bila `ownerDocument.defaultView` ada. Jadi: menambahkan
`document.defaultView` TANPA `checkVisibility` akan
MERUSAK jalur visible (throw di dalam injected evaluation).
**Ketiganya harus mendarat bersamaan: `window.getComputed-
Style` + `document.defaultView` + `Element.checkVisibility`.**
Tidak boleh satu pun sendiri.

## 3. Desain

### 3.1 JS — `crates/veyra-js/src/bindings.rs` (+ `runtime.rs`)

- **`MouseEvent`**: konstruktor `new MouseEvent(type, init)`
  + prototype di atas `Event` (M24): `clientX/clientY`,
  `screenX/screenY` (= client bila tak diberi), `button`,
  `buttons`, `detail` (= clickCount, default 0), `related-
  Target` (default null). `bubbles`/`cancelable` dari init
  (default false — Chrome default mouse: bubbles true HANYA
  bila init menyebutnya; init dari host selalu menyebut).
  `instanceof Event` harus true.
- **`window.getComputedStyle(element, pseudo?)`**:
  snapshot (BUKAN live — deviasi tercatat, sama seperti
  `attributes` M29) dari hook style baru di `HostState`
  (pola `layout_hook` M35): `StyleHook = Rc<dyn Fn(&NodeRef)
  -> Option<ComputedStyle>>` — engine memasang
  `Engine::computed_style_for` (lib.rs:862) langsung sebagai
  hook di `setup_js`, di samping layout hook. Properti yang
  dibaca driver: `display`, `visibility`, `cursor`,
  `transform`, `opacity`, `border-left-width`,
  `border-top-width` (kebab-case via `getPropertyValue`,
  camelCase sebagai accessor). `getPropertyValue(name)`:
  serialisasi `CssValue` via helper yang SUDAH ADA
  (`style_keyword` di layout/build.rs:27 untuk keyword;
  length → `"10px"` dst). Properti yang tidak dimodelkan →
  `""` (jujur, bukan ditebak). `pseudo` non-null/non-"" →
  deklarasi KOSONG (Veyra tidak menghitung pseudo style;
  deviasi tercatat — JANGAN mengembalikan style elemen).
  Argumen bukan elemen → TypeError.
- **`document.defaultView`**: getter read-only di
  Document → window yang sama (`window === document.
  defaultView` harus true).
- **`Element.checkVisibility(options?)`**: walk diri +
  ancestors via style hook. Default (tanpa argumen):
  `false` bila ada `display: none` (atau `content-
  visibility` bila engine mendukungnya — bila tidak,
  catat). `options.checkVisibilityCSS: true` → tambah
  `visibility: hidden/collapse` → false. `options.
  checkOpacity: true` → tambah `opacity: "0"` → false.
- **`document.elementFromPoint(x, y)` /
  `document.elementsFromPoint(x, y)`**: via hook hit-test
  baru dari engine (lihat §3.2). `elementFromPoint` =
  pertama dari `elementsFromPoint`, atau `null` bila kosong.
  Koordinat non-finite → `null`/`[]` (bukan throw; Chrome
  mengembalikan null untuk titik di luar viewport).
- **`BoaRuntime::dispatch_mouse_event(node, type, init)`**
  (host-side, baru): bangun `MouseEvent` lewat konstruktor
  bindings, lalu `dispatch_event_at_node` (events.rs:70 —
  menerima event yang SUDAH dibangun; JANGAN menulis
  propagation walk kedua). Init: `bubbles: true`,
  `cancelable: true`, `composed: true`, `clientX/Y`,
  `button`, `buttons`, `detail`.

### 3.2 Engine — `crates/veyra-engine-api`

- **Hit-test** (`dom.rs`, dekat `refresh_geometry_map`
  M35): `element_from_point(x, y) -> Option<NodeRef>` +
  `elements_from_point(x, y) -> Vec<NodeRef>`. Algoritma:
  DFS dari document root di atas `geometry_map` (refresh
  dulu bila layout kotor — pakai pola `layout_before_js`
  lib.rs:648); kandidat = elemen yang border-box-nya
  memuat titik; rect ber-area-nol dikecualikan; pemenang =
  yang TERDALAM, seri → yang TERAKHIR dalam urutan dokumen
  (aproksimasi paint order untuk konten non-positioned —
  deviasi tercatat). Hanya elemen (text node tidak pernah
  jadi target).
- **`Engine::dispatch_mouse_event(kind, x, y, button,
  buttons, click_count)`**: refresh layout → hit-test →
  bila ada target, dispatch via runtime SESUAI `kind`:
  - `mouseMoved` → SATU `mousemove` di target.
  - `mousePressed` → SATU `mousedown` di target.
  - `mouseReleased` → `mouseup` lalu `click` di target;
    bila `click_count >= 2` → tambah `dblclick` sesudah
    `click` (perilaku Chrome untuk press/release kedua).
  - Titik tanpa target → TIDAK ADA event (jujur: Chrome
    juga tidak men-dispatch ke elemen bila titik kosong),
    return Ok.
  - TIDAK ADA perubahan focus (Veyra tidak punya model
    focus — deviasi tercatat). TIDAK ADA mouseover/
    mouseenter/mouseout/mouseleave, TIDAK ADA PointerEvent
    (lihat §8).
- Pasang `style_hook` di `setup_js` (lib.rs:439–441,
  di samping layout hook).

### 3.3 DevTools — `crates/veyra-devtools/src/server.rs`

- Arm **`Input.dispatchMouseEvent`**: params `type`
  (`mouseMoved`/`mousePressed`/`mouseReleased`), `x`, `y`,
  `button` (`"left"`=0/`"middle"`=1/`"right"`=2/`"none"`/
  `"back"`/`"forward"` — back/forward → error `unsupported
  operation`), `buttons` (bitmask CDP: 1=left, 2=right,
  4=middle → `MouseEvent.buttons`), `clickCount` (default
  1), `modifiers` + `force` diterima lalu DIABAIKAN
  (tercatat — engine tidak punya keyboard state). `type`
  `mouseWheel` → error `"unsupported operation"` (tidak ada
  scrolling). `type` lain → error `"unknown mouse event
  type"`. Kirim ke engine lewat `EngineCommand` baru
  (actor adalah satu-satunya jalan ke engine — engine
  `!Send`, konteks Boa hidup di engine thread; JANGAN
  panggil engine dari handler WS langsung).
- `Input.dispatchTouchEvent`, `Input.dispatchKeyEvent`,
  `Input.insertText` → TETAP `unknown method` (bukan
  scope M37 — keyboard/touch milestone terpisah).
- BiDi TIDAK disentuh.

## 4. Tes (baru)

- `crates/veyra-js/tests/mouse_event.rs` — konstruktor +
  props + `instanceof Event` + dispatch via
  `node.dispatchEvent(new MouseEvent(...))` → listener
  melihat `clientX`/`button`/`detail`/`target` + bubbling
  ke parent.
- `crates/veyra-js/tests/computed_style.rs` —
  `display`/`visibility`/`cursor` dari cascade NYATA
  (author style + UA sheet), `getPropertyValue`
  (kebab-case), `defaultView === window`,
  `checkVisibility` (sendiri hidden, ancestor hidden,
  `checkVisibilityCSS`, `checkOpacity`), `getComputedStyle`
  dengan pseudo → kosong, argumen bukan elemen → TypeError.
- `crates/veyra-js/tests/element_from_point.rs` —
  hit-test: nested span (target = span terdalam), rect nol
  dikecualikan, titik di luar elemen → null, `elements-
  FromPoint` urutan topmost-first.
- `crates/veyra-devtools/tests/integration.rs` (+N) —
  `input_dispatch_mouse_event_*` via raw CDP: move/press/
  release pada fixture button → onclick jalan (counter
  naik); `clickCount: 2` → `click` + `dblclick`;
  `mouseWheel` → error; type tak dikenal → error;
  `DOM.scrollIntoViewIfNeeded` pada node ber-layout → Ok
  (bukti M27 tetap jalan).
- `crates/veyra-engine-api/tests/` (+N bila ada tempat
  yang cocok) — hit-test unit via geometry map.

## 5. Gate

- **Gate 1 — `crates/veyra-devtools/tests/client/
  playwright-click.mjs` (BARU, pola `playwright-dom-mo.mjs`:
  local HTTP fixture + connectOverCDP + spawn/kill server):**
  1. `locator('#btn').click()` → `#out` == "clicked",
     `#count` == "1" (jalur lengkap: states → scroll →
     interceptor → Input).
  2. `page.mouse.click(cx, cy)` di tengah `#btn` → count "2"
     (jalur Input langsung).
  3. `locator('#btn').dblclick()` → count "4" + `#dbl` ==
     "double-clicked".
  4. `locator('#inner').click()` (span di dalam `#btn`) →
     count naik (bubbling dari target terdalam).
  5. `locator('#btn').hover()` → `#hover` == "hovered"
     (mousemove).
  6. `locator('#btnDisabled').click({timeout: 2000})` →
     HARUS throw, pesan mengandung "not enabled".
  7. `locator('#hiddenBtn').click({timeout: 2000})` →
     HARUS throw, pesan mengandung "not visible"
     (membuktikan trio §2 bekerja: display:none terdeteksi
     HANYA karena defaultView + checkVisibility ada).
  Exit 0 + `{"ok":true}` bila semua lolos.
- **Gate 2 — `cdp-input-mouse.mjs` (BARU)**: raw CDP
  `Input.dispatchMouseEvent` move → press → release pada
  fixture → `{"ok":true}`.
- **Regresi**: `playwright-dom-mo.mjs` + `playwright-
  stable.mjs` TIDAK DIUBAH, harus tetap hijau byte-identik.

## 6. Dokumen

- `docs/CLICK_EVALUATION.md` (baru, §7 untuk parent).
- `DEVTOOLS_EVALUATION.md` §3.17, `ENGINE_DECISIONS.md`
  §46, `ARCHITECTURE.md` §3.41, `ROADMAP.md`,
  `COMPATIBILITY.md`, `JS_EVALUATION.md`.

## 7. Kriteria DONE

Gate 1 hijau + Gate 2 hijau + regresi hijau + baterai
penuh tidak turun (baseline pasca-M36: default 674,
real-text 694, no-default 674, paint 40, bidi 28,
devtools 73, stub 9, window 20, node_dispatch 12,
node_global 12, raf_rect 9, matches_closest 8) + fuzz
2000/2000 + M11 hash identik. TIDAK ADA klaim kompatibilitas
di luar yang dibuktikan gate.

## 8. Batasan (tercatat, bukan disembunyikan)

- Keyboard (`dispatchKeyEvent`/`insertText`/`fill`/
  `type`) dan touch = milestone terpisah.
- `mouseWheel` → error (tidak ada scrolling).
- Tanpa perubahan focus, tanpa mouseover/mouseenter/
  mouseout/mouseleave, tanpa PointerEvent (page yang
  listen `pointerdown` tidak akan menerima event dari
  Input Veyra — deviasi tercatat).
- Tanpa `contextmenu` (klik kanan: mousedown/mouseup
  saja).
- Elemen di dalam `<fieldset disabled>` (kecuali legend
  pertama): `belongsToDisabledFieldSet` butuh `:scope` +
  `Node.contains` yang belum ada → injected evaluation
  throw, BUKAN "not enabled". Fixture gate menghindarinya.
- `display: contents` + text visibility masih butuh
  `document.createRange` (belum ada).
- `getComputedStyle` snapshot (bukan live); properti
  yang tidak dimodelkan → `""`; pseudo-element → kosong.
- Hit-test = aproksimasi paint order (terdalam, seri →
  terakhir dalam urutan dokumen); belum memperhitungkan
  z-index/transform/overflow-clip.
