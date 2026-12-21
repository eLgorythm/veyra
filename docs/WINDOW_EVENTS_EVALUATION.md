# Window Events Evaluation (M24)

Status: DONE (implementasi + 20 tes Rust + Gate 1/2 selesai; baterai
penuh §6 hijau; verifikasi mandiri parent — lihat §7).

El: "Gas window.addEventListener" 07:12 WIB. Tujuan: `window`
sebagai EventTarget (`addEventListener` / `removeEventListener` /
`dispatchEvent`) + konstruktor `Event` / `CustomEvent`, supaya
injected script Playwright lolos konstruksi `InjectedScript` (ia
memanggil `this.window.addEventListener(...)` di baris 8221, lalu
`window.dispatchEvent(new CustomEvent(...))` — terbukti dari
`playwright-core` 1.65.0 `lib/coreBundle.js`) dan `page.screenshot()`
maju ke gap berikutnya yang bernama.

## 1. Design

- **State di `HostState`** (`runtime.rs`): `window_listeners:
  HashMap<String, Vec<ListenerEntry>>` (key = tipe event saja —
  window adalah satu target) + `ListenerEntry` mendapat field
  `passive: bool` (di-parse + disimpan, TIDAK di-enforce — lihat
  §2). Disiplin yang sama seperti listener node/timer/MO: callback
  disimpan sebagai ref id di `__veyra_refs` (`__cb_<ref_id>`);
  Rust TIDAK PERNAH menyimpan `JsValue` di `HostState`.
- **Representasi window sebagai target** (titik desain wajib):
  `EventState` (`bindings.rs`) mendapat `target_is_window: bool`,
  `current_target_is_window: bool`, `composed: bool` (disimpan,
  tidak diobservasi — tanpa shadow DOM), `dispatching: bool`
  (re-dispatch → InvalidStateError). `Option<NodeRef>` tidak bisa
  mewakili window; accessor `target`/`currentTarget` mengembalikan
  `ctx.global_object()` bila flag yang cocok set. `finish()`
  sekarang me-reset `currentTarget`/`current_target_is_window`
  ke None/false sesudah dispatch (spec: currentTarget null
  sesudah dispatch; `target` tetap set — tidak ada tes lama yang
  meng-assert perilaku lama).
- **Binding di `bindings.rs`**: `install_globals` memasang di
  objek global (window itu sendiri) tiga method
  (`addEventListener`/`removeEventListener`/`dispatchEvent`)
  + konstruktor `Event`/`CustomEvent`. `parse_listener_options`
  sekarang mengembalikan 3-tuple `(capture, once, passive)`.
  `parse_event_init` membaca `bubbles`/`cancelable`/`composed`
  dari init dict. `this_is_constructed(this) -> bool`:
  true iff `this` adalah function object — karena Boa 0.22
  memanggil native constructor dengan `this` = `new_target`
  (konstruktor itu sendiri), BUKAN instance baru
  (`boa_engine 0.22 src/native_function/mod.rs:385`); ide
  prototype-chain SALAH untuk Boa (ditemukan smoke test,
  diperbaiki dengan membaca source Boa — lihat §5 bug 1).
- **Proto chain**: `CustomEvent.prototype` → `Event.prototype`
  → `Object.prototype`; `Event.prototype.constructor` menunjuk
  balik ke `Event`, begitu juga CustomEvent. `detail` dibaca dari
  own property non-enumerable `__detail` pada event (di-set saat
  konstruksi dari init dict, default `null`) — TANPA entri baru
  di `__veyra_refs`, jadi tidak ada pertanyaan lifetime GC sama
  sekali. `detail` ABSEN pada plain `Event` (accessor hanya di
  CustomEvent proto).
- **Dedupe** (spec): window listener yang sama (identitas via
  `JsObject::equals` lewat `__veyra_refs`) + tipe + capture yang
  sama = satu registrasi; capture berbeda = registrasi berbeda.
  `removeEventListener` cocok pada capture; non-callable
  diabaikan diam-diam (spec).
- **Window di propagation path** (`events.rs`, `veyra-dom`
  TIDAK disentuh): `dispatch_js_event` menjalankan fase capture
  window PALING AWAL (sebelum capture root) dan fase bubble
  window PALING AKHIR (sesudah bubble root, hanya bila event
  bubbles). `run_window_phase` memakai `this` = objek global,
  `currentTarget` = window selama fase, snapshot, hapus `once`,
  listener yang throw → script error, sisanya tetap jalan,
  mengembalikan false bila propagation dihentikan.
  `dispatch_event_at_window` adalah fase target saja (SEMUA
  window listener, capture + bubble dalam urutan registrasi)
  dan mengembalikan `!cancelable || !defaultPrevented`.
- **Validasi**: `dispatchEvent` memakai `this_event_state`
  (argumen bukan Event → TypeError); re-dispatch event yang
  sedang di-dispatch → TypeError dengan pesan
  `"InvalidStateError: Event is already being dispatched"`;
  `Event` tanpa argumen type → TypeError; konstruktor tanpa
  `new` → TypeError. `Event`/`CustomEvent` ABSEN di build stub
  tanpa `js` → `ReferenceError`, jujur (seperti MO).

## 2. Coverage

| Item | Status |
|---|---|
| `window.addEventListener(type, cb, options?)` | ✅ capture/once/passive di-parse; dedupe; `this` = window |
| `window.removeEventListener(type, cb, options?)` | ✅ cocok pada capture; hapus `once` sesudah fire |
| `window.dispatchEvent(event)` | ✅ validasi Event, return `!cancelable \|\| !defaultPrevented`, InvalidStateError saat re-dispatch |
| `new Event(type, {bubbles, cancelable, composed})` | ✅ defaults false/false/false; type wajib; tanpa `new` → TypeError |
| `new CustomEvent(type, {detail, ...})` | ✅ `detail` default null; proto chain benar; `instanceof Event` true |
| Window di propagation path | ✅ capture PALING AWAL, bubble PALING AKHIR; non-bubbling tetap jalan capture window |
| `target` / `currentTarget` === window | ✅ di semua fase window; `currentTarget` null sesudah dispatch |
| `stopPropagation` di window capture | ✅ menghentikan seluruh dispatch |
| Listener throw di window | ✅ script error tercatat, listener lain tetap jalan |
| `passive` | ⚠️ DEVlASI — di-parse + disimpan, TIDAK di-enforce (lihat §2.1) |
| `EventTarget` constructible | ❌ TIDAK dibangun (batas plan §2) |
| `dispatchEvent` di node | ❌ TIDAK dibangun (batas plan §2) |
| `eventPhase` / `timeStamp` / `isTrusted` / `composedPath()` | ❌ TIDAK dibangun (batas plan §2) |
| `on*` handler properties (`window.onclick = ...`) | ❌ TIDAK dibangun (batas plan §2) |
| `stopImmediatePropagation` | ❌ TIDAK dibangun (sudah gap sejak M7) |
| `Page.getLayoutMetrics` | ❌ TIDAK dibangun — gap berikutnya (Gate 1 §4.1) |

### 2.1 Deviasi yang dicatat (bukan perubahan diam-diam)

1. **`passive` di-parse + disimpan, TIDAK di-enforce.**
   Listener passive yang memanggil `preventDefault` tetap
   men-set `default_prevented`. Gate memakai `passive: false`,
   jadi tidak ada gate yang mengamati enforcement; menegakkannya
   berarti mengubah `run_phase` + `EventState` untuk flag yang
   belum diuji apa pun. Juga dicatat di `JS_EVALUATION.md` §8.17.
2. **`InvalidStateError` adalah `TypeError` yang pesannya
   menamai InvalidStateError.** Boa 0.22 tidak punya tipe
   DOMException (native error-nya hanya Error/TypeError/
   RangeError/ReferenceError/SyntaxError/EvalError/URIError/
   AggregateError); yang di-assert tes adalah pesannya.
   Juga dicatat di `JS_EVALUATION.md` §8.18.
3. **`CustomEvent` `detail: undefined` eksplisit dibaca
   sebagai `null`.** Boa 0.22 tidak mengekspos `has_property`
   pada `JsObject`, jadi member `detail` yang absen dan yang
   eksplisit `undefined` tidak bisa dibedakan; keduanya jadi
   `null` (absen adalah default spec). Juga dicatat di
   `JS_EVALUATION.md` §8.19.
4. **Deteksi "tanpa `new`" via `this` = function object**
   (Boa mem-pass `new_target` sebagai `this`). Lubang sisa:
   `Event.call(fn, ...)` dengan `this` function lolos
   (tidak ada `new.target` yang sampai ke closure). Juga
   dicatat di `JS_EVALUATION.md` §8.20.
5. **Konstruktor `MutationObserver` dan `URL` tetap TIDAK
   throw tanpa `new`** (perilaku lama M23/M8, diverifikasi
   empiris via `veyra js`: keduanya sukses tanpa `new`) —
   di luar scope M24, tidak diubah.
6. **`finish()` me-reset `currentTarget` ke null sesudah
   dispatch** (spec-correct; tidak ada tes lama yang
   meng-assert perilaku lama "currentTarget = node terakhir").

## 3. Tes Rust (20, `crates/veyra-js/tests/window_events.rs`)

Pola `mutation_observer.rs` (`new_rt()` / `eval*` /
`rt_with_a()` via `parse_document(HTML)` +
`get_element_by_id(&parsed.document.root, "a")`):

1. `window_methods_and_constructors_exist` — typeof ke-5
   function; `window === globalThis` (identity).
2. `event_constructor_requires_type` — `new Event()` →
   TypeError.
3. `event_defaults_and_init` — defaults false/false/false;
   init `{bubbles: true, cancelable: true, composed: true}`.
4. `custom_event_detail` — detail 42; default null; object
   identity (`detail === obj`); plain `Event` tidak punya
   `detail` (`undefined`).
5. `instanceof_chain` — `instanceof Event`/`CustomEvent`;
   `Object.getPrototypeOf(CustomEvent.prototype) ===
   Event.prototype`; `constructor` menunjuk balik.
6. `constructors_require_new` — `Event('x')` /
   `CustomEvent('x')` tanpa `new` → TypeError.
7. `dispatch_custom_event_at_window` — listener fire,
   type/detail/target===window/currentTarget===window,
   return true; event non-bubbling tetap fire di window;
   plain Event dispatch, detail `undefined`.
8. `cancelable_prevent_default` — cancelable + preventDefault
   → false, `defaultPrevented` true; non-cancelable → true.
9. `remove_event_listener` — terhapus; capture berbeda tidak
   terhapus.
10. `once_listener` — fire sekali.
11. `duplicate_add_fires_once` — dedupe; capture berbeda =
    registrasi berbeda (fire 2× di fase target).
12. `non_callable_listener_ignored` — `null`/`"x"`/objek
    tidak throw, dispatch tetap jalan.
13. `dispatch_non_event_throws` — objek/string/tanpa argumen
    → TypeError.
14. `redispatch_inside_listener_is_invalid_state` — pesan
    mengandung "InvalidStateError", ditangkap listener, outer
    dispatch return true.
15. `capture_bubble_order` — `rt.dispatch_event(&a, "click",
    true, true)` → `["window-capture", "document-capture",
    "target", "document-bubble", "window-bubble"]`.
16. `current_target_tracking` — `currentTarget` di tiap fase
    (window → document → #a → document → window), null
    sesudah dispatch, `target` tetap #a.
17. `stop_propagation_window_capture` — hanya
    `["window-capture"]`.
18. `non_bubbling_event_skips_window_bubble` — hanya `["wc"]`
    (capture window jalan, bubble window dilewati).
19. `throwing_window_listener` — script error tercatat
    mengandung "boom", listener lain tetap jalan.
20. `observing_document_does_not_throw` — `document` +
    `document.appendChild(div)` → 1 record sesudah
    `drain_jobs()` (M23 utuh; `append_child` memang menerima
    Document sebagai parent).

Semua 20 lolos di run pertama sesudah 2 perbaikan kecil
(lihat §5 bug 2–3): `parse_document(HTML).document.root`
(bukan `.document` langsung) dan hapus fetch `__event_proto`
yang tak terpakai di closure konstruktor Event.

## 4. Real-client results (Fase 3)

### 4.1 Gate 1 — Playwright `page.screenshot()` (CDP): MASIH MERAH, di gap berikutnya

File yang sama seperti Gate 2 M23:
`crates/veyra-devtools/tests/client/playwright-screenshot-mo.mjs`
(playwright-core 1.65.0, `connectOverCDP`).

```
FAIL flow: page.screenshot: Protocol error (Page.getLayoutMetrics): Method not found
```

Exit 1 (diharapkan). **BUKAN** error MutationObserver,
**BUKAN** error `addEventListener` / `CustomEvent` /
`dispatchEvent` — injected script kini lolos konstruksi
`InjectedScript`, semua `window.addEventListener` dan
`dispatchEvent(new CustomEvent(...))`, lalu mati di
`Page.getLayoutMetrics` (CDP, gap M21 — `takeScreenshot`
memanggilnya sebelum `captureScreenshot`). **M24 SELESAI
dengan Gate 1 merah di `Page.getLayoutMetrics`; milestone
itu TIDAK dikejar di dalam M24** (plan §5).

### 4.2 Gate 2 — Puppeteer window events (BiDi): HIJAU

File baru:
`crates/veyra-bidi/tests/client/puppeteer-test-window-events.mjs`
(pola `puppeteer-test-mo.mjs`: spawn debug `veyra bidi
--port 0`, fixture HTTP lokal). Connect WebDriver BiDi →
newPage → goto fixture → async evaluate:

- `typeof window.addEventListener / removeEventListener /
  dispatchEvent / Event / CustomEvent` — semua function;
  `new CustomEvent('x') instanceof Event`.
- Listener window + `dispatchEvent(new CustomEvent('pw-test',
  {detail: 7}))` → fire 1×, detail 7, `target === window`.
- `removeEventListener` → tidak fire lagi.
- Cancelable + `preventDefault` → `dispatchEvent` return
  `false`; non-cancelable → `true`.
- Hasil dikembalikan sebagai JSON string (tidak bergantung
  serialisasi object BiDi).

```
{"ok":true,"addEventListenerFn":true,"removeEventListenerFn":true,
"dispatchEventFn":true,"eventFn":true,"customEventFn":true,
"customInstanceofEvent":true,"dispatchReturned":true,
"callsAfterDispatch":1,"seenDetail":7,"seenTargetIsWindow":true,
"callsAfterRemove":1,"cancelableReturned":false,
"nonCancelableReturned":true}
```

Exit 0, percobaan pertama.

### 4.3 Gate 3 — TIDAK ADA

Tidak ada pengukuran (plan §5): tidak ada hot path yang
disentuh — window listener hanya jalan bila terdaftar, dan
dispatch tanpa window listener = path M7 yang tidak berubah.

## 5. Bug yang ditemukan & diperbaiki

1. **`this_is_constructed` versi pertama SALAH untuk Boa**
   (ditemukan smoke test, bukan tes Rust). Versi pertama
   memeriksa prototype chain: "apakah `this` punya prototype
   yang sama dengan proto konstruktor" — `new Event('x')`
   me-throw TypeError yang seharusnya tidak terjadi. Akar:
   Boa 0.22 `native_function_construct` memanggil closure
   native dengan `this` = **`new_target`** (fungsi konstruktor
   itu sendiri), BUKAN instance baru
   (`boa_engine 0.22 src/native_function/mod.rs:385`).
   Perbaikan: `this_is_constructed` = "`this` adalah function
   object". Klaim plan M23 bahwa MO throw tanpa `new` juga
   salah tentang pola MO — MO tidak memeriksa sama sekali
   (di luar scope, tidak diubah). Juga dicatat di
   `JS_EVALUATION.md` §8.20.
2. **Tes `rt_with_a` salah tipe root.** `get_element_by_id`
   butuh `&NodeRef`, bukan `&Document` — root yang benar
   `parsed.document.root`. Perbaikan tes (bukan produk).
3. **Warning `unused variable: proto`** di closure konstruktor
   Event — fetch `__event_proto` jadi tak terpakai sesudah
   perbaikan bug 1 (`wrap_event` mengambil proto sendiri
   dari refs). Dihapus; build default 0 warning.
4. **Bukan bug produk — binary debug STALE saat smoke test
   pertama.** `cargo build -p veyra-js` me-rebuild lib tapi
   CLI tidak ter-link ulang, sehingga semua `typeof` terbaca
   `undefined`; `cargo build -p veyra-cli` memperbaikinya.
   Dicatat sebagai jebakan workflow, bukan cacat produk.

## 6. Baterai penuh (§7 plan) — semua run saya sendiri

Log di `~/workspace/m24-logs/`:

| Run | Hasil |
|---|---|
| default (`cargo test --offline`) | **566/566**, exit 0, **0 warning** (546 M23 + 20 baru) |
| real-text (`--features real-text`) | **586/586**, exit 0 (566 + 20) |
| no-default (`--no-default-features`) | **566/566**, exit 0 |
| paint real-text (`-p veyra-paint --features real-text`) | **40/40**, exit 0 |
| bidi (`-p veyra-bidi`) | **28/28** (13 unit + 15 integrasi), exit 0 |
| devtools (di dalam run default) | **17** (5 unit + 12 integrasi) |
| stub (`cargo test -p veyra-js --no-default-features`) | **9/9**, exit 0 |
| M11 hash | byte-identik di ketiga run workspace (`m11_style_hashes_unchanged`, `m11_geometry_hashes_unchanged` ok) |
| layout-fuzz release (`veyra layout-fuzz --iterations 2000`) | **2000/2000, 0 panic**, iterasi terlambat 6049 µs (#1026) |

Warning yang tersisa BUKAN regresi M24 (semuanya
pre-existing, sama seperti M21–M23):

- real-text: 1× `unused_mut` di
  `crates/veyra-paint/tests/raster.rs:241` (sama seperti M21).
- no-default: dead-code helper fuzz `veyra-cli`
  (`image_fuzz.rs`/`resource_fuzz.rs`, file bertanggal
  2026-11-07) + 3 warning lib dari M10.
- stub: `loader.rs` unused imports (`RefCell`, `HashMap`),
  konstanta `SERIALIZE_MAX_DEPTH`/`SERIALIZE_MAX_NODES`
  (M23) tak terpakai tanpa `js`, dan `test262_modules.rs`
  (konstanta + helper tak terpakai tanpa `js`) — tidak satu
  pun di file/baris yang disentuh M24.

Catatan: run workspace `--no-default-features` TIDAK menguji
stub (unifikasi fitur via `veyra-bidi`/`veyra-devtools`
menyalakan `js` lagi) — cek stub yang benar tetap
`cargo test -p veyra-js --no-default-features` (temuan M23,
§9 `MUTATION_EVALUATION.md`).

## 7. Verifikasi mandiri parent (2026-11-08, run sendiri — bukan angka subagent)

Baterai penuh diulang: default **566/566** exit 0, 0 warning;
real-text **586/586**; no-default **566/566**; paint real-text
**40/40**; bidi **28/28**; stub `-p veyra-js --no-default-features`
**9/9**; M11 hash byte-identik (kedua tes ok); `window_events`
**20/20**. Warning tersisa pre-existing (paint `raster.rs:241`,
helper fuzz no-default). Layout-fuzz release diulang:
**2000/2000, 0 panic** (terlambat 548 µs #119 — angka subagent
6049 µs #1026 adalah variansi VM, keduanya 0 panic).

Gate 1 diulang sendiri: RED, exit 1,
`FAIL flow: page.screenshot: Protocol error (Page.getLayoutMetrics):
Method not found` — persis gap berikutnya yang diharapkan, bukan
lagi addEventListener/CustomEvent/dispatchEvent/MutationObserver.
Gate 2 diulang sendiri: HIJAU, exit 0, JSON identik dengan laporan
subagent (`callsAfterDispatch: 1`, `seenDetail: 7`,
`seenTargetIsWindow: true`, `cancelableReturned: false`,
`nonCancelableReturned: true`).

Diverifikasi dari source: klaim Boa 0.22 (`native_function_construct`
memanggil closure dengan `this` = `new_target`) benar —
`this_is_constructed` ("is `this` a function") adalah diskriminator
yang tepat, dan lubang `Event.call(fn, ...)` didokumentasikan
jujur. Deviasi yang diterima: InvalidStateError disampaikan sebagai
TypeError berpesan "InvalidStateError: ..." (Veyra belum punya kelas
DOMException); `detail: undefined` eksplisit terbaca `null` (Boa
0.22 tanpa `has_property`). Dikonfirmasi empiris:
`MutationObserver(...)` tanpa `new` TIDAK throw (deviasi M23 yang
sudah ada, di luar scope, tidak diubah); `Event('x')` tanpa `new`
throw TypeError seperti spek.

## 8. Gap analysis — apa selanjutnya

Urutan blocker Playwright screenshot sesudah M24:

1. **`Page.getLayoutMetrics`** (CDP) — gap bernama
   berikutnya, dibuktikan Gate 1 §4.1. `takeScreenshot`
   memanggilnya sebelum `captureScreenshot`.
2. **`TreeWalker` / `createTreeWalker`** — dipakai injected
   script sesudah layout metrics (belum diverifikasi urutan
   pastinya; perlu probe).
3. **Input** (`input.performActions` + hit test + fokus) —
   untuk `click`/`fill`/`type` dan hit-target interceptor
   Playwright yang kini terdaftar tapi diam (menunggu event
   mouse/keyboard sintetis).
4. **DOM domain / `locateNodes`** — untuk `page.$`,
   locator, `waitForSelector`.
5. **Network domain** — untuk `page.on('request')`,
   `networkidle`.

Tidak satu pun di atas dibangun di M24.
