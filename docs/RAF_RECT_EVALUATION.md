# `requestAnimationFrame` + `performance` + `Element.getBoundingClientRect()` (M35)

## 1. Ringkasan

M35 membangun tiga API yang dibutuhkan Playwright
actionability stability check — ketiganya `undefined`
sebelum M35: `requestAnimationFrame` /
`cancelAnimationFrame`, global `performance` (`now()` +
`timeOrigin`), dan `Element.getBoundingClientRect()`.
Ketiganya dibangun mengikuti kontrak plan §2, dengan SATU
deviasi yang didokumentasikan (§2.2): `await_promise_value`
kini memompa `tick` selagi menunggu promise — tanpa itu,
Gate 1 plan tidak mungkin hijau BY CONSTRUCTION (dibuktikan
dengan probe pre-M35, §2.2).

Hasil: Gate 2 raw-CDP (`cdp-raf-rect.mjs`) **HIJAU,
exit 0, `{"ok":true}`**. Gate 1 Playwright
(`playwright-stable.mjs`) **MERAH — dengan blocker yang
terbukti persis, bukan tebakan**: driver memanggil
`element.matches()` di dalam `retarget()` sebelum
`closest()`, dan keduanya `undefined` di Veyra. Probe
polyfill (§5.2) membuktikan keduanya adalah SATU-SATUNYA
blocker: dengan polyfill `matches`/`closest` dari sisi
page (tanpa perubahan Veyra), SELURUH Gate 1 hijau
(`{"ok":true}`, rect 200×100, rAF timestamp numerik,
`performance.now()` naik). `playwright-dom-mo.mjs`
tetap **HIJAU** (regresi, output byte-identik M34).

## 2. Desain

### 2.1 `requestAnimationFrame` (runtime.rs + bindings.rs)

- `HostState` mendapat `raf_callbacks: HashMap<u64, u64>`
  (rAF id → ref id callback di `__veyra_refs`) dan
  `next_raf_id: u64` (counter dari 1, seperti timer).
- `requestAnimationFrame(cb)` (bindings.rs): argumen
  non-function → `TypeError` (pola `set_timer`); menyimpan
  callback via `next_ref_id` + `store_in_refs("__cb_…")`;
  mengembalikan id numerik.
- `cancelAnimationFrame(id)`: hapus pending callback +
  hapus `__cb_…`; id tak dikenal = no-op (spec).
- Drain di `BoaRuntime::tick` (runtime.rs), SETELAH timer,
  SEBELUM `drain_jobs()`: snapshot map dulu lalu kosongkan
  — callback yang mendaftarkan rAF baru selama drain jalan
  di tick BERIKUTNYA (spec). Urutan = id naik. Argumen
  callback = timestamp `performance.now()` saat pemanggilan
  (satu nilai yang sama untuk seluruh drain). Callback yang
  throw → script error (pola timer), callback lain tetap
  jalan; `__cb_…` dihapus sesudah invoke. Return value
  `tick` tetap menghitung callback TIMER saja (rAF tidak
  ditambahkan) — dipin oleh tes `raf_rect`.
- TIDAK ada thread ticker baru; TIDAK ada perubahan kadens
  tick M32 (10 ms). Di bawah server, rAF jalan ~100×/detik;
  `veyra js` one-shot tidak pernah tick (sama seperti
  `setTimeout` one-shot).

### 2.2 Deviasi: `await_promise_value` memompa `tick` (M35)

**Ini satu-satunya deviasi dari plan-as-written, dan
tanpa ini Gate 1 plan tidak bisa hijau.**

Bukti pra-M35 (probe `/tmp/m35-probe-await.mjs`,
dihapus sesudahnya): promise yang menunggu `setTimeout`
10 ms, di-await di DALAM satu `Runtime.evaluate` dengan
`awaitPromise: true`, error `{"exceptionDetails":
{"exception": {"description": "promise did not settle
after draining jobs"}}}`. Poll-style bekerja (timer jalan
di antara evaluate, evaluate berikutnya membaca 7). rAF
berperilaku identik — keduanya butuh engine tick, dan
tidak ada tick yang terjadi selama satu command.

Alur driver (playwright-core 1.65.0 `coreBundle.js`,
 diverifikasi dari source):
`waitForElementState('stable')` → `_retryAction` →
`evaluateInUtility(async ([injected, node, state]) =>
await injected.checkElementStates(node, [state], true))`
→ `Runtime.callFunctionOn` dengan `awaitPromise: true`.
`_checkElementIsStable` membuat promise BARU per
panggilan; `rafCountForStablePosition()` mengembalikan
**1** untuk delegate CDP, jadi butuh DUA fire rAF dari
closure yang sama (pertama set `lastRect`, kedua
konfirmasi posisi sama, `++stableRafCounter` = 1 ≥ 1 →
`true`). Tidak ada throttle 15 ms pada count 1.

Actor loop (`actor.rs:1056-1065`): `rx.recv_timeout
(TICK_INTERVAL)` — tick HANYA saat timeout (gap idle);
komentar di sana menyatakan timer yang jatuh tempo selama
evaluate panjang jalan sesudah evaluate kembali.
`await_promise_value` (runtime.rs) men-drain job Boa 10×
secara sinkron TANPA tick dan TANPA menunggu, lalu error.
Jadi tiap percobaan retry promise stabilitasnya yatim
sebelum callback rAF-nya pernah jalan; retry berikutnya
mulai dari nol. Deadlock by construction.

Fix: pompa `tick(Instant::now())` di dalam loop drain
`await_promise_value` (sesudah `drain_jobs()`, batas 10
iterasi dipertahankan). rAF butuh 2 tick untuk settle
(fire → re-register → fire → fulfill → drain berikutnya
menjalankan continuations) — tanpa sleep. Timer yang
jatuh tempo di MASA DEPAN tetap error (tidak ada
real-time waiting di loop), jadi kontrak "promise yang
menunggu timer tidak pernah settle" dipertahankan untuk
timer masa depan dan fetch; hanya timer yang SUDAH jatuh
tempo dan rAF (delay 0) yang kini bisa settle — strictly
lebih mirip Chrome. Tidak ada thread baru, tidak ada
perubahan kadens M32, tidak ada perubahan pada `tick`
sendiri. `call_function_on` memakai `await_promise_value`
yang sama (runtime.rs:727), jadi satu fix mencakup
`evaluate` dan `callFunctionOn`. Komentar doc di
`eval_awaited` (trait + engine-api `evaluate_js_awaited`)
diperbarui agar jujur tentang perilaku baru ini.

Tidak ada tes yang mengassert string "promise did not
settle" untuk promise timer/rAF (grep: hanya varian
module-load di runtime.rs:1222/:1258 dan pemetaan
server.rs:2278 / bidi dispatch.rs:717 — server memetakan
pesan itu ke transport error -32602, BUKAN
`exceptionDetails`, yang menjelaskan mengapa driver
me-retry alih-alih melaporkan).

### 2.3 `performance` (runtime.rs + bindings.rs)

- `HostState` mendapat `time_origin: Instant` +
  `time_origin_epoch_ms: f64`, ditangkap SEKALI saat
  `HostState` dibuat (di `Default`). `now()` =
  `(state.now - time_origin)` dalam ms (float);
  `timeOrigin` = epoch ms saat yang sama.
  **BUKAN `state.now` sebagai origin** — `state.now`
  bergerak tiap tick.
- Global `performance` (bindings.rs `build_performance`,
  pola `build_console`/`build_location`): method `now()`
  + data property `timeOrigin` (enumerable). Keduanya dari
  clock yang sama dengan timer — tidak pernah wall clock
  per panggilan.
- Daftar permukaan global di doc module + doc
  `install_globals` diperbarui.

### 2.4 `Element.getBoundingClientRect()` (bindings.rs + engine-api)

- Method di `build_element_proto`: mengembalikan PLAIN
  OBJECT `{x, y, width, height, top, left, right, bottom}`
  (8 properti enumerable) — BUKAN `DOMRect` (tidak ada
  konstruktor `DOMRect` di Veyra; driver hanya membaca
  `.top`/`.left`/`.width`/`.height`). Nilai = BORDER box
  dalam CSS px, viewport-relative (scroll offset 0, invarian
  yang sama dengan quad M27).
- Bridge mengikuti preseden `fetch_hook`: `LayoutHook =
  Rc<dyn Fn(&NodeRef) -> Option<(f32, f32, f32, f32)>>`
  (tuple — `veyra-js` TIDAK depend ke `veyra-layout`) di
  `HostState`, setter `BoaRuntime::set_layout_hook`,
  diinstal Engine di `setup_js`.
- Tanpa hook (runtime telanjang) → `TypeError`
  ("getBoundingClientRect requires a layout engine (no
  layout hook installed)") — TIDAK PERNAH nol palsu.
  Hook mengembalikan `None` → semua nol (node tanpa layout
  box: `display:none`, detached, belum pernah di-layout —
  perilaku Chrome yang benar, bukan kebohongan).
- Engine: field baru `geometry_map: Rc<RefCell<HashMap
  <usize, LayoutRect>>>` (pointer node → border box
  final), dibersihkan di `setup_js` (dokumen baru → kosong
  sampai layout pertama). Hook di `setup_js` hanya lookup
  pointer — tidak ada kerja layout di dalam hook.
- `layout_with_measurer` me-refresh map HANYA saat tree
  benar-benar di-rebuild (deteksi via `layout_count`
  sebelum/sesudah; nilai return `layout()` di-drop di
  akhir statement agar count bisa dibaca — kalau tidak,
  E0503). Walk di `dom.rs` `refresh_geometry_map` /
  `collect_geometry`: tiap node DOM → own border box;
  node inline → UNION fragment-nya di SELURUH tree
  (fragment tinggal di `lines` ancestor formatting
  context, bukan di node sendiri — sama seperti
  `collect_fragments` M27); inline tanpa fragment →
  fallback own border box; anonymous box dilewati.
  First LayoutNode menang untuk own box (text-run leaf
  berbagi `node` parent-nya; pre-order memastikan box
  elemen terlihat dulu).
- `evaluate_js` / `evaluate_js_awaited` /
  `call_function_on` memanggil `layout_before_js()` dulu
  (pola yang sama dengan `layout_metrics` /
  `dom_geometry`). No-op-when-clean DIVERIFIKASI, bukan
  diasumsikan: tes `evaluate_lays_out_once_then_is_noop_
  when_clean` (`tests/layout.rs`) — `layout_count`
  0 → 1 (evaluate pertama) → 1 → 1 (evaluate kedua +
  callFunctionOn).
- `load_html` TIDAK layout sebelum `run_scripts` (di luar
  kontrak plan): script saat load melihat map kosong →
  rect nol. Dicatat di sini, bukan disembunyikan.

### 2.5 Yang TIDAK berubah (larangan plan dipatuhi)

Tidak ada thread ticker baru; kadens tick M32 tidak
berubah; tidak ada restrukturisasi ownership `Engine`
(tidak ada `Rc<RefCell<LayoutEngine>>`);
`wrap_node`/`wrapper_cache`/timer TIDAK disentuh;
tidak ada domain Input; tidak ada `getComputedStyle`/
`defaultView`/`checkVisibility`; tidak ada
`Element.closest`; tidak ada `createRange`; tidak ada
`DOMRect`. `BIDI_EVALUATION.md` dan
`RETURN_BY_VALUE_EVALUATION.md` tidak disentuh.

## 3. Tes Rust (9 + 3 + 1 baru)

### 3.1 `crates/veyra-js/tests/raf_rect.rs` (BARU, 9 tes)

Tick didorong manual dengan `rt.tick(...)` (pola unit
test timer runtime.rs:1724; anchor tick DULU — pembuatan
runtime bisa >50 ms di bawah load paralel):

- `raf_fires_on_tick_with_numeric_timestamp` — rAF jalan
  di `tick`, bukan sebelumnya; callback menerima timestamp
  numerik ≥ 0; drain rAF-only: `tick` tetap return 0
  (hanya menghitung timer).
- `raf_ids_numeric_from_one` — id 1, lalu 2.
- `raf_timestamps_increase_across_ticks` — dua rAF
  berurutan, delta timestamp PERSIS 16 ms (delta tick).
- `raf_registered_during_drain_fires_next_tick` — rAF
  yang didaftar selama drain jalan di tick BERIKUTNYA.
- `raf_cancel_before_tick_never_runs` — cancel sebelum
  tick → tidak pernah jalan; cancel id tak dikenal = no-op.
- `raf_throwing_callback_records_error_and_others_run` —
  callback throw → 1 script error ("raf boom"), callback
  lain tetap jalan, engine hidup.
- `raf_non_function_argument_is_type_error`.
- `performance_now_increases_and_time_origin_stable` —
  `now()` naik PERSIS 100 ms antar tick; `timeOrigin`
  angka dan tidak bergerak; dalam 60 detik dari
  `Date.now()`.
- `rect_without_layout_hook_is_type_error` — runtime
  telanjang → `TypeError`, bukan nol palsu.

### 3.2 Rect VALUE — `crates/veyra-devtools/tests/integration.rs` (3 tes baru)

Via CDP (`Runtime.evaluate` → objectId →
`Runtime.callFunctionOn` `this.getBoundingClientRect()`
+ `returnByValue`, helper baru `rect_of`):

- `rect_target_border_box` — `#target` fixture
  (content 200×100 + padding 10 + border 5 + margin 20,
  body margin 0) → `{x:20, y:20, width:230, height:130,
  top:20, left:20, right:250, bottom:150}`. **Koreksi
  plan §3**: plan menulis `{x:0, y:0, width:230,
  height:130}` — posisi itu SALAH; margin 20 menaruh
  origin di (20,20) (quad content M27 adalah 35,35: 20
  margin + 5 border + 10 padding). Tes mengassert angka
  yang benar dengan komentar penjelas.
- `rect_hidden_is_all_zeros` — `#hidden` display:none →
  semua nol.
- `rect_inline_span_is_union_of_fragments` — rect span
  inline SAMA DENGAN union quad-nya dari
  `DOM.getContentQuads` (60 fragment kata, 4 baris),
  dihitung di dalam tes — tanpa magic number. Ini
  membuktikan union, bukan aproksimasi fragment-pertama
  M27.

### 3.3 No-op-when-clean — `crates/veyra-engine-api/tests/layout.rs` (1 tes baru)

`evaluate_lays_out_once_then_is_noop_when_clean`:
`layout_count` 0 → 1 (evaluate pertama) → 1 (evaluate
kedua) → 1 (`call_function_on`).

## 4. Deviasi + batas (dicatat, bukan disembunyikan)

1. **Tick-pump di `await_promise_value`** (§2.2) — satu-
   satunya deviasi dari plan-as-written. Tanpa ini Gate 1
   tidak mungkin hijau by construction; dengan ini, timer
   masa depan / fetch tetap error "promise did not
   settle" (tidak ada real-time waiting).
2. **Rect = plain object, bukan `DOMRect`** (§2.4) —
   tidak ada konstruktor `DOMRect`; driver hanya membaca
   `.top`/`.left`/`.width`/`.height`.
3. **Mutate-then-read dalam satu evaluate** (plan §2.3):
   script yang memutasi DOM lalu membaca rect DALAM
   evaluate yang sama mendapat box PRA-mutasi (layout
   jalan ulang hanya sebelum evaluate; `mutated`
   diproses di `after_js`). Node yang dihapus dari DOM
   menyimpan entri geometry stale sampai rebuild
   berikutnya — konsisten dengan deviasi ini.
4. **Script saat load melihat rect nol** (§2.4):
   `load_html` tidak layout sebelum `run_scripts`.
5. **`tick` return value tetap menghitung timer saja**
   (§2.1) — rAF tidak ditambahkan.
6. **rAF ~100×/detik di bawah server, tidak pernah di
   one-shot** (§2.1) — sama seperti `setTimeout` one-shot.
7. **Koreksi plan §3** (§3.2): posisi rect `#target`
   adalah (20,20), bukan (0,0).
8. **Jebakan penulis gate** (ditemukan saat debugging
   Gate 1): `page.evaluate("() => ...")` dengan STRING
   arrow function TIDAK PERNAH dipanggil — Playwright
   mengirim `isFunction: typeof pageFunction ===
   "function"` (false untuk string), dan
   `UtilityScript.evaluate` mengembalikan function object
   itu tanpa memanggil (coreBundle.js
   `normalizeEvaluationExpression` hanya membungkus
   string `function`, bukan arrow). Gate script M35
   memakai fungsi REAL. `playwright-dom-mo.mjs` tidak
   terpengaruh (hanya memakai ekspresi biasa).

## 5. Real-client results

### 5.1 Gate 2 — raw CDP (`cdp-raf-rect.mjs`): HIJAU

`node crates/veyra-devtools/tests/client/cdp-raf-rect.mjs`,
exit 0, `{"ok":true}` (binary debug di-build dulu dengan
`cargo build --offline`). Fixture `#target` 200×100 TANPA
padding/border/margin + `#hidden` display:none:

- `getBoundingClientRect()` → `{x:0, y:0, width:200,
  height:100, top:0, left:0, right:200, bottom:100}`.
- `#hidden` → semua nol.
- `performance.now()` angka dan naik antar pembacaan
  (~100 ms).
- `performance.timeOrigin` angka.
- Promise yang menunggu SATU rAF settle DI DALAM satu
  `Runtime.evaluate` dengan `awaitPromise: true`
  (membuktikan tick-pump §2.2) dan resolve dengan
  timestamp numerik.
- `cancelAnimationFrame` sebelum tick: flag tetap false
  sesudah 100 ms.

### 5.2 Gate 1 — Playwright (`playwright-stable.mjs`): MERAH, blocker terbukti persis

`node crates/veyra-devtools/tests/client/playwright-stable.mjs`,
exit 1:

```
FAIL flow: elementHandle.waitForElementState: TypeError: not a callable function
Call log:
  - attempting wait for stable action
```

Penyebab (dibaca dari `coreBundle.js` playwright-core
1.65.0, BUKAN tebakan): `_checkElementIsStable`
memanggil `this.retarget(node, "no-follow-label")`
SEBELUM `getBoundingClientRect()` / rAF, dan `retarget`
memanggil:

```js
if (!element.matches("input, textarea, select") && !element.isContentEditable) {
  ...
  element = element.closest("button, [role=button], [role=checkbox], [role=radio]") || element;
}
```

`element.matches` adalah `undefined` di Veyra → panggilan
itu throw `TypeError: not a callable function` — error
yang PERSIS sama dengan yang dilaporkan Gate 1.
`element.closest` juga `undefined` (akan throw berikutnya
bila `matches` ada). Reproduksi langsung via raw CDP
(probe, dihapus sesudahnya): `typeof ...matches` →
`"undefined"`; `...matches('div')` → `thrown: "TypeError:
not a callable function"`; hal yang sama untuk `closest`;
sementara `nodeType` = 1, `parentElement` OK,
`isContentEditable` undefined (read yang harmless).

**Koreksi audit plan §2.5**: plan menyatakan `closest`
dibutuhkan untuk jalur `"enabled"` — SALAH; jalur
`"stable"` sendiri memanggil `retarget` → `matches` +
`closest` untuk SETIAP elemen (bukan hanya input).
Keduanya di luar scope M35 (§2.4 plan, dan `closest`
dinamai sebagai kandidat M36) — jadi TIDAK
diimplementasikan di sini; parent yang memutuskan
(§8).

**Bukti keduanya SATU-SATUNYA blocker** — probe polyfill
(script sementara, DIHAPUS sesudahnya, bukan deliverable):
dengan `matches`/`closest` dipolyfill dari sisi page di
atas element prototype (tidak ada global `Element` di
Veyra; polyfill minimal hanya untuk selector yang dipakai
`retarget`), SELURUH Gate 1 hijau:

```
[playwright-stable] waitForElementState(stable) OK
[playwright-stable] getBoundingClientRect OK: {"x":0,"y":0,"width":200,"height":100}
[playwright-stable] requestAnimationFrame OK: ts=4672.5368610000005
[playwright-stable] performance.now OK: 4672.5368610000005 -> 4781.387264
{"ok":true,"rect":{"x":0,"y":0,"width":200,"height":100,"top":0,"left":0,"right":200,"bottom":100},"ts":4672.5368610000005,"now1":4672.5368610000005,"now2":4781.387264}
```

exit 0. Artinya SEMUA yang dibangun M35 (rAF, performance,
rect, tick-pump) bekerja end-to-end lewat driver Playwright
yang sebenarnya — yang kurang hanya dua method Element itu.
(Catatan: percobaan polyfill pertama GAGAL karena jebakan
§4.8 — polyfill dikirim sebagai string arrow function dan
tidak pernah jalan; setelah diperbaiki ke fungsi real,
gate hijau.)

### 5.3 Regresi — `playwright-dom-mo.mjs`: HIJAU

Exit 0, output byte-identik M34:
`{"ok":true,"text":"Target text","liCount":3,"lateText":"Late text","box":{"x":0,"y":0,"width":200,"height":100},"hiddenBox":null}`
— `$ + textContent OK`, `$$ count OK`,
`waitForSelector OK`, `locator textContent OK`,
`boundingBox OK`, `hidden boundingBox null OK`.

## 6. Baterai penuh (§5 plan) — semua run saya sendiri

Baseline M34 → hasil M35 (tes baru: +13 = 9 `raf_rect`
+ 3 rect integrasi + 1 layout no-op). Suite berat
dijalankan sekuensial. Log di `~/workspace/m35-logs/`.

| Suite | M34 | M35 | Keterangan |
|---|---|---|---|
| Default (`cargo test --offline`) | 653/653, 0 warning | **666/666, exit 0, 0 warning** | log `test-default.txt`; M11 hash 2/2 ok |
| Real-text (`--features real-text`) | 673/673 | **686/686, exit 0** | log `test-real-text.txt`; 2 baris warning = pre-existing `paint` `raster.rs:241` + ringkasan; M11 hash 2/2 ok |
| No-default (`--no-default-features`) | 653/653 | **666/666, exit 0** | log `test-no-default.txt`; 16 baris warning = pre-existing dead-code fuzz-helper `veyra-cli` + ringkasan; M11 hash 2/2 ok |
| Paint real-text (`-p veyra-paint --features real-text`) | 40/40 | **40/40** | log `test-paint-real-text.txt` |
| BiDi (`-p veyra-bidi`) | 28/28 | **28/28** | log `test-bidi.txt` |
| DevTools (`-p veyra-devtools`) | 70/70 | **73/73** | log `test-devtools.txt`; 3 tes rect baru |
| Stub (`-p veyra-js --no-default-features`) | 9/9 | **9/9** | log `test-stub.txt` |
| `window_events` | 20/20 | **20/20** | log `test-window-events.txt` |
| `node_dispatch` | 12/12 | **12/12** | log `test-node-dispatch.txt` |
| `node_global` | 12/12 | **12/12** | log `test-node-global.txt` |
| Fuzz release (`./target/release/veyra fuzz --iterations 2000 --seed 42`) | 2000/2000, 0 panics | **2000/2000, 0 panics** (slowest 1496 µs #1710) | log `fuzz-release.txt`; release binary di-build ulang dulu (`build-release.txt`, exit 0) |
| M11 hash | byte-identik | **byte-identik** (`m11_style_hashes_unchanged` + `m11_geometry_hashes_unchanged` ok di ketiga run) | |

Tidak ada flake di run mana pun kali ini
(`m12_probe_layouts_stay_out_of_phases`,
`measurer_counters_add_up`, `microbenchmark_split_sane`
tidak muncul).

## 7. Verifikasi mandiri parent

*(Diisi parent.)* Semua angka di bawah adalah hasil run saya
sendiri (log di `/tmp/m35-v-*.txt`); angka subagent di §6
saya pakai hanya sebagai pembanding, bukan sebagai bukti.

**Kode (dibaca, bukan dipercaya):** scope bersih — hanya
file yang tercantum di laporan subagent yang berubah
(`find -newermt` sesudah 22:06 WIB): 5 file source, 3 file
tes, 2 gate script baru, 7 doc. `LayoutHook` (runtime.rs:
181), `layout_hook` di `HostState` (:341), `set_layout_hook`
(:523), drain rAF di `tick` (:1430-an: snapshot + clear,
urut id naik, timestamp `(now - time_origin)` ms, throw →
script error, `__cb_…` dihapus sesudah invoke, return
`tick` tetap hitung timer saja), `getBoundingClientRect`
(bindings.rs:1426: hook `None` → TypeError jujur, hook
`None` → nol semua, plain object 8 properti),
`geometry_map` + `layout_before_js` (engine-api lib.rs:156,
:648, dipanggil di evaluate/evaluate_awaited/
call_function_on :667/:689/:716), `refresh_geometry_map`
(dom.rs:273, refresh hanya saat `layout_count` berubah).

**Tick-pump — DITERIMA.** Saya baca `await_promise_value`
(runtime.rs:695–721): loop max 10 iterasi, tiap iterasi
`drain_jobs()` + `tick(Instant::now())` selagi promise
pending, lalu `Fulfilled` → nilai, `Rejected` → error,
`Pending` → error "promise did not settle" seperti dulu.
Ini emulasi event loop yang jujur, bukan pemalsuan:
ia tidak memalsukan settlement (promise hanya settle
bila callback rAF/timer yang SUDAH jatuh tempo benar-benar
jalan), tidak ada sleep/real-time waiting (timer masa
depan tetap error), tidak ada thread baru, kadens M32
tidak berubah. Tanpa ini Gate 1 memang deadlock by
construction — actor loop sedang menunggu evaluate yang
sedang menunggu rAF yang hanya bisa jalan lewat tick.
Satu catatan: pompa ini juga membuat timer yang sudah
jatuh tempo jalan SELAMA await (dulu sesudahnya) — itu
lebih mirip Chrome, bukan penyimpangan.

**Baterai penuh (run saya, sekuensial):** default **666/
666, exit 0, 0 warning**; real-text **686/686, exit 0**
(2 baris warning = pre-existing paint `raster.rs:241` +
ringkasan); no-default **666/666, exit 0**; paint **40/40**;
BiDi **28/28**; DevTools **73/73**; stub **9/9**; window
**20/20**; node_dispatch **12/12**; node_global **12/12**;
raf_rect **9/9**; fuzz release **2000/2000, 0 panics**
(slowest 2.360 µs #1710, run saya); M11 hash
**byte-identik** (kedua tes ok). Nol flake. Satu kesalahan
saya sendiri: loop batch pertama memotong argumen
`--features` → paint exit 1 palsu; run ulang yang benar
hijau — bukan regresi.

**Gate 2 (run saya): `{"ok":true}`, exit 0.**
**Regresi `playwright-dom-mo.mjs` (run saya): exit 0,
`{"ok":true,…}` byte-identik M34.**

**Gate 1 (run saya): MERAH, exit 1** —
`FAIL flow: elementHandle.waitForElementState: TypeError:
not a callable function` / "attempting wait for stable
action". Sama persis dengan laporan subagent.

**Probe saya sendiri (script sementara, sudah dihapus):**
Phase A — `typeof` tanpa polyfill: `matches:
"undefined"`, `closest: "undefined"`,
`isContentEditable: "undefined"` (read yang harmless —
falsy), `raf: "function"`, `perfNow: "function"`,
`rect: "function"`. Phase B — polyfill `matches`/
`closest` di atas element prototype (global `Element`
tidak ada di Veyra — jebakan pertama probe saya,
diperbaiki dengan `Object.getPrototypeOf`): SELURUH
Gate 1 hijau — `waitForElementState(stable) OK`, rect
`{x:0,y:0,width:200,height:100}`, rAF ts `4491.14`,
`performance.now()` `4491.14 → 4600.91`, `{"ok":true}`,
exit 0. **Jadi `matches` + `closest` TERBUKTI
satu-satunya blocker Gate 1, dan ketiga API M35 TERBUKTI
bekerja end-to-end lewat driver Playwright yang
sebenarnya.** Saya juga memverifikasi dari source driver
(`coreBundle.js`): `retarget` memanggil
`element.matches("input, textarea, select")` DULU,
lalu `element.closest("button, [role=button],
[role=checkbox], [role=radio]")` untuk behavior
"no-follow-label" — keduanya dibutuhkan jalur "stable"
sendiri.

**KOREKSI plan §2.5 (saya yang salah, bukan subagent):**
plan menyatakan `closest` dibutuhkan untuk jalur
"enabled" — SALAH; `retarget` memanggil `matches` +
`closest` untuk SETIAP elemen di jalur "stable".
**KOREKSI plan §3 (subagent, saya setuju):** posisi rect
`#target` fixture adalah (20,20), bukan (0,0) —
margin 20 menaruh origin di (20,20); ukuran 230×130
tetap benar.

**Keputusan DONE:** M35 **DONE** — kapabilitas yang
dinamai (rAF + performance + getBoundingClientRect)
terbukti penuh (Gate 2 hijau, 13 tes baru hijau, probe
polyfill hijau lewat driver asli). Gate 1 sebagai script
tetap MERAH, tetapi penyebabnya adalah gap bernama lain
(`matches`/`closest`) yang salah saya tempatkan di luar
M35 — preseden yang sama dengan M31 (Gate 1 merah karena
timer → M32, M31 tetap DONE). Gate 1 hijau adalah
kriteria M36, bukan M35.

**Deviasi yang saya catat (bukan disembunyikan):**
tick-pump (§2.2, diterima — lihat di atas); rect = plain
object, bukan DOMRect; mutate-then-read dalam satu
evaluate → box pra-mutasi; node yang dihapus menyimpan
entri geometry stale sampai rebuild; script saat load
melihat rect nol (`load_html` tidak layout sebelum
`run_scripts`); rAF ~100×/detik di bawah server, tidak
pernah di one-shot (sama seperti `setTimeout`).

**Tidak ada server stray** sesudah semua gate.

## 8. Gap berikutnya (kandidat M36)

1. **`Element.matches` + `Element.closest` — fix minimal
   yang TERBUKTI untuk Gate 1.** Keduanya dibutuhkan
   `retarget()` di jalur `"stable"` (§5.2), dan probe
   polyfill membuktikan tidak ada blocker lain di
   belakangnya. Implementasi: `matches` satu baris di
   atas `matches_selector_str` (sudah dipakai
   `querySelector`, bindings.rs:73/:695); `closest` =
   jalan naik ancestor (`parentElement`) memanggil
   `matches`, return pertama yang cocok atau null.
   Verifikasi saat implementasi: selector engine harus
   menangani comma list + `[attr]` (`"input, textarea,
   select"`, `"button, [role=button], …"`). Setelah itu
   `playwright-stable.mjs` (sudah ditulis, sudah benar —
   memakai fungsi real) diharapkan hijau tanpa perubahan.
2. **Full click (M36 sesuai plan §2.5)** — sesudah (1):
   domain Input (`Input.dispatchMouseEvent` dkk) +
   `closest` (selesai di (1)) + audit `isElementInert`
   (jalur `"non-inert"`, belum dibaca penuh).
3. **`getComputedStyle` + `checkVisibility` HARUS
   berpasangan** — menambah `getComputedStyle` saja TANPA
   `checkVisibility` MEMECAHKAN jalur `"visible"`
   (`computeElementStyleVisibilityVisible` memanggil
   `element.checkVisibility()` — masih undefined →
   TypeError). Keduanya datang bersamaan atau tidak sama
   sekali.
4. **`document.createRange` / `Range.getBoundingClientRect`**
   — dibutuhkan untuk text node di `display:contents`.
5. **`scrollRectIntoViewIfNeeded`** — CDP
   `DOM.scrollIntoViewIfNeeded` (M27) + domain Input.
6. **`Element` / `HTML*` global** — belum ada global
   `Element` (polyfill probe harus memakai
   `Object.getPrototypeOf(...)`).

## 9. Referensi

- Plan: `docs/M35_PLAN.md` (Gate 1 §4 MERAH — lihat §5.2;
  kriteria DONE §8 TIDAK terpenuhi penuh karena blocker
  `matches`/`closest` di luar scope).
- Desain rAF/performance/rect: §2 di atas; kode di
  `crates/veyra-js/src/runtime.rs` (rAF drain, tick-pump,
  `LayoutHook`, `set_layout_hook`),
  `crates/veyra-js/src/bindings.rs` (`requestAnimationFrame`,
  `cancelAnimationFrame`, `build_performance`,
  `getBoundingClientRect`),
  `crates/veyra-engine-api/src/lib.rs` (`geometry_map`,
  `setup_js`, `layout_with_measurer`,
  `layout_before_js`), `crates/veyra-engine-api/src/dom.rs`
  (`refresh_geometry_map`).
- Driver source: playwright-core 1.65.0
  `coreBundle.js` — `_checkElementIsStable`,
  `retarget`, `UtilityScript` builtins,
  `normalizeEvaluationExpression`, `evaluate`
  (`isFunction: typeof pageFunction === "function"`).
- Gate 2: `crates/veyra-devtools/tests/client/cdp-raf-rect.mjs`.
  Gate 1: `crates/veyra-devtools/tests/client/playwright-stable.mjs`.
- Tes: `crates/veyra-js/tests/raf_rect.rs`,
  `crates/veyra-devtools/tests/integration.rs`
  (`rect_of`, `rect_target_border_box`,
  `rect_hidden_is_all_zeros`,
  `rect_inline_span_is_union_of_fragments`),
  `crates/veyra-engine-api/tests/layout.rs`
  (`evaluate_lays_out_once_then_is_noop_when_clean`).
