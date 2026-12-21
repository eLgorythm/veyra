# Milestone 24 — window EventTarget (`window.addEventListener` + `Event`/`CustomEvent` + `window.dispatchEvent`)

Status: DONE (2026-11-08). Implementasi + 20 tes Rust + Gate 1/2
selesai; baterai penuh §7 hijau (default 566/566, real-text
586/586, no-default 566/566, paint 40/40, bidi 28/28, devtools
17, stub 9/9, M11 hash byte-identik, fuzz 2000/2000 0 panic).
Gate 1 MERAH di `Page.getLayoutMetrics` (gap berikutnya, bukan
kegagalan M24); Gate 2 Puppeteer HIJAU exit 0. Bukti lengkap:
`docs/WINDOW_EVENTS_EVALUATION.md`; log `~/workspace/m24-logs/`.
El: "Gas window.addEventListener" 07:12 WIB (tap opsi sesudah laporan M23).
M24 menutup baris error Gate 2 M23: `TypeError: not a callable function
(<devtools>:8640:11)` — injected script Playwright mati di
`this.window.addEventListener(...)` baris 8221 dari `/tmp/injected-script.js`
(sumber yang dirakit M23). Sesudah M24, Gate 2 yang sama diharapkan maju
sampai gap BERIKUTNYA yang bernama (`Page.getLayoutMetrics`) — lihat §5.

## §0. Temuan audit (diverifikasi dari repo + `coreBundle.js` 1.65.0)

### 0.1 Dua tempat Playwright memakai `window.addEventListener`

**A. Snapshotter — `_refreshListenersWhenNeeded`** (yang mati di baris 8221,
call PERTAMA saat konstruksi `InjectedScript`):

```js
const customEventName = "__playwright_snapshotter_global_listeners_check__";
let seenEvent = false;
const handleCustomEvent = () => seenEvent = true;
window.addEventListener(customEventName, handleCustomEvent);   // ← 8221
new MutationObserver((entries) => {
  const newDocumentElement = entries.some((entry) =>
    Array.from(entry.addedNodes).includes(this.document.documentElement));
  if (!newDocumentElement) return;
  seenEvent = false;
  this.window.dispatchEvent(new CustomEvent(customEventName)); // ← butuh dispatchEvent + CustomEvent
  if (seenEvent) return;
  this.window.addEventListener(customEventName, handleCustomEvent);
  for (const callback of this.onGlobalListenersRemoved) callback();
}).observe(this.document, { childList: true });
```

Ini BUKAN sekadar "tambahkan method": alurnya butuh TIGA hal sekaligus —
`window.addEventListener`, `window.dispatchEvent`, dan konstruktor
`CustomEvent` (plus `Event` sebagai induknya). Tanpa `CustomEvent`,
`new CustomEvent(...)` melempar ReferenceError dan alur ini mati juga.
Observer di `this.document` (node Document) sudah didukung M23 secara
prinsip (target = NodeRef apa pun) — Gate 1 akan membuktikannya; bila
ternyata observing-document tidak jalan, itu follow-up M23 yang dicatat,
BUKAN alasan memperluas M24 ke dukungan mutasi dokumen.

**B. Hit-target interceptor — `_setupHitTargetInterceptors`** (juga saat
konstruksi, `this._setupHitTargetInterceptors()` di baris 7143):

```js
for (const event of this._allHitTargetInterceptorEvents)
  this.window.addEventListener(event, listener, { capture: true, passive: false });
```

`_allHitTargetInterceptorEvents` ≈ 15 tipe: hover (mousemove dkk),
tap, dan mouse [mousedown, mouseup, pointerdown, pointerup, click,
auxclick, dblclick, contextmenu]. Ini listener CAPTURE di window —
artinya dispatch event DOM harus menjalankan listener capture window
PALING AWAL (sebelum document), dan listener bubble window PALING
AKHIR (sesudah document). Registrasinya harus jalan; fire-nya baru
terjadi kalau engine me-dispatch event itu — engine hari ini hanya
me-dispatch click/input/submit (M7), belum mouse/keyboard (masih
milestone Input). Jadi listener hit-target akan terdaftar tapi diam
sampai Input ada — itu benar, bukan bug.

### 0.2 Arsitektur event yang ada (M7 + M23)

- `addEventListener`/`removeEventListener` adalah method di **Node
  prototype** (`bindings.rs` `build_node_proto`, ~838/876). Callback
  disimpan di `HostState.listeners: HashMap<(usize, String),
  Vec<ListenerEntry>>` — kunci = (pointer node, tipe event).
  `ListenerEntry { ref_id, capture, once }`; callback disimpan di
  `__veyra_refs` sebagai `__cb_<ref_id>` (disiplin: Rust tidak pernah
  menyimpan `JsValue`, hanya ref id). `parse_listener_options`
  (~657) membaca boolean capture atau object {capture, once};
  `passive` saat ini DIABAIKAN (bukan dibaca).
- **Tidak ada `dispatchEvent` di mana pun** — bukan di node proto,
  bukan di window. Tidak ada konstruktor `Event`/`CustomEvent`.
- `dispatch_js_event` (`events.rs`, dipakai `BoaRuntime::dispatch_event`
  di runtime.rs ~1121): jalan capture → target → bubble lewat
  `propagation_path(target)` (veyra-dom event.rs:138) = [target, parent,
  …, root]. Window TIDAK ada di path itu — window bukan node.
  Per-node: snapshot listener JS → panggil via `call_stored_callback`
  (this = node ter-wrap) → `once` dihapus → listener yang throw =
  script error, sisanya tetap jalan → baru listener Rust.
- `EventState` (bindings.rs:96-104): `{ event_type, bubbles,
  cancelable, default_prevented, propagation_stopped, target:
  Option<NodeRef>, current_target: Option<NodeRef> }`. **Window tidak
  bisa direpresentasikan** di `target`/`current_target` — ini titik
  desain yang WAJIB dipecahkan M24 (lihat §1.4). Event proto
  (`build_event_proto` ~1473) mengekspos preventDefault,
  stopPropagation, dan accessor type/target/currentTarget/bubbles/
  cancelable/defaultPrevented (+ href/protocol). TIDAK ada `detail`,
  `eventPhase`, `timeStamp`, `isTrusted`, `composedPath()`.
- `wrap_event` (~537) membangun objek event dari `EventState` +
  proto `__event_proto` di refs. `this_event_state` (~307) memvalidasi
  receiver punya native data `EventData` → TypeError bila bukan Event
  (bisa dipakai ulang untuk validasi argumen `dispatchEvent`).
- `install_globals` (~2453): global object = window itu sendiri
  (`window` = global). Pola M23 untuk konstruktor:
  `build_mutation_observer_constructor` → `global.set("MutationObserver",
  mo_ctor, ...)`. M24 mengikuti pola yang sama.

### 0.3 Yang TIDAK dibutuhkan gate (jangan dibangun)

- `new Event(` muncul 9× dan `new CustomEvent(` 4× di coreBundle —
  tapi untuk alur screenshot, yang terbukti dipakai hanya CustomEvent
  (snapshotter). `Event` dibangun karena CustomEvent butuh induknya,
  bukan karena gate memanggil `new Event(` langsung.
- `on*` handler properties (`window.onclick = ...`) — tidak dipakai
  InjectedScript di jalur ini.
- `dispatchEvent` di node (Element/Document) — tidak dipakai gate;
  follow-up.

## §1. Desain

### 1.1 Penyimpanan: map terpisah untuk window

`HostState` dapat field baru:

```rust
pub window_listeners: HashMap<String, Vec<ListenerEntry>>,
```

(kunci = tipe event saja; window tidak punya pointer node — JANGAN
pakai sentinel pointer 0 di map node, itu rapuh dan membingungkan).
`ListenerEntry` dipakai ulang; tambah field `passive: bool` (default
false). `parse_listener_options` diperluas membaca `passive` dari
object options. **Enforcement `passive` TIDAK dibangun**: listener
passive yang memanggil `preventDefault` tetap men-set
`default_prevented` (deviasi spek, dicatat di §6 + JS_EVALUATION §8).
Alasan: gate memakai `passive: false`; enforcement tidak teramati di
gate mana pun, dan menambahkannya berarti mengubah `run_phase` +
`EventState` untuk satu flag yang belum ada yang menguji.

### 1.2 Method di window (global object, di `install_globals`)

Tiga method, mengikuti semantik node yang sudah ada (M7) sedekat
mungkin:

- `window.addEventListener(type, listener, options?)` — type harus
  string (WebIDL: non-string di-coerce, bukan throw — ikuti
  `arg_string` yang ada). Listener non-callable: diabaikan diam-diam
  (seperti node, per spek). Options: boolean = capture, atau object
  {capture, once, passive}. Callback disimpan di `__veyra_refs`
  (`__cb_<ref_id>`, pola sama). Duplikat (listener + type + capture
  sama sudah terdaftar) TIDAK ditambahkan dua kali (per spek).
- `window.removeEventListener(type, listener, options?)` — hapus
  hanya bila capture SAMA (seperti node). Listener yang tidak ada:
  no-op.
- `window.dispatchEvent(event)` — lihat §1.5.

Di build stub (no-`js`), ketiganya TETAP ABSEN → ReferenceError
(jujur, seperti `MutationObserver` M23).

### 1.3 Konstruktor `Event` dan `CustomEvent` (di `install_globals`)

- `new Event(type, options?)` — type WAJIB string; tanpa argumen →
  TypeError (per spek, type required). options: {bubbles=false,
  cancelable=false, composed=false} — `composed` disimpan tapi tidak
  teramati (tanpa shadow DOM).
- `new CustomEvent(type, options?)` — seperti Event + {detail=null}.
  `detail` diekspos via accessor `detail` di proto CustomEvent.
- Rantai proto: `CustomEvent.prototype` → `Event.prototype` →
  `Object.prototype` (`instanceof` harus benar untuk keduanya).
  Objek event dibangun dari `EventState` + `__event_proto` yang sama
  (reuse `wrap_event` — jangan buat wrapper kedua).
- **Aturan GC (keras):** `detail` TIDAK BOLEH disimpan sebagai
  `BoaValue` di struct Rust (melanggar aturan `__veyra_refs` di
  lib.rs). Dua cara yang sah, subagent pilih satu: (a) simpan sebagai
  ref id di `__veyra_refs` (`__detail_<id>`, pola callback), atau
  (b) simpan sebagai own property non-enumerable di objek event JS
  itu sendiri dan dibaca accessor `detail` dari `this`. Cara (b)
  lebih sederhana — tidak menyentuh `EventState` sama sekali.
- Dipanggil tanpa `new` → TypeError (ikuti pola konstruktor
  MutationObserver M23).
- `Event`/`CustomEvent` yang sudah di-dispatch tidak bisa
  di-dispatch ulang secara... (per spek, dispatching event yang
  sedang di-dispatch melempar InvalidStateError; implementasi:
  flag `dispatching` di EventState, set selama dispatch, clear
  sesudahnya; dispatch kedua saat flag set → InvalidStateError.
  Ini murah — bangun.)

### 1.4 Window di propagation path

`dispatch_js_event` diperluas — window berjalan di DUA ujung path,
sesuai spek DOM:

1. **Capture:** listener capture window jalan PALING AWAL (sebelum
   capture root/document), urutan registrasi.
2. **Target:** tidak berubah (window bukan target bila target =
   elemen).
3. **Bubble:** bila `bubbles`, listener bubble window jalan PALING
   AKHIR (sesudah bubble root/document), urutan registrasi.

Aturan yang sama seperti node: snapshot sebelum invoke (listener
yang ditambah saat dispatch tidak jalan di dispatch itu);
`stopPropagation()` di listener capture window menghentikan seluruh
sisa dispatch; listener yang throw → script error, sisanya tetap
jalan; `once` dihapus sesudah fire.

**Representasi window sebagai target/currentTarget (titik desain
wajib):** `EventState.target` / `current_target` adalah
`Option<NodeRef>` dan window bukan node. Subagent WAJIB memilih dan
mendokumentasikan satu cara, misalnya field boolean
`target_is_window` / `current_target_is_window` di EventState, atau
enum. Syarat yang harus dipenuhi: accessor `target` mengembalikan
objek global saat event di-dispatch AT window (`window.dispatchEvent`)
dan saat listener window berjalan target tetap target asli (elemen);
accessor `currentTarget` mengembalikan objek global selama fase
window; `this` saat memanggil listener window = objek global (bukan
node ter-wrap).

### 1.5 `window.dispatchEvent(event)` — semantik

- Argumen bukan Event (tidak punya native data `EventData`) →
  TypeError (reuse `this_event_state` untuk validasi).
- Dispatch AT window: fase target saja — listener capture DAN bubble
  window jalan, urutan registrasi (bukan dipisah capture-dulu).
  `target` = window. Return `false` bila `cancelable &&
  defaultPrevented`, selain itu `true` (semantik `dispatchEvent`).
- Event yang `bubbles: false` tetap jalan di window (target phase
  tidak peduli bubbles); `bubbles` hanya memengaruhi apakah event
  yang di-dispatch di elemen naik sampai window — dan itu sudah
  ditangani §1.4.
- `stopPropagation()` di listener window saat `dispatchEvent`:
  menghentikan listener window berikutnya (per spek, target phase
  tetap menghormati stopPropagation untuk listener berikutnya).

### 1.6 Yang TIDAK berubah

- **veyra-dom TIDAK disentuh** (`propagation_path`,
  `invoke_listeners` tetap apa adanya; window ditangani di
  `events.rs` saja). Parser tidak disentuh.
- **Tidak ada perubahan protokol CDP/BiDi.**
- `passive` tidak di-enforce (§1.1). `eventPhase`, `timeStamp`,
  `isTrusted`, `srcElement`, `cancelBubble`, `returnValue`,
  `composedPath()` tetap TIDAK ADA (dicatat sebagai follow-up, bukan
  dibangun diam-diam).

## §2. Titik perubahan (SATU-SATUNYA tempat yang boleh diubah)

| File | Perubahan |
|---|---|
| `crates/veyra-js/src/bindings.rs` | `window_listeners` di HostState... (field di runtime.rs) — method window + konstruktor Event/CustomEvent + `detail` accessor + flag `dispatching` di EventState + perluasan `parse_listener_options` (passive) |
| `crates/veyra-js/src/runtime.rs` | Field `window_listeners` di `HostState`; (opsional) helper `dispatch_event_at_window` bila lebih bersih daripada inline di events.rs |
| `crates/veyra-js/src/events.rs` | Fase window di `dispatch_js_event` (capture awal + bubble akhir) + dispatch-at-window untuk `window.dispatchEvent` |
| `crates/veyra-js/tests/window_events.rs` | BARU — tes §4 |
| `crates/veyra-bidi/tests/client/puppeteer-test-window-events.mjs` | BARU — Gate 2 |
| Docs §6 | BARU + update |

DILARANG: mengubah `veyra-dom`, mengubah perilaku CDP M21 / BiDi
M22, mengubah ekspektasi tes yang sudah ada, menyentuh
`~/MEMORY.md`, mengarang angka.

## §3. Kontrak API (perilaku yang teramati — ini yang diuji)

| Perilaku | Harapan |
|---|---|
| `typeof window.addEventListener` | `"function"`; sama untuk `removeEventListener`, `dispatchEvent` |
| `typeof Event`, `typeof CustomEvent` | `"function"`; `new CustomEvent('x') instanceof Event` true |
| `new Event()` (tanpa type) | TypeError |
| `new Event('x')` | bubbles=false, cancelable=false, detail N/A |
| `new CustomEvent('x', {detail: 42})` | `.detail === 42`; tanpa detail → `null` |
| `new CustomEvent('x')` dipanggil tanpa `new` | TypeError |
| Custom event + dispatchEvent | listener fire, `e.type==='x'`, `e.detail===42`, `e.target===window`, return `true` |
| Cancelable + preventDefault | `dispatchEvent` return `false`; non-cancelable + preventDefault → `true` |
| removeEventListener | tidak fire sesudah remove; capture beda → TIDAK ter-remove |
| once | fire sekali |
| Duplikat addEventListener | tidak double-fire |
| Non-callable listener | diabaikan, tidak throw |
| dispatchEvent(non-Event) | TypeError |
| dispatchEvent saat sedang dispatch | InvalidStateError |
| Capture order (klik di elemen) | window-capture → document-capture → target → document-bubble → window-bubble |
| stopPropagation di window capture | listener target + bubble tidak jalan |
| Listener window throw | script error tercatat, listener lain tetap jalan |
| Stub build (no-`js`) | ketiganya + Event/CustomEvent ABSEN (ReferenceError) |

## §4. Tes Rust (file BARU `crates/veyra-js/tests/window_events.rs`, pola `mutation_observer.rs`)

Kelompok (minimal): konstruktor ada + typeof; Event tanpa type
TypeError; Event defaults; CustomEvent detail (42 + default null);
instanceof; dispatchEvent custom event (type/detail/target===window/
return true); cancelable+preventDefault → false; non-cancelable →
true; removeEventListener (terhapus + capture-beda-tidak-terhapus);
once; duplikat; non-callable diabaikan; dispatchEvent(non-Event)
TypeError; InvalidStateError (dispatch di dalam listener — panggil
dispatchEvent yang sama dari dalam listener); capture/bubble order
lengkap (window-capture, document-capture, target, document-bubble,
window-bubble — dispatch via `rt.dispatch_event` Rust API pada
elemen); stopPropagation di window capture; throwing listener;
observing-document tidak throw (observe(document, {childList:true})
+ mutasi apa pun yang DOM izinkan — bila DOM tidak mengizinkan
mutasi anak langsung document, catat itu di tes + dok, JANGAN bangun
dukungan mutasi dokumen); stub-honesty TIDAK diuji di file ini
(karena file ini cfg `js` — kejujuran stub sudah tercakup pola M23:
tidak ada globals tanpa `js`).

## §5. Fase 3 — gates (sesudah Fase 1 hijau)

### Gate 1 (UTAMA): `playwright-screenshot-mo.mjs` — RED dengan gap berikutnya

Pakai file yang SAMA dengan Gate 2 M23
(`crates/veyra-devtools/tests/client/playwright-screenshot-mo.mjs`:
connectOverCDP → newPage → goto fixture → `page.screenshot()` →
PNG magic + length > 1000). **Ekspektasi: MASIH RED — tapi errornya
HARUS menyebut `Page.getLayoutMetrics`** (atau CDP method-not-found
untuk itu): `takeScreenshot` Playwright memanggil
`Page.getLayoutMetrics` sebelum `captureScreenshot` (gap M21 yang
diketahui). Bila error menyebut `addEventListener`, `CustomEvent`,
`dispatchEvent`, `MutationObserver`, atau apa pun selain
getLayoutMetrics — itu BUG M24, perbaiki sampai errornya
getLayoutMetrics. M24 tetap DONE bila Gate 1 merah di getLayoutMetrics
(JANGAN perluas M24 mengejar getLayoutMetrics — itu milestone
berikutnya).

### Gate 2: Puppeteer BiDi — `puppeteer-test-window-events.mjs` (BARU)

Pola `puppeteer-test-mo.mjs` (spawn debug `veyra bidi`, fixture HTTP
lokal): connect webDriverBiDi → newPage → goto fixture → async
evaluate: `typeof window.addEventListener === 'function'`,
`typeof CustomEvent === 'function'`; pasang listener custom event
di window, `window.dispatchEvent(new CustomEvent('pw-test',
{detail: 7}))` → listener fire dengan detail 7; removeEventListener
→ tidak fire lagi; `dispatchEvent` cancelable + preventDefault →
`false`. Exit 0. (Gate ini memakai serialisasi object BiDi M23
untuk membaca hasil — bila hasilnya handle-only, kembalikan
`JSON.stringify(...)` dari evaluate; jangan ubah lapisan BiDi
untuk gate ini.)

### Gate 3: TIDAK ADA pengukuran overhead

Tidak ada hot path yang disentuh (window listener hanya jalan bila
terdaftar; dispatch tanpa window listener = jalur M7 yang sama).
Catat itu sebagai alasan, bukan sebagai kelalaian.

## §6. Dokumen

- **BARU:** `docs/WINDOW_EVENTS_EVALUATION.md` (desain §1, tabel
  cakupan implemented/deviasi/follow-up, Gate 1/2, bug list, §
  verifikasi mandiri-parent — diisi parent, subagent isi bagiannya
  sendiri).
- **Update:** `JS_EVALUATION.md` §8 (baris `window.addEventListener`
  + `CustomEvent`/`dispatchEvent` diperbarui; deviasi `passive`
  tidak di-enforce dicatat); `BIDI_EVALUATION.md` §9 (baris
  screenshot diperbarui ke `Page.getLayoutMetrics`); 
  `DEVTOOLS_EVALUATION.md` (Gate 1 + gap berikutnya);
  `COMPATIBILITY.md` (baris DOM/EventTarget + Playwright);
  `ARCHITECTURE.md` (§3.28 window EventTarget di veyra-js);
  `ROADMAP.md` (M24 DONE); `ENGINE_DECISIONS.md` §33;
  `M24_PLAN.md` → DONE.
- **Tidak ada** perubahan `BENCHMARKS.md` (tidak ada pengukuran —
  catat alasannya di WINDOW_EVENTS_EVALUATION §5.3 bila perlu).

## §7. Baterai verifikasi (angka dasar pasca-M23 + stub fix)

Default **546** + tes baru, real-text **566** + baru, no-default
**546** + baru, paint real-text **40/40**, bidi **28/28**, devtools
**17**, 0 warning (build default), M11 hash byte-identik (kedua tes
hash ok), layout-fuzz release **2000/2000, 0 panic**, stub suite
`cargo test -p veyra-js --no-default-features` **9/9** (CATATAN:
run workspace `--no-default-features` TIDAK menguji stub —
unifikasi fitur menyalakan `js` lagi; cek stub yang benar adalah
`-p veyra-js`). Semua run dengan output ke file log.
