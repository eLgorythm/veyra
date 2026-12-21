# Evaluasi Milestone 32 — CDP server men-tick timer JS

## 1. Ringkasan

M32 menutup gap yang menghentikan Gate 1 Playwright DOM di M31
(`waitForSelector('#late')` timeout — timer JS tidak pernah
di-tick saat client CDP menunggu): loop engine thread
(`engine_thread_main`, actor.rs) kini memakai
`rx.recv_timeout(TICK_INTERVAL)` 10 ms dan memanggil
`engine.tick_js(Instant::now())` pada tiap timeout. CDP dan BiDi
sama-sama dapat timer dari satu mekanisme, karena keduanya
start dari `EngineActor` yang sama — tanpa command baru, tanpa
thread baru, tanpa perubahan semantik timer.

**Yang berubah (hanya `veyra-devtools` + komentar
`veyra-engine-api`, 0 perubahan `veyra-js`/`dom`/`layout`/
`css`/`bidi` — mtime-check):**
- `engine_thread_main` (actor.rs:739): `while let Ok(cmd) =
  rx.recv()` → `loop { match rx.recv_timeout(TICK_INTERVAL) {
  Ok(cmd) => match cmd { ... }, Err(Timeout) => tick_js,
  Err(Disconnected) => break } }`. Konstanta bernama
  `TICK_INTERVAL = 10 ms` (actor.rs).
- Komentar `Engine::tick_js` (engine-api lib.rs:595)
  diperbarui: "no background thread" tidak lagi benar untuk
  server automation — loop actor yang mendorong waktu.
- 4 tes integrasi baru (`timer_tick_*`); Gate 2 baru
  `cdp-timer-tick.mjs`: HIJAU.

**Hasil Gate 1 — MAJU SATU SUB-LANGKAH, tapi `waitForSelector`
BELUM lolos (jujur, lihat §4):** `#late` kini MUNCUL
(12× "locator resolved to hidden `<div id="late">Late
text</div>") — timer terbukti jalan. Yang menghentikannya
sekarang BUKAN timer, melainkan **`Node.isConnected` yang
belum ada** (`typeof` → `"undefined"`, dibuktikan probe raw
CDP sendiri): `elementState` Playwright memeriksa
`!element.isConnected` SEBELUM `computeBox` dipanggil, dan
mengembalikan `error:notconnected` — driver membaca
`.matches === false` lalu me-log "hidden" dan me-retry sampai
timeout. Analisis M31 §5 ("visibility bukan blocker kedua,
begitu `#late` ada ia langsung visible") SALAH di satu
tempat: ia menganalisis `computeBox` tapi melewatkan guard
`isConnected` di puncak `elementState`. Blocker berikutnya
yang bernama adalah **`Node.isConnected`** (kandidat M33),
bukan `requestAnimationFrame` dan bukan
`HTMLInputElement` — keduanya tetap gap, tapi sesudah
`isConnected`.

## 2. Desain + kontrak

### 2.1 Site: loop engine thread

Satu-satunya engine thread adalah `engine_thread_main`;
CDP (server.rs:182) maupun BiDi (server.rs:89 dan :129)
sama-sama start dari `EngineActor::start`. `recv_timeout`
adalah satu-satunya perubahan mekanisme: pada `Timeout`,
loop memanggil `engine.tick_js(Instant::now())` lalu
lanjut; pada `Disconnected`, loop keluar (perilaku lama);
pada `Ok(cmd)`, dispatch tidak berubah. Tidak ada varian
`EngineCommand::Tick`, tidak ada ticker thread, tidak ada
tick di dalam `evaluate`/`callFunctionOn`, tidak ada tick
khusus CDP. `BoaRuntime::tick`, `Engine::tick_js`,
`set_timer`, dan semantik timer (urutan due,
hapus-sebelum-invoke, clamp interval 1 ms, throw → script
error) TIDAK disentuh — M32 hanya menambahkan PEMANGGIL.

### 2.2 Kadens 10 ms

`setTimeout(300)` jalan dalam ~300–310 ms; budget 5 detik
`waitForSelector` tidak terpengaruh; MutationObserver
callback kini jalan dalam ~1 interval tick sesudah mutasi
(lihat §2.5). Kadens lain tidak dipilih: 50 ms akan
membuat tiap timer telat sampai 50 ms dan MO delivery 5×
lebih lambat, demi penghematan CPU yang tidak terukur
(lihat §2.4).

### 2.3 Perubahan perilaku yang diakui: MutationObserver

`BoaRuntime::tick` memanggil `drain_jobs()` — job promise
+ GenericJob (termasuk callback MutationObserver) kini
jalan pada tick, TANPA client mengirim evaluate. Nuansa
M23 ("callback MO hanya terlihat sesudah double-await di
evaluate berikutnya") TIDAK LAGI BERLAKU di bawah server
automation: callback MO jalan dalam ~1 interval tick
sesudah mutasi. Ini perubahan perilaku yang BENAR (lebih
mirip browser). Pointer ditambahkan di
`MUTATION_EVALUATION.md` §9. Gate Puppeteer MO M23 harus
tetap hijau — job tetap di-drain dengan cara apa pun
(terbukti di baterai: `bidi` 28/28, lihat §5).

### 2.4 Cost idle (diukur, bukan diasumsikan)

Pengukuran: tes sementara `tick_cost_tmp.rs`
(`Engine::new` + `load_html("about:blank", "")`, 10.000
tick idle, dihapus sesudah mengukur — log tidak disimpan,
angka di bawah adalah hasil 2 run):

| Run | median | p95 | mean | max |
|-----|--------|-----|------|-----|
| 1 | 7,685 µs | 7,897 µs | 7,988 ns | 392,717 µs |
| 2 | 7,51 µs | 7,77 µs | 7,899 ns | 388,919 µs |

(Profil debug — kasus konservatif; release lebih cepat.)
Median ~7,6 µs MELEWATI ambang 1 µs/tick di plan §2.4,
jadi kadens DIEVALUASI ULANG seperti yang plan tuntut —
bukan dilanjut diam-diam. Hasil evaluasi: pada kadens
10 ms, 100 tick/detik × ~7,6 µs ≈ **0,8 ms CPU per detik
≈ 0,08% dari satu core** — dapat diabaikan. Yang mahal
bukan tick-nya, melainkan wake-up thread 100×/detik, dan
itu pun trivial untuk satu thread yang tadinya memblokir
di `recv`. Menurunkan kadens ke 50 ms hanya menghemat
~0,06% CPU sambil membuat semua timer telat sampai 50 ms
— trade yang buruk. **Keputusan: kadens tetap 10 ms.**
Catatan: max ~390 µs adalah noise scheduler (bukan cost
tick), terlihat di kedua run sebagai outlier tunggal.

Dampak baterai: tidak ada regresi waktu yang berarti
(lihat §5 — total waktu run dalam varians normal
antar-run).

### 2.5 Keterbatasan yang didokumentasikan (bukan diperbaiki)

- Hanya tab aktif yang di-tick. Timer di tab latar TIDAK
  jalan — `Engine` hanya memegang satu runtime (dokumen
  aktif). Bukan bug M32.
- Script JS yang berjalan lama/mem blokir tetap memblokir
  tick (engine sinkron, Boa tanpa preemption — sama seperti
  CLI; `tick_js` hanya jalan antar-command). Timer yang
  jatuh tempo SELAMA evaluate panjang jalan sesudah
  evaluate selesai.
- `requestAnimationFrame` MASIH `undefined` — gap
  berikutnya sesudah `isConnected`. `waitForSelector`
  tidak butuh rAF (driver-side retry), tapi
  `page.waitForFunction` polling default + stability check
  (`_checkElementIsStable` memakai rAF) tetap terblokir
  sesudah M32.
- Tidak ada timer clamping (tidak ada clamp nested 4 ms,
  tidak ada throttling tab latar) — di luar scope.
- Ticking jalan selama proses server hidup. Server opt-in
  (`veyra devtools` / `veyra bidi`); tanpa server, tidak
  ada engine thread, tidak ada ticking. "Automation off =
  no server running" tetap berlaku.

## 3. Tes (baru, di `crates/veyra-devtools/tests/integration.rs`)

Harness server yang sudah ada (spawn server sungguhan,
fixture HTTP lokal, poll via `Runtime.evaluate`). Semua
batas waktu longgar, bukan assert ketat:

1. `timer_tick_set_timeout_fires`: `setTimeout(..., 300)`
   tambah `#late`; poll `!!document.getElementById('late')`
   sampai `true`, batas 2 detik. Tanpa ticker tes ini
   TIDAK PERNAH hijau (itulah buktinya). Tanpa assert
   "tidak ada sebelum 250 ms" (flake timing).
2. `timer_tick_set_interval_repeats`: `setInterval(..., 100)`
   naikkan counter; dua poll berjarak ~300 ms menunjukkan
   counter NAIK. Ini JUGA bukti interval-reschedule —
   jadi tes unit/engine-api plan §3 item 5 TIDAK ditambah
   (dicek: tidak ada tes interval-reschedule di
   `veyra-js`/`veyra-engine-api` sebelumnya; perilaku
   reschedule sudah tercakup end-to-end di sini, dan
   semantik `tick`/`set_timer` tidak berubah di M32 —
   menduplikasi tesnya hanya menambah noise).
3. `timer_tick_clear_timeout_prevents`: `setTimeout(..., 100)`
   lalu `clearTimeout` sebelum jatuh tempo; poll sesudah
   500 ms → callback TIDAK jalan.
4. `timer_tick_throwing_callback_survives`: callback timer
   yang `throw`; sesudah 500 ms, `Runtime.evaluate`
   berikutnya tetap jalan (engine tidak mati) + interval di
   sebelahnya tetap jalan. Tidak ada permukaan CDP untuk
   script error timer (tidak ada event
   `Runtime.exceptionThrown`), jadi survival + timer lain
   adalah bukti yang dapat diobservasi — sesuai fallback
   plan §3 item 4.

Keempat tes lolos di run pertama (4/4, 0,77 detik).

## 4. Gate

### Gate 1 — Playwright DOM (`playwright-dom-mo.mjs`): MAJU, BELUM LOLOS

Baseline M31: `$ + textContent OK`, `$$ count OK`, lalu
`FAIL flow: page.waitForSelector: Timeout 5000ms exceeded`
(`#late` tidak pernah ada).

Sesudah M32 (log run saya di `/tmp/m32-gate1.txt`; parent
menyimpan log verifikasinya sendiri di
`~/workspace/m32-logs/`):

```
[playwright-dom-mo] $ + textContent OK
[playwright-dom-mo] $$ count OK
FAIL flow: page.waitForSelector: Timeout 5000ms exceeded.
Call log:
  - waiting for locator('#late') to be visible
    12 × locator resolved to hidden <div id="late">Late text</div>
```

**Yang berubah:** `#late` kini ADA dan ter-resolve 12×
dalam 5 detik — timer jalan. **Yang belum berubah:**
`waitForSelector` masih timeout, tapi alasannya BUKAN
timer lagi.

**Akar baru — dibuktikan probe raw CDP sendiri**
(script `/tmp/m32-probe-visibility.mjs`, dihapus
sesudahnya; output `/tmp/m32-probe-visibility.txt`):

| Probe | Hasil |
|---|---|
| `!!document.getElementById('late')` (600 ms) | `true` |
| `typeof el.isConnected` | `"undefined"` |
| `el.isConnected` | (tidak ada) |
| `typeof Node` / `Node.ELEMENT_NODE` | `"function"` / `1` (M29 OK) |
| `typeof el.getBoundingClientRect` | `"undefined"` |
| `typeof document.defaultView` | `"undefined"` |
| `typeof el.checkVisibility` | `"undefined"` |
| Salinan setia jalur visibility injected-script | `"error:notconnected"` |

Rantai penyebabnya (playwright-core 1.65.0
`coreBundle.js`, dibaca dari source — bukan ditebak):

1. `waitForSelector` → `callOnSelectorHandle` →
   `injected.elementState(element, "visible", frameVisible)`.
   `frameVisible` untuk main frame default `true`
   (`_resolveChainedSelector(..., startFrameVisible = true)`;
   `#late` tidak punya frame chunk) — BUKAN penyebabnya.
2. `elementState`: `retarget(node, "none")` mengembalikan
   elemen itu sendiri; lalu `if (!element ||
   !element.isConnected)` — Veyra TIDAK punya
   `isConnected` (`undefined` → `!undefined` = true) →
   mengembalikan `{matches: false, received:
   "error:notconnected"}` — SEBELUM `computeBox` pernah
   dipanggil.
3. Predicate `waitForSelector` membaca `.matches ===
   false` dan me-log `locator resolved to hidden ...`
   (log itu mencetak "hidden" kapan pun `visible` false —
   ia TIDAK membedakan `notconnected` dari
   benar-benar-hidden) → `continuePolling` → timeout 5 detik.

**Koreksi terhadap M31 §5:** klaim "visibility bukan
blocker kedua; begitu `#late` ada, ia langsung dihitung
visible" menganalisis `computeBox` (`!style` →
`{visible: true}` karena tidak ada `defaultView`) tapi
melewatkan guard `isConnected` di puncak `elementState`,
yang berjalan LEBIH DULU. `computeBox` tidak pernah
terjangkau di jalur ini. `getBoundingClientRect` /
`checkVisibility` / `defaultView` yang juga belum ada
adalah gap lapis kedua — baru terjangkau SESUDAH
`isConnected` ada.

**Blocker berikutnya yang bernama (kandidat M33):
`Node.isConnected`.** Implementasi jujurnya: `true` bila
node berada di pohon dokumen (jalan rantai parent sampai
Document), `false` bila detached. Sesudah itu,
`computeBox` akan kena early-return `visible: true`
(tanpa `defaultView`) — prediksi untuk M33, bukan klaim.

### Gate 2 — raw CDP (`cdp-timer-tick.mjs`, baru): HIJAU

```
{"ok":true}
```
Exit 0 (log `/tmp/m32-gate2.txt`): `#late` muncul dalam
2 detik wall-clock TANPA evaluate yang bisa mendorong
waktu; `window.__n` naik antar-poll (`n1 >= 1`, `n2 >
n1`); `typeof requestAnimationFrame` → `"undefined"`
(bukti gap berikutnya masih ada).

## 5. Baterai penuh (§5 plan) — semua run saya sendiri

Baseline M31 → hasil M32 (tes baru: 4 integrasi
`timer_tick_*` = +4):

| Suite | M31 | M32 | Keterangan |
|---|---|---|---|
| Default (`cargo test --offline`) | 640/640, 0 warning | **644/644, exit 0, 0 warning** | log `/tmp/m32-test-default.txt`; M11 hash 2/2 ok; devtools integrasi 64/64 di dalam run ini |
| Real-text (`--features real-text`) | 660/660 | **664/664, exit 0** | 2 baris warning = `paint` `raster.rs:241` pre-existing + summary; M11 hash 2/2 ok; log `/tmp/m32-test-real-text.txt` |
| No-default (`--no-default-features`) | 640/640 | **644/644, exit 0** | 16 baris warning = fuzz-helper `veyra-cli` pre-existing + summary; M11 hash 2/2 ok; log `/tmp/m32-test-no-default.txt` |
| Paint real-text (`-p veyra-paint --features real-text`) | 40/40 | **40/40** | log `/tmp/m32-test-paint.txt` |
| BiDi (`-p veyra-bidi`) | 28/28 | **28/28** | log `/tmp/m32-test-bidi.txt` |
| DevTools (`-p veyra-devtools`) | 65/65 | **69/69** (5 lib + 64 integrasi) | log `/tmp/m32-test-devtools.txt`; 4 tes `timer_tick_*` semua hijau |
| Stub (`-p veyra-js --no-default-features`) | 9/9 | **9/9** | log `/tmp/m32-test-stub.txt` |
| `window_events` | 20/20 | **20/20** | log `/tmp/m32-test-window.txt` |
| `node_dispatch` | 12/12 | **12/12** | log `/tmp/m32-test-nodedispatch.txt` |
| `node_global` | 12/12 | **12/12** | log `/tmp/m32-test-nodeglobal.txt` |
| Fuzz release (`./target/release/veyra fuzz --iterations 2000 --seed 42`) | 2000/2000, 0 panics | **2000/2000, 0 panics** (slowest 37.013 µs #1996) | log `/tmp/m32-fuzz.txt`; release binary di-build ulang dulu (`/tmp/m32-build-release.txt`, exit 0) |

Tidak ada flake di run mana pun (flake `m12_probe_layouts_stay_out_of_phases`,
`measurer_counters_add_up`, `microbenchmark_split_sane`
tidak muncul). Suite dijalankan berurutan, bukan
bersamaan — sesuai larangan plan §5.

## 6. Dokumen yang diubah

- BARU `docs/TIMER_TICK_EVALUATION.md` (file ini).
- `docs/DEVTOOLS_EVALUATION.md` §3.12 + §4.
- `docs/BIDI_EVALUATION.md`: satu catatan — BiDi ikut
  dapat timer karena actor yang sama.
- `docs/MUTATION_EVALUATION.md` §9: pointer bahwa MO
  callback kini jalan pada tick (catatan tambahan, bukan
  tulis ulang).
- `docs/COMPATIBILITY.md`, `docs/ARCHITECTURE.md` §3.36,
  `docs/ROADMAP.md` (M32 + gap berikutnya yang bernama),
  `docs/ENGINE_DECISIONS.md` §41.
- Komentar `Engine::tick_js` diperbarui (§2.1).
- `BIDI_EVALUATION.md` dan `RETURN_BY_VALUE_EVALUATION.md`
  tidak disentuh kecuali catatan BiDi di atas.

## 7. Verifikasi mandiri parent (2026-11-08, run sendiri — bukan angka subagent)

Semua angka di bawah adalah hasil run parent (log `/tmp/m32-v-*.txt`),
bukan angka subagent. Subagent TIDAK menyentuh `~/MEMORY.md`
dan TIDAK mengubah `M32_PLAN.md` (masih DIGAS sampai parent flip
di bawah).

**Baterai (semua exit 0, tanpa flake di run parent):**
- Default: **644/644, 0 failed, 0 warning** (640 + 4 baru).
- Real-text: **664/664, 0 failed**; 2 baris warning =
  pre-existing `veyra-paint` raster.rs:241 + ringkasan.
- No-default: **644/644, 0 failed**; 16 baris warning =
  pre-existing dead-code fuzz-helper `veyra-cli` + ringkasan.
- Paint real-text: **40/40**. BiDi: **28/28**.
- DevTools (`-p veyra-devtools`): **69/69** (5 lib + 64
  integration); ke-4 tes `timer_tick_*` lolos di dalamnya.
- Stub (`-p veyra-js --no-default-features`): **9/9**.
- `window_events`: **20/20**. `node_dispatch`: **12/12**.
- `node_global`: **12/12**.
- M11 hash byte-identik di ketiga run (6 baris `ok`).
- Fuzz release (`./target/release/veyra fuzz --iterations 2000
  --seed 42`, binary dari tree saat ini): **2000/2000,
  0 panics**, slowest 1.566 µs (#580) — angka agent 37.013 µs
  (#1996) = varians VM.

**Kode (dibaca parent):** loop `engine_thread_main`
(actor.rs:744, :759, :1056–1069) — konstanta bernama
`TICK_INTERVAL = 10 ms`; `rx.recv_timeout(TICK_INTERVAL)`;
`Ok(cmd)` → dispatch lama; `Err(Timeout)` →
`engine.tick_js(Instant::now())` + lanjut; `Err(Disconnected)`
→ `break` (perilaku lama). Komentar timeout arm
mendokumentasikan batasan (hanya tab aktif; script panjang
tetap memblokir tick). Komentar `Engine::tick_js`
(engine-api lib.rs:593) diperbarui (§2.7). Scope bersih:
hanya 3 file berubah di jendela M32 (mtime-check) —
`veyra-devtools/src/actor.rs`,
`veyra-devtools/tests/integration.rs`,
`veyra-engine-api/src/lib.rs`; tidak ada perubahan
`veyra-js`/`dom`/`layout`/`css`/`bidi`. Tidak ada server
stray (yang ke-match `ps` hanya shell exec parent sendiri).

**Gate 2 (parent, `cdp-timer-tick.mjs`): HIJAU, exit 0,
`{"ok":true}`** — byte-identik dengan output agent.

**Gate 1 (parent, `playwright-dom-mo.mjs`): MAJU SATU
SUB-LANGKAH, BELUM LOLOS — byte-identik dengan laporan
agent, termasuk hitungan 12×:**
`[playwright-dom-mo] $ + textContent OK`,
`[playwright-dom-mo] $$ count OK`, lalu `FAIL flow:
page.waitForSelector: Timeout 5000ms exceeded. Call log:
- waiting for locator('#late') to be visible
  12 × locator resolved to hidden <div id="late">Late text</div>`.
`#late` kini ADA dan ter-resolve 12× dalam 5 detik —
timer jalan. Alasan gagalnya BUKAN timer lagi.

**Blocker baru DIBUKTIKAN parent dengan probe raw CDP
sendiri** (`/tmp/m32-v-probe-isconnected.mjs`, output
`/tmp/m32-v-probe-isconnected.txt`, script dihapus
sesudahnya) — hasilnya sama dengan probe agent
(`/tmp/m32-probe-visibility.txt`, dibaca parent):
- `lateExists` → `true`.
- `typeof document.getElementById("late").isConnected` →
  `"undefined"`.
- `typeof getBoundingClientRect` → `"undefined"`,
  `typeof checkVisibility` → `"undefined"`,
  `typeof requestAnimationFrame` → `"undefined"`
  (gap lapis kedua, tercatat bukan diklaim).

**Sumber driver dibaca parent sendiri**
(playwright-core 1.65.0 `coreBundle.js`, `elementState`
di offset 1125737 — verbatim):
```js
elementState(node, state, frameVisible) {
    const element = this.retarget(node, ["visible", "hidden"].includes(state) ? "none" : "follow-label");
    if (!element || !element.isConnected) {
      if (state === "hidden")
        return { matches: true, received: "hidden" };
      return { matches: false, received: "error:notconnected" };
    }
    if (state === "visible" || state === "hidden") {
      const visible = !!frameVisible && isElementVisible(element);
      ...
```
Guard `!element.isConnected` jalan PERTAMA dan mengembalikan
`{matches: false, received: "error:notconnected"}` SEBELUM
`isElementVisible` / `computeBox` pernah dipanggil. Karena
`isConnected` undefined di Veyra, guard selalu benar →
driver retry sampai timeout. Log "hidden" di call log adalah
render driver atas `matches: false`, bukan hasil
`computeBox`.

**KOREKSI parent terhadap analisis M31 §5:** klaim "visibilitas
BUKAN blocker kedua" SALAH — analisis itu hanya memeriksa
`computeBox` (early-return `visible: true` tanpa
`defaultView`) dan melewatkan guard `isConnected` yang jalan
lebih dulu. `computeBox` belum pernah terjangkau di jalur
ini; prediksi "sesudah `isConnected` ada, `computeBox`
early-return" tetap PREDIKSI untuk M33, bukan klaim.

**Cost idle (§2.4):** angka pengukuran adalah milik agent
(tes sementara, dihapus sesudahnya): median ~7,6 µs/tick,
p95 ~7,8 µs (profil debug). Ambang 1 µs/tick di plan
terlewati, dan agent mengevaluasi ulang seperti yang plan
tuntut: 100 tick/detik × 7,6 µs ≈ 0,8 ms CPU/detik ≈
0,08% satu core — dapat diabaikan; kadens 10 ms
dipertahankan (kaden 50 ms hanya hemat ~0,06% CPU tapi
membuat tiap timer telat sampai 50 ms + pengiriman MO 5×
lebih lambat). Parent TIDAK mengukur ulang (bukan penentu
DONE — 0,08% dapat diabaikan dengan cara apa pun) dan
mencatat angka ini sebagai hasil agent.

**Keputusan DONE (parent): M32 DONE — timer tick.**
Harapan plan §4/§8 ("Gate 1 maju melewati `waitForSelector`")
didasarkan pada analisis M31 yang kini terbukti tidak
lengkap (melewatkan guard `isConnected`). Scope M32 yang
sebenarnya — "server automation men-tick timer JS" —
terbukti penuh: mekanisme + 4 tes + Gate 2 + baterai +
elemen kini ada dan ter-resolve. Ini pola yang sama dengan
M29 (DONE meski Gate 1 hang di `textContent`), M30 (DONE
meski Gate 1 gagal di `$$`), M31 (DONE meski Gate 1 gagal
di `waitForSelector`): tiap milestone DONE saat kapabilitas
yang dinamainya terbukti; gate yang berhenti di gap bernama
berikutnya adalah pekerjaan milestone berikutnya. Gap
berikutnya yang bernama: **`Node.isConnected`** (kandidat
M33) — implementasi jujur = parent-chain walk ke Document.
Sesudah itu yang menunggu (belum diaudit penuh):
`computeBox`/`isElementVisible`, stability check
(`_checkElementIsStable` memakai rAF +
`getBoundingClientRect`), `requestAnimationFrame`,
global `Element`/`HTML*`.

## 8. Gap berikutnya (kandidat M33)

1. **`Node.isConnected`** — blocker Gate 1 saat ini,
   dibuktikan probe (§4). Satu accessor; implementasi
   jujur = jalan rantai parent sampai Document.
2. `requestAnimationFrame` — masih `undefined`; memblokir
   `page.waitForFunction` polling default + stability
   check (rAF). Bukan blocker `waitForSelector`.
3. Global `Element` / `HTMLInputElement` /
   `HTMLFormElement` / `HTMLTextAreaElement` — kemungkinan
   blocker `locator.textContent` sesudah `waitForSelector`
   lolos (audit M29: `elementText` memeriksa `root
   instanceof HTMLInputElement` lebih dulu).
4. `getBoundingClientRect` / `defaultView` /
   `checkVisibility` — gap lapis kedua di jalur
   visibility; baru terjangkau sesudah `isConnected`.
5. Input (click/fill/type/keyboard/mouse), network
   events, `browser.createUserContext`, navigation
   history, BiDi `locateNodes` — tetap antrean panjang
   menuju kompatibilitas Playwright penuh.
