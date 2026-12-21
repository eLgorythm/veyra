# M41 — Runtime JS per-tab

Status: **DONE — SELESAI & terverifikasi mandiri
2026-11-09.** Gate 1 `playwright-multitab.mjs` HIJAU,
Gate 2 `cdp-multitab.mjs` HIJAU, regresi 6 Gate 1 + 16
Gate 2 hijau byte-identik, baterai 810/810 default,
830/830 real-text, 810/810 no-default, devtools 101/101,
fuzz 2000/2000, M11 hash identik. Temuan M40 DITUTUP:
state JS kini terisolasi per-tab.

## 1. Tujuan

Satu `BoaRuntime` per tab. Sesudah M41, skrip di tab A tidak
lagi membaca atau bertindak pada state tab B:

- `evaluate` / `callFunctionOn` / `serialize_object` /
  `get_properties` / `resolve_object` memakai runtime tab
  tujuan, bukan tab terakhir dinavigasi.
- `setTimeout` / `setInterval` / `requestAnimationFrame` /
  `MutationObserver` tab latar tetap jalan (tick semua
  runtime, bukan cuma tab aktif).
- Dispatch mouse/key/touch memakai runtime + geometry map +
  style snapshot tab tujuan.
- `navigator.maxTouchPoints` per-tab (bukan nilai engine
  global yang diteruskan ke runtime yang kebetulan aktif).
- Menutup tab membuang runtime-nya (timer berhenti, memori
  bebas).

Kriteria DONE (§7): Gate 1 `playwright-multitab.mjs` HIJAU
+ Gate 2 `cdp-multitab.mjs` HIJAU + semua regresi Gate 1/2
lama byte-identik + baterai vs baseline pasca-M40.

## 2. Temuan audit (semua diverifikasi parent dari source)

### 2.1 Akar masalah

1. `Engine` memegang SATU `js_runtime: Option<BoaRuntime>`
   (`crates/veyra-engine-api/src/lib.rs:175`), dibuat ulang
   oleh `setup_js` di setiap navigasi (lib.rs:1672, 1798),
   `None` sebelum load pertama.
2. `switch_to_tab` (`crates/veyra-core/src/browser.rs:192`)
   hanya mengganti indeks `active` — tidak ada runtime swap.
3. Semua entry point JS memakai `self.js_runtime`: 24 situs
   di ~13 fungsi — `setup_js` (510, 713, 723, 729),
   `after_js` (749), `set_max_script_bytes` (794),
   `run_scripts` (858), `script_errors` (887),
   `console_logs` (896), `tick_js` (910), `evaluate_js`
   (946), `evaluate_js_awaited` (968), `call_function_on`
   (995), `serialize_object` (1016), `dispatch_event`
   (1052), `set_touch_emulation` (1193),
   `dispatch_key_event` (1464), `insert_text` (1476),
   `apply_viewport` (2204). Plus `dom.rs` (~6 situs:
   `dom_registry` + runtime di `dom_resolve_node` dkk).
4. Bukti empiris (probe M40, script sementara, dihapus):
   `window.__marker` bocor antar-tab; dispatch touch CDP
   mentah ke target default sesudah navigasi tab hasTouch
   reply `{}` sukses tapi NOL event di kedua halaman.

### 2.2 Yang sudah per-runtime (gratis kalau runtime dipindah)

Semua state JS sudah hidup di dalam `BoaRuntime` /
`HostState` (`crates/veyra-js/src/runtime.rs:723`):
`listeners`, `window_listeners`, `timers`,
`raf_callbacks`, `observers` (+ `next_observer_id`),
`wrapper_cache`, `input_state`, `active_element`,
`time_origin`, `viewport` (Cell), `max_touch_points`
(Cell), `mutated`, `next_ref_id`, `refs`, `console_logs`,
`script_errors`, plus hook-hook (`layout_hook`,
`style_hook`, `hit_test_hook`, `fetch_hook`,
`module_fetch_hook`) dan `module_loader` (parse cache
per-runtime, M10). Memindahkan runtime per-tab
memindahkan SEMUA itu dengan benar tanpa perubahan
logika di dalamnya.

`BoaRuntime::tick` (runtime.rs:1845) sudah menembak timer
due + drain rAF + `drain_jobs()` (microtask /
MutationObserver GenericJob, M23) + `drain_staging()`
— semua per-runtime. Tidak ada pekerjaan observer di
sisi engine.

### 2.3 State engine yang ikut pindah ke per-tab

| Field (lib.rs) | Alasan |
|---|---|
| `dom_registry` | Di-clear tiap load (1670, 1790); node id per dokumen. Dua tab berbagi registry = id tab A terhapus saat tab B navigasi. |
| `geometry_map` | Di-clear di `setup_js`; hook `getBoundingClientRect` + `hit_test` menangkap Rc-nya. Layout hanya refresh map saat rebuild (`layout_with_measurer`, ~2255) — tanpa map per-tab, evaluate di tab A sesudah layout tab B membaca kotak tab B (atau nol, karena cache layout tidak rebuild). |
| `style_snapshot` | Sama: di-clear di `setup_js`; hook `getComputedStyle`/`checkVisibility` menangkap Rc-nya. |
| `active_touches` (M40) | Di-clear di `setup_js`; sentuhan aktif milik dokumen. |
| `scripts_run` | Guard run-once per dokumen; di-reset `setup_js`. |
| `network_log` (M39) | "Emptied on every navigation" — navigasi tab B hari ini mengosongkan log tab A; `take_network_events` (1626) membaca log tunggal. |
| `current_loader_id` | Per navigasi; `after_js` mencatat fetch ke log dengan loader id ini (765). |
| `network_hook_records` (sink) | Rc bersama — fetch dari tab A bisa terdrain ke log tab B di `after_js` (761–768). Harus sink per-tab (dibuat di `setup_js_for`, dipasang ke hook runtime tab itu). |
| `max_touch_points` | Nilai engine global + diteruskan ke runtime yang aktif (1186–1198). Ini bug laten: tab yang dinavigasi SESUDAH toggle mewarisi nilai yang salah. Jadi per-tab. |
| `js_setup_errors` | Kegagalan konstruksi runtime milik tab itu. |

### 2.4 Yang TETAP engine-global (dengan alasan)

- `http_client`, `resource_loader`, `image_cache`:
  cache/cookie bersama — benar, Chrome juga berbagi
  network stack antar-tab satu profil.
- `fetched_sheets`, `script_sources`: cache kunci-URL,
  dipakai lintas navigasi — benar.
- `style_engine`, `layout_engine`, `paint_engine`,
  `compositor`: sudah sadar-dokumen — style rebuild saat
  `style_doc_ptr != ptr` (1509), layout rebuild saat
  dokumen berubah. Tidak ada state JS di sini.
- Viewport (`resize`/`apply_viewport`), `color_scheme`,
  `reduced_motion`: ukuran + media jendela, bersama
  semua tab. Per-tab emulation = milestone lain.
- `loaded_resources`, `resource_errors`,
  `resource_errors_synced`, `last_http_status`: transient
  per navigasi; pembacanya hanya tes + CLI tepat sesudah
  navigasi tab aktif (dicek: tidak ada pembaca lintas
  tab). Tetap global.
- `pending_loader_id`: TETAP global — perintah actor
  diserialisasi di satu thread engine, mint → navigate →
  consume selalu berurutan; tidak ada dua navigasi
  bersamaan.
- `init_scripts`: TETAP engine-global (deviasi M21 yang
  didokumentasi). `Page.addScriptToEvaluateOnNewDocument`
  per-target adalah follow-up tersendiri, BUKAN bagian
  M41 — `run_scripts` tetap membaca daftar global.
- `module_resources` sink: transient per `run_scripts`,
  di-drain di tempat. Tetap global.

### 2.5 Routing actor sudah benar bentuknya

Semua `*_on_tab` helper di `actor.rs` sudah switch tab
dulu baru memanggil method Engine — jadi method Engine
tetap boleh bekerja pada tab AKTIF; yang berubah hanya
dari mana runtime-nya diambil. Command yang membawa
`target_id` (sudah): Evaluate, CallFunctionOn,
SerializeObject, Screenshot, LayoutMetrics,
GetResponseBody, DispatchMouseEvent/KeyEvent/TouchEvent,
InsertText, Navigate, Reload, CloseTarget, CreateTarget.
BiDi adalah front-end tipis di `EngineActor` yang sama
(`veyra-bidi/src/server.rs:38`) — perbaikan ini otomatis
mencakup BiDi.

### 2.6 Tick: hanya tab aktif yang jalan hari ini

Cabang `recv_timeout` actor (actor.rs:1366): `tick_js`
hanya menembak runtime aktif — komentarnya sendiri
menulis "Only the active tab ticks". Timer tab latar
tidak pernah jalan. Cabang yang sama me-broadcast
network events hanya untuk tab aktif.
Biaya idle per runtime (M32, terukur, debug): median
~7,6 µs/tick → 100 tick/detik ≈ 0,8 ms CPU/detik per
runtime. Tick semua runtime = N × itu. Tanpa throttle
di M41 (Chrome men-throttle tab latar ke 1/detik —
dicatat sebagai deviasi, bukan dibangun di sini).

### 2.7 Emulasi sentuh: arm CDP tidak membawa target

`Emulation.setTouchEmulationEnabled` (server.rs:3032)
memanggil `actor.set_touch_emulation(enabled, max)`
TANPA target — engine tidak bisa menyimpan per-tab
tanpa perubahan arm. Arm harus meneruskan target sesi
(`require_target`, seperti arm lain).

### 2.8 Batas arsitektur

`Tab` TIDAK bisa memegang runtime: `veyra-core`
bergantung HANYA pada `veyra-dom` + `veyra-html`
(`crates/veyra-core/Cargo.toml`). Map runtime harus
hidup di `Engine` (`veyra-engine-api`), kunci = id tab.
Tidak ada nama bentrok: `TabJs`/`TabRuntime`/`tab_js`/
`js_runtimes` belum ada di workspace.

### 2.9 Biaya terukur (probe parent, debug build)

Server devtools, RSS `/proc/<pid>/status`:
baseline 1 tab 31.364 KiB → 4 tab about:blank
33.484 KiB → **≈530 KiB per tab** (BoaRuntime +
dokumen kosong + bookkeeping tab), pembuatan ≈13 ms
per tab. Ini LANTAI, bukan langit-langit: halaman
nyata (listener, timer, wrapper, cache modul) lebih
mahal; angka release bisa berbeda — ukur ulang di M41.
Untuk konteks: satu tab Chrome nyata orde 10–100 MB,
jadi 0,5 MB/tab bukan alasan menunda.

## 3. Desain

### 3.1 Struct baru `TabJs` (engine-api lib.rs)

```rust
pub struct TabJs {
    runtime: BoaRuntime,
    dom_registry: DomRegistry,
    geometry_map: Rc<RefCell<HashMap<usize, LayoutRect>>>,
    style_snapshot: Rc<RefCell<HashMap<usize, Rc<ComputedStyle>>>>,
    active_touches: HashMap<i64, ActiveTouch>,
    scripts_run: bool,
    network_log: NetworkLog,
    current_loader_id: String,
    network_sink: Rc<RefCell<Vec<NetworkFetchRecord>>>,
    max_touch_points: u32,
    js_setup_errors: Vec<JsError>,
}
```

Field Engine yang DIGANTI oleh `js_runtimes: HashMap<u64, TabJs>`:
`js_runtime`, `dom_registry`, `geometry_map`,
`style_snapshot`, `active_touches`, `scripts_run`,
`network_log`, `current_loader_id`,
`network_hook_records`, `max_touch_points`,
`js_setup_errors`. Semua situs §2.1 butir 3 + dom.rs
beralih ke accessor di bawah — tidak ada lagi akses
langsung ke field-field itu.

### 3.2 Accessor

- `fn tab_js(&mut self) -> &mut TabJs` — tab AKTIF,
  dibuat malas (lazy) bila belum ada (§3.3). Semua
  method Engine yang ada (evaluate, dispatch, dst.)
  memakai ini — call site mereka TIDAK berubah,
  karena actor sudah switch dulu.
- `fn tab_js_for(&mut self, id: u64) -> &mut TabJs` —
  tab spesifik, lazy juga. Dipakai jalur tick (§3.5)
  dan `get_response_body` / `take_network_events_for`.
- `fn tab_js_ref(&self, id: u64) -> Option<&TabJs>` —
  baca tanpa membuat (untuk `console_logs` pre-check /
  broadcast).

### 3.3 `setup_js` → `setup_js_for(tab_id)`

- Mengambil dokumen tab `tab_id` (BUKAN via active).
- Membuat `TabJs` segar: `BoaRuntime::new(doc)` +
  map-map kosong + `network_sink` baru.
- Memasang hook seperti sekarang, tapi menangkap Rc
  MILIK TAB itu: `layout_hook`/`style_hook`/
  `hit_test_hook` (menangkap `geometry_map` tab +
  `doc.root` tab — pola penangkapan yang sudah ada di
  setup_js sekarang, sumbernya saja berubah),
  `fetch_hook` + `module_fetch_hook` dengan
  `network_sink` tab itu.
- Meneruskan viewport engine + `max_touch_points`
  TAB itu ke runtime baru.
- Dipanggil dari `navigate()` / `navigate_network()`
  untuk tab yang dinavigasi, dan secara malas dari
  `tab_js_for` bila tab belum punya entry.
- **Kasus malas itu aman:** satu-satunya dokumen yang
  bisa ada tanpa navigasi adalah `about:blank` dari
  `new_tab_in_context` (tidak ada skrip untuk dijalankan)
  — tab yang pernah dinavigasi selalu sudah punya entry
  karena navigate memanggil setup. Bila konstruksi
  runtime gagal, error masuk `TabJs.js_setup_errors`
  dan tab itu tanpa runtime (perilaku lama: `None`).

### 3.4 `run_scripts`, `layout`, `after_js`

- `run_scripts`: memakai runtime tab AKTIF + daftar
  `init_scripts` global (tidak berubah). Guard
  `scripts_run` dibaca/ditulis dari `TabJs` tab aktif.
- `layout_with_measurer`: refresh geometry map TAB
  AKTIF saat rebuild (bukan map global). `computed_styles`
  sudah kunci-pointer-dokumen — tidak berubah.
- `after_js()` (tab aktif) tetap; tambah
  `after_js_for(id)` untuk jalur tick: baca flag
  `mutated` runtime tab itu → `note_dom_mutation()`,
  drain sink tab itu → log tab itu dengan loader id
  tab itu.

### 3.5 Tick semua runtime

`tick_js(now) -> usize`: iterasi id tab ascending
(urutan deterministik), tiap runtime di-tick +
`after_js_for(id)`; kembalikan jumlah total timer
yang fired. TIDAK mengganti tab aktif selama iterasi
(akses via `tab_js_for`, bukan switch).
Cabang `recv_timeout` actor: sesudah `tick_js`,
broadcast network events PER TAB (iterasi tab yang
punya pending — butuh `take_network_events_for(id)`;
`take_network_events()` lama diganti, semua pemanggil
diperbarui). `apply_viewport`: perbarui viewport cell
SEMUA runtime hidup (hari ini cuma runtime aktif —
bug laten yang sama kelasnya).

### 3.6 Emulasi sentuh per-tab

- `EngineCommand::SetTouchEmulation` + `actor.set_touch_emulation`
  mendapat `target_id`; arm server meneruskan target sesi.
- Engine menyimpan ke `TabJs.max_touch_points` tab itu
  + memperbarui cell runtime tab itu bila sudah ada.
- `setup_js_for` meneruskan nilai TAB itu (bukan global).
- Perilaku driver tetap: `Emulation.setTouchEmulationEnabled`
  di sesi hasTouch tidak lagi mengubah `maxTouchPoints`
  tab lain (hari ini mengubah tab yang dinavigasi
  berikutnya — bug laten §2.3).

### 3.7 Menutup tab

Arm `CloseTarget` actor (dan `disposeBrowserContext`
yang menutup banyak tab lewat jalur yang sama) membuang
entry `TabJs` tab itu dari map — timer berhenti,
memori bebas. Bila entry tidak ada (tab tanpa navigasi),
no-op. JANGAN biarkan runtime yatim terus di-tick.

### 3.8 Yang TIDAK berubah

- `HostState` / `BoaRuntime` / `observer.rs` / `events.rs`:
  nol perubahan logika (sudah per-runtime).
- `veyra-core` (Tab/Browser): nol perubahan.
- `veyra-cli` (`veyra js`, `composite`): tetap jalur
  tab-aktif — tidak ada perubahan call site.
- `init_scripts`: tetap global (§2.4).
- Viewport / color scheme / reduced motion: tetap
  global (§2.4).
- `pending_loader_id`: tetap global (§2.4).
- Stub build tanpa `js`: `TabJs.runtime` memakai stub
  yang sama; suite stub 9/9 harus tetap hijau.

## 4. Tes (baru)

- `crates/veyra-engine-api/tests/multitab.rs` (baru,
  ≥10 tes):
  - `marker_isolated`: eval tab A set `__x=1`;
    navigate tab B; eval tab A → `1`, eval tab B →
    `undefined`.
  - `dispatch_isolated`: listener click di tombol tab A;
    dispatch mouse di tab A sesudah tab B dinavigasi →
    listener A jalan, listener B tidak.
  - `timer_fires_on_background_tab`: `setTimeout` 50 ms
    di tab A; `tick_js` berulang tanpa switch ke A →
    callback jalan.
  - `timer_does_not_fire_after_close`: timer di tab A;
    close tab A; tick → tidak jalan.
  - `max_touch_points_per_tab`: set 1 untuk tab A, 0
    untuk tab B; `navigator.maxTouchPoints` dibaca
    per-tab benar; navigasi ulang tab B sesudah toggle
    tab A tetap 0 (bug laten §2.3).
  - `console_logs_per_tab`: `console.log` di A dan B;
    `console_logs()` tab aktif hanya milik tab itu.
  - `object_ids_are_per_tab`: `resolveNode` node yang
    sama-pointer? — tidak: dua node berbeda; assert id
    dari tab A tidak bisa di-resolve di tab B
    ("Could not find object with given id").
  - `geometry_isolated`: `getBoundingClientRect` tab A
    sesudah layout tab B → kotak A (bukan B / bukan nol).
  - `lazy_runtime_for_blank_tab`: tab tanpa navigasi;
    evaluate pertama berhasil (runtime dibuat malas).
  - `two_runtimes_are_independent` (juga di veyra-js):
    dua `BoaRuntime` — set global di satu, baca di
    lain → undefined.
- DevTools integration (baru, ≥6):
  `createTarget` ×2 → evaluate terisolasi;
  `Input.dispatchMouseEvent` terisolasi;
  `Emulation.setTouchEmulationEnabled` per-target;
  `Network.getResponseBody` per-target (body 404 di
  satu tab, unknown id di tab lain);
  `closeTarget` menghentikan timer;
  `Target.getBrowserContexts` tetap konsisten.
- Gate 1 + Gate 2 baru (§5). Tidak ada tes lama yang
  diubah maknanya; bila ada yang gagal, itu regresi,
  bukan "tes usang".

## 5. Gate

### Gate 1 — `playwright-multitab.mjs` (BARU, di `crates/veyra-devtools/tests/client/`)

Dua halaman (satu default, satu konteks `hasTouch: true`,
memakai ulang pekerjaan konteks M40):
1. Page A: `window.__marker = 'A'`, tombol `#btnA` dengan
   listener click menaikkan `window.__clicks`, `setTimeout`
   300 ms menaikkan `window.__timer`.
2. Page B: navigasi ke halaman lain (dokumen berbeda).
3. Baca marker di A → `'A'`; di B → `undefined`.
4. `locator('#btnA').click()` di A (B tetap aktif terakhir
   dinavigasi) → `__clicks === 1`.
5. Tunggu timer A jalan sementara B aktif → `__timer === 1`.
6. `navigator.maxTouchPoints`: A → 0, B → 1.
7. `page.touchscreen.tap` di B → touch B jalan; hitung
   click A tetap 1.
8. Print `{"ok":true}`. Exit 0.

### Gate 2 — `cdp-multitab.mjs` (BARU)

Raw CDP, dua target:
1. Evaluate terisolasi (marker, seperti Gate 1 langkah 3).
2. `Input.dispatchTouchEvent` ke target 1 sesudah target 2
   dinavigasi → listener target 1 jalan — INI probe M40
   yang gagal diam-diam (reply `{}` tapi nol event).
3. `Runtime.evaluate` timer di tab latar via tick.
4. `Network.getResponseBody` per-tab.
5. `Target.closeTarget` → timer tab itu berhenti.
6. Print `{"ok":true}`. Exit 0.

### Regresi (jangan diubah)

Enam Gate 1 (`playwright-dom-mo`, `playwright-stable`,
`playwright-click`, `playwright-keyboard`,
`playwright-network`, `playwright-touch`) + semua
`cdp-*.mjs` — byte-identik dengan hasil M40. Baterai
penuh vs baseline pasca-M40: default 789, real-text 809,
no-default 789, paint 40, bidi 28, devtools 95, stub 9,
fuzz 2000/2000, M11 hash identik.

## 6. Dokumen

- Baru: `docs/RUNTIME_PER_TAB_EVALUATION.md` (§7 =
  verifikasi parent).
- `DEVTOOLS_EVALUATION.md` §3.21, `ENGINE_DECISIONS.md`
  §50, `ARCHITECTURE.md` §3.45, `ROADMAP.md`,
  `COMPATIBILITY.md`.
- `docs/M41_DECISION_BRIEF.md` tetap sebagai bahan
  keputusan (bukan plan) — jangan diedit jadi laporan.

## 7. Kriteria DONE

1. Gate 1 HIJAU (exit 0, `{"ok":true}`).
2. Gate 2 HIJAU.
3. Semua regresi §5 byte-identik.
4. Tes baru §4 hijau; baterai penuh ≥ baseline M40
   (default 789, real-text 809, no-default 789, paint 40,
   bidi 28, devtools 95, stub 9) + tes baru.
5. Fuzz 2000/2000, 0 panic (binary release).
6. M11 hash identik.
7. Biaya diukur ulang di build release: RSS per tab +
   waktu pembuatan tab + biaya tick idle per runtime —
   dilaporkan sebagai angka, bukan klaim.
8. Tidak ada server nyasar sesudah semua run.

## 8. Batasan (di luar M41)

- `init_scripts` per-target (deviasi M21 tetap).
- Emulasi per-tab selain `maxTouchPoints` (color scheme,
  reduced motion, viewport tetap global).
- Throttling timer tab latar (Chrome 1/detik) — tidak
  dibangun; deviasi dicatat.
- Isolasi cookie/storage per-tab — itu
  `browser.createUserContext` (M42 kandidat), bukan M41.
- Tidak ada perubahan `HostState`/Boa — bila audit
  implementasi menemukan state JS yang ternyata masih
  global (mis. lewat `Rc` bersama yang lolos dari audit
  ini), laporkan sebagai temuan, jangan diam-diam
  memperluas scope tanpa persetujuan.

## 9. Risiko

1. **Borrowck di `setup_js_for`**: hook menangkap Rc
   map tab — pola yang sama sudah ada; risikonya
   sedang, pola sudah terbukti.
2. **`after_js` di semua call site**: semua pemanggil
   lama memakai tab aktif — bila ada call site yang
   lupa switch dulu, ia menulis ke log tab yang salah.
   Audit implementasi harus grep semua pemanggil
   `after_js` / `take_network_events`.
3. **Layout cache lintas tab**: `layout()` memakai
   dokumen aktif; `computed_styles` kunci-pointer —
   bila ada jalur yang membaca `geometry_map` tanpa
   layout dulu, ia bisa membaca map tab yang salah.
   Gate §5 langkah 8 (geometry terisolasi) menangkapnya.
4. **BiDi `addPreloadScript`**: tetap global lewat
   `init_scripts` — deviasi yang sama seperti CDP,
   dicatat, bukan diperbaiki di sini.
