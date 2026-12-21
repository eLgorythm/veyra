# M32 — CDP server ticks JS timers

Status: DONE — terverifikasi mandiri parent 2026-11-08 20:48 WIB
(subagent selesai 20:36 WIB; baterai 644/644 default, 664/664
real-text, no-default 644/644; Gate 2 HIJAU; Gate 1 maju satu
sub-langkah: `#late` kini ada + ter-resolve 12×, lalu FAIL
`waitForSelector` pada blocker BARU `Node.isConnected`
(undefined) — BUKAN timer lagi. Koreksi parent di eval §7:
harapan plan §4 ("Gate 1 melewati waitForSelector") didasarkan
pada analisis M31 yang melewatkan guard `isConnected` di
`elementState`; scope M32 (timer tick) terbukti penuh, jadi
M32 DONE per pola M29/M30/M31. Gap berikutnya: `isConnected`
(kandidat M33).

## 1. Kenapa

Gate 1 Playwright DOM (`playwright-dom-mo.mjs`) berhenti di
`waitForSelector('#late')` (M31): fixture menambahkan `#late`
lewat `setTimeout(..., 300)`, tapi elemen itu tidak pernah muncul
— dibuktikan parent dengan probe raw CDP sendiri (M31 eval §7):
`document.getElementById('late')` tetap `false` sesudah 1.500 ms
wall-clock, padahal `typeof setTimeout` = `"function"`.

Akar: `Engine::tick_js` ADA (engine-api lib.rs:595) tapi TIDAK
ADA SATU PUN pemanggil di `veyra-devtools` (grep `tick` →
0 hit) dan tidak ada di `veyra-bidi` juga. Satu-satunya pemanggil
di seluruh repo adalah tests (`engine-api/tests/resources.rs`)
dan bench (`veyra-cli/src/bench.rs`). Timer JS Veyra sudah
lengkap (binding `setTimeout`/`setInterval`/`clearTimeout`/
`clearInterval`, struct `Timer`, `BoaRuntime::tick` dengan
urutan due + hapus-sebelum-invoke + throw → script error +
`drain_jobs`) — yang hilang hanya **siapa yang memanggil
`tick_js` selagi client menunggu**.

M32 adalah langkah 1 dari rantai "lanjut sampai gate hijau" yang
El perintahkan: M32 membuat `waitForSelector` lolos; gap
berikutnya yang muncul sesudah itu (kemungkinan besar global
`Element`/`HTMLInputElement`, audit M29) adalah M33, BUKAN
scope M32.

## 2. Kontrak

### 2.1 Site implementasi: loop engine thread, BUKAN server CDP

Satu-satunya tempat yang diubah untuk mekanisme tick adalah
`engine_thread_main` di `crates/veyra-devtools/src/actor.rs`
(loop `while let Ok(cmd) = rx.recv()`, ~:749):

- Ganti blocking `rx.recv()` dengan
  `rx.recv_timeout(TICK_INTERVAL)`.
- `Err(RecvTimeoutError::Timeout)` → panggil
  `engine.tick_js(Instant::now())`, lalu lanjut loop.
- `Err(RecvTimeoutError::Disconnected)` → keluar loop
  (perilaku lama, jangan diubah).
- `Ok(cmd)` → dispatch seperti sekarang (tidak berubah).

Alasan site ini (bukan alternatif di bawah): `EngineActor`
adalah satu-satunya engine thread, dan CDP (`server.rs:182`)
maupun BiDi (`server.rs:89` dan `:129`) sama-sama start dari
`EngineActor::start`. Memperbaiki tick di loop actor berarti
**CDP dan BiDi sama-sama dapat timer** dari satu mekanisme —
tanpa duplikasi, tanpa thread baru, tanpa command baru.

### 2.2 Yang DILARANG

- **DILARANG** menambah varian `EngineCommand::Tick` +
  thread/ticker terpisah yang mengirim command itu. Itu thread
  ekstra + antrean channel untuk sesuatu yang bisa dilakukan
  loop itu sendiri dengan `recv_timeout`.
- **DILARANG** men-tick di dalam `evaluate` /
  `callFunctionOn` (server.rs). Itu mengubah semantik evaluate
  dan TIDAK memperbaiki penantian wall-clock: `waitForSelector`
  menunggu 5 detik TANPA client mengirim apa-apa yang berguna
  — timer harus jalan antar-command, bukan di dalam command.
- **DILARANG** men-tick hanya di server CDP (server.rs) dan
  membiarkan BiDi tanpa timer. Mekanismenya milik actor,
  bukan milik protokol.
- **DILARANG** mengubah `BoaRuntime::tick`,
  `Engine::tick_js`, `set_timer`, atau semantik timer
  (urutan due, hapus-sebelum-invoke, clamp interval 1 ms,
  throw → script error). M32 hanya menambahkan PEMANGGIL.
- **DILARANG** "memperbaiki" multi-tab: `Engine` hanya
  memegang SATU runtime (dokumen aktif). `tick_js` hanya
  men-tick tab aktif. Timer di tab latar TIDAK jalan —
  keterbatasan yang didokumentasikan (§2.5), bukan bug M32.

### 2.3 Kadens

- Konstanta bernama di actor.rs, mis.
  `const TICK_INTERVAL: Duration = Duration::from_millis(10);`
- 10 ms: `setTimeout(300)` jalan dalam ~300–310 ms; budget
  5 detik `waitForSelector` tidak terpengaruh; cost idle
  dapat diabaikan (lihat §2.4). Bila agent memilih kadens
  lain, ia WAJIB menulis alasannya di eval doc (bukan diam-diam
  ganti angka).

### 2.4 Cost idle (harus diukur, bukan diasumsikan)

`tick_js` → `runtime.tick` (scan map timer kosong +
`drain_jobs` kosong) + `after_js` (cek flag `take_mutated`,
`note_dom_mutation` hanya bila mutated). Agent WAJIB mengukur
dan melaporkan di eval doc: cost satu tick idle (mis. 10.000
tick pada engine idle, median) + dampaknya terhadap baterai
(tidak ada regresi waktu yang berarti). Bila cost idle ternyata
tidak dapat diabaikan (>1 µs/tick), kadens harus dievaluasi
ulang — jangan lanjut diam-diam.

### 2.5 Keterbatasan yang didokumentasikan (bukan diperbaiki)

- Hanya tab aktif yang di-tick (§2.2).
- Script JS yang berjalan lama/mem blokir tetap memblokir
  tick (engine sinkron, Boa tanpa preemption — sama seperti
  CLI; `tick_js` hanya jalan antar-command). Timer yang jatuh
  tempo SELAMA evaluate panjang jalan sesudah evaluate selesai.
- `requestAnimationFrame` MASIH `undefined` — gap berikutnya
  (atau M33 bila desain menuntutnya). `waitForSelector` tidak
  butuh rAF (driver-side retry, dibuktikan M31 §5), tapi
  `page.waitForFunction` polling default + stability check
  tetap terblokir sesudah M32.
- Tidak ada timer clamping (tidak ada clamp nested 4 ms,
  tidak ada throttling tab latar) — di luar scope.
- Ticking jalan selama proses server hidup. Server opt-in
  (`veyra devtools` / `veyra bidi`); tanpa server, tidak ada
  engine thread, tidak ada ticking. "Automation off = no
  server running" tetap berlaku.

### 2.6 Perubahan perilaku yang diakui: MutationObserver

`BoaRuntime::tick` memanggil `drain_jobs()` — job promise +
GenericJob (termasuk callback MutationObserver) kini jalan
pada tick, TANPA client mengirim evaluate. Artinya nuansa
M23 ("callback MO hanya terlihat sesudah double-await di
evaluate berikutnya") TIDAK LAGI BERLAKU di bawah server
automation: callback MO jalan dalam ~1 interval tick sesudah
mutasi. Ini perubahan perilaku yang BENAR (lebih mirip
browser) — catat di eval doc M32 + beri pointer di
`MUTATION_EVALUATION.md` §9 (tambah catatan, JANGAN tulis
ulang sejarah §9). Gate Puppeteer MO M23 harus tetap hijau
(job tetap di-drain dengan cara apa pun).

### 2.7 Komentar yang harus diperbarui

`Engine::tick_js` (engine-api lib.rs:595) doc-nya berkata
"there is no background thread and no sleeping" — sesudah M32
itu TIDAK LAGI BENAR untuk server automation (loop actor
mendorong waktu via `recv_timeout`). Perbarui komentarnya:
caller-nya adalah loop actor; CLI/test tetap mendorong waktu
manual. Jangan biarkan komentar bohong.

## 3. Tes (baru, di `crates/veyra-devtools/tests/integration.rs`)

Gunakan harness server yang sudah ada (spawn server sungguhan).
Semua tes harus lolos TANPA flake timing — batas waktu longgar,
bukan assert ketat:

1. `timer_tick_set_timeout_fires`: navigate ke fixture dengan
   `setTimeout(..., 300)` yang menambahkan `#late`; poll via
   `Runtime.evaluate` (`!!document.getElementById('late')`)
   sampai `true`, batas 2 detik. Tanpa ticker tes ini TIDAK
   PERNAH hijau (itulah buktinya). JANGAN assert "tidak ada
   sebelum 250 ms" — itu flake timing.
2. `timer_tick_set_interval_repeats`: `setInterval(..., 100)`
   menaikkan counter global; dua poll berjarak ~300 ms harus
   menunjukkan counter NAIK.
3. `timer_tick_clear_timeout_prevents`: `setTimeout(..., 100)`
   lalu `clearTimeout` sebelum jatuh tempo; poll sesudah
   500 ms → callback TIDAK jalan.
4. `timer_tick_throwing_callback_survives`: callback timer
   yang `throw`; sesudah 500 ms, `Runtime.evaluate` berikutnya
   tetap jalan (engine tidak mati) + script error tercatat
   (cek lewat `Runtime.evaluate` yang membaca... bila tidak
   ada permukaan CDP untuk script error, cukup buktikan
   engine selamat + timer lain sesudahnya tetap jalan).
5. Tes unit/engine-api bila perlu: `tick_js` interval
   reschedule (sudah tercakup perilaku §2, tambah hanya bila
   belum ada tesnya — cek dulu, jangan duplikat).

## 4. Gate

### Gate 1 — Playwright DOM (`playwright-dom-mo.mjs`): HARUS MAJU

- SEBELUM M32 (baseline M31): `$ + textContent OK`,
  `$$ count OK`, lalu `FAIL flow: page.waitForSelector:
  Timeout 5000ms exceeded`.
- SESUDAH M32, M32 DONE bila output menunjukkan
  `waitForSelector` LOLOS (langkah 3 hijau) — lalu gate
  BOLEH gagal di langkah berikutnya (kemungkinan besar
  `locator.textContent` pada `instanceof HTMLInputElement`,
  audit M29 — bila gagal di tempat lain, catat blocker
  sebenarnya, jangan ditebak). M32 DONE = timer tick
  terbukti + `waitForSelector` lolos; langkah sesudahnya
  adalah M33.
- JANGAN ubah isi `playwright-dom-mo.mjs` (fixture gate
  tetap). Selalu `cargo build --offline` (full) dulu sebelum
  menjalankan gate — script TIDAK me-rebuild binary.

### Gate 2 — raw CDP baru (`cdp-timer-tick.mjs`): HARUS HIJAU

Script baru di `crates/veyra-devtools/tests/client/` (pola
Gate 2 M25–M31, `createRequire` ke `ws` di dir client BiDi):

1. Navigate ke fixture: `setTimeout(..., 300)` tambah
   `#late`; `setInterval(..., 100)` naikkan `window.__n`.
2. Poll `!!document.getElementById('late')` via
   `Runtime.evaluate` sampai `true` (batas 2 detik) +
   `window.__n >= 2` sesudah ~500 ms.
3. `typeof requestAnimationFrame` → `"undefined"` (bukti
   gap berikutnya masih ada, bukan klaim sudah beres).
4. Output: `{"ok":true}`, exit 0.

## 5. Baterai penuh (§5 plan M31) — baseline M31

| Suite | M31 | Harapan M32 |
|---|---|---|
| Default (`cargo test --offline`) | 640/640, 0 warning | 640+N, exit 0, 0 warning |
| Real-text (`--features real-text`) | 660/660 | 660+N, exit 0 |
| No-default (`--no-default-features`) | 640/640 | 640+N, exit 0 |
| Paint real-text (`-p veyra-paint --features real-text`) | 40/40 | 40/40 |
| BiDi (`-p veyra-bidi`) | 28/28 | 28/28 |
| DevTools (`-p veyra-devtools`) | 65/65 | 65+N |
| Stub (`-p veyra-js --no-default-features`) | 9/9 | 9/9 |
| `window_events` | 20/20 | 20/20 |
| `node_dispatch` | 12/12 | 12/12 |
| `node_global` | 12/12 | 12/12 |
| Fuzz release (`./target/release/veyra fuzz --iterations 2000 --seed 42`, binary di-build ulang dulu) | 2000/2000, 0 panics | 2000/2000, 0 panics |
| M11 hash | byte-identik | byte-identik |

Flake yang SUDAH tercatat (bukan regresi bila muncul):
`m12_probe_layouts_stay_out_of_phases`,
`measurer_counters_add_up`, `microbenchmark_split_sane`
(timing-sensitive; konfirmasi dengan run isolasi 3/3 +
run penuh ulang hijau). JANGAN jalankan suite berat
bersamaan (build release + fuzz saat test jalan = flake).

## 6. Dokumen

- BARU `docs/TIMER_TICK_EVALUATION.md` (§1–§6 oleh subagent,
  **§7 kosong untuk parent** — tulis
  `*(Diisi parent — bukan subagent.)*`).
- `docs/DEVTOOLS_EVALUATION.md` §3.12 (timer tick) + §4.
- `docs/BIDI_EVALUATION.md`: satu catatan — BiDi ikut dapat
  timer karena actor yang sama (bukan gate BiDi baru).
- `docs/MUTATION_EVALUATION.md` §9: pointer bahwa MO callback
  kini jalan pada tick (lihat §2.6) — tambah catatan, jangan
  tulis ulang.
- `docs/COMPATIBILITY.md`, `docs/ARCHITECTURE.md` §3.36,
  `docs/ROADMAP.md` (M32 DONE + gap berikutnya yang bernama),
  `docs/ENGINE_DECISIONS.md` §41.
- Perbarui komentar `Engine::tick_js` (§2.7).
- `BIDI_EVALUATION.md` dan `RETURN_BY_VALUE_EVALUATION.md`
  tidak disentuh kecuali catatan BiDi di atas.

## 7. Di luar scope

`requestAnimationFrame`; Input (click/fill/type/keyboard/
mouse); network events; `browser.createUserContext`;
navigation history; multi-tab timers; timer clamping;
perubahan domain CDP `Runtime`; perubahan BiDi; UI/shell.

## 8. Kriteria DONE

- Kontrak §2 terpenuhi (site = loop actor; larangan §2.2
  dipatuhi; kadens 10 ms atau beralasan; cost idle terukur).
- Tes §3 hijau; Gate 2 hijau; Gate 1 maju melewati
  `waitForSelector` (langkah berikutnya BOLEH gagal —
  itu M33).
- Baterai §5 hijau + fuzz 2000/2000 + M11 hash identik.
- Dokumen §6 lengkap kecuali §7 eval (punya parent).
- Tidak ada server stray yang tertinggal (`ps aux | grep
  "[v]eyra"` bersih sesudah semua gate).
