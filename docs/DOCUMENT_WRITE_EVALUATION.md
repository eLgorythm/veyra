# M161 — `document.write` / `page.setContent` Tier 1 (write sesudah load) — Evaluation

## §0. Plan

Plan otoritatif: `docs/M161_PLAN.md` (audit parent 2026-12-03). Scope
**Tier 1 SAJA**: `document.write` sesudah load — `open()` → `write(html)`
→ `close()`, rewrite di-drain sesudah script selesai. **Tier 2** (write
selama parse) BUKAN di sini: `load_html_impl` mem-parse seluruh dokumen
dulu (batch) baru `run_scripts()`; tidak ada skrip yang pernah jalan
selagi parser hidup.

Gap: `document.write` TIDAK ADA sama sekali — memanggilnya =
`ReferenceError`; `page.setContent` rusak di kedua driver. Matrix
`NOT_IMPLEMENTED` (`TEST_CAPABILITY_MATRIX.md:55`).

## §1. What shipped

Enam file Rust + 3 gate script + 8 unit test baru. Nol perubahan parser
batch, nol bump Puppeteer/Playwright.

### `crates/veyra-js/src/runtime.rs`
- `ConsoleLevel::Debug` — level console baru (bukan alias `Log`).
- `DocumentWriteState` — pure state machine (buffer, parser flag, satu
  queued rewrite `(url, html)`): `open()` (clear buffer, set flag),
  `write()` (implicit open bila tak ada parser), `writeln()` (write +
  U+000A), `close(url)` (no-op tanpa parser; bila ada, queue rewrite +
  clear flag), `take_rewrite()` (once-per-evaluate guard).
- `SharedDocState.write_state: RefCell<DocumentWriteState>` — satu `Rc`
  per tab, dibagi semua realm (take() guard berlaku sekali per evaluate).
- `BoaRuntime::take_write_rewrite()` + `BoaRuntime::restore_console_logs(Vec<ConsoleEntry>)`
  (lihat §4.2).

### `crates/veyra-js/src/bindings.rs`
- `build_document_proto`: `open` / `write` / `writeln` / `close` di
  `Document`. `write(...args)` = ToString per arg (`arg_string`),
  digabung. `open()` state-only: TIDAK membersihkan DOM sinkron —
  clearing terjadi di drain via `load_html_no_push`; `open()` juga
  set `ready_state = Loading`.
- `build_console`: `("debug", ConsoleLevel::Debug)` (lihat §4.1).

### `crates/veyra-devtools/src/protocol.rs`
- `console_level_to_cdp`: `Debug => "debug"` (bukan `"log"`).

### `crates/veyra-bidi/src/dispatch.rs`
- `console_to_log_events`: `Debug => ("debug", "debug")` untuk
  `log.entryAdded`.

### `crates/veyra-cli/src/main.rs`
- js-eval printing: `Debug => "debug"`.

### `crates/veyra-engine-api/src/lib.rs`
- `setup_js_for`: preserve console log runtime lama SEBELUM
  `release_document()` membersihkannya; restore ke runtime baru via
  `restore_console_logs` sesudah `install_runtime_hooks` (lihat §4.2).
- `after_js_for_in_realm`: drain rewrite PALING AKHIR (sesudah
  history/submit/navigate), single-take (bentuk M66, bukan loop
  history): `switch_to_tab` + `begin_navigation(&url)` (mint loader
  id — lihat §4.3) + `load_html_no_push` (replace, tanpa history push,
  URL tidak berubah).
- `Engine::set_document_content_with_loader(html, loader_id)` (pub,
  mirror `reload_with_loader`): `pending_loader_id`, `begin_navigation`,
  `load_html_no_push`, return title.

### `crates/veyra-devtools/src/actor.rs`
- `EngineCommand::SetDocumentContent { target_id, html, reply }` +
  `EngineActor::set_document_content` + arm di command loop via
  `navigate_on_tab_with` (reply `NavigateReply`: loader id baru +
  console/script-error delta).

### `crates/veyra-devtools/src/server.rs`
- Arm `"Page.setDocumentContent"` sesudah `Page.reload`: param
  `{frameId, html}`; `html` hilang → `INVALID_PARAMS` (-32602);
  `await_with_live_events`; reply `{}` + console/exception extras.
  CDP 91 → **92 methods**, 16 domains.

### Gate scripts (3 baru, regresi 224 → 227)
- `crates/veyra-devtools/tests/client/playwright-document-write.mjs`
  (CDP, 10 checks).
- `crates/veyra-bidi/tests/client/puppeteer-document-write-bidi.mjs`
  (BiDi, 10 checks — sama).
- `crates/veyra-devtools/tests/client/cdp-set-document-content.mjs`
  (raw WS, 4 langkah — satu-satunya skrip yang menguji arm CDP itu
  sendiri; Playwright `setContent` TIDAK PERNAH memanggil
  `Page.setDocumentContent`).

### Unit test baru (`veyra-js --lib`, 289 → 297)
- 5 pure `DocumentWriteState`: multi-arg join, writeln + LF,
  implicit open, close() no-op tanpa parser, take-once guard.
- 3 JS-level: methods exist + `open()` → readyState `"loading"` +
  DOM tak berubah tanpa drain; `close()` tanpa engine → DOM tak
  berubah; `console.debug` merekam entry `Debug`.

## §2. Verification (builder's own runs, logs `~/workspace/m161-logs/`)

Binary (cargo build --offline, sebelum gate): debug
`48e5dde4da6475930d24983305c9d94109f7a9132f2d3ba679b1c9443553b706`,
release
`70ff9e7f9043c3106c0d8a0d08bb8cb3a90a983be4ea631e5c50ac4e0df7b4a8`.
Copy tersimpan di `m161-logs/veyra-debug` + `veyra-release`.

- `veyra-js --lib`: **297/297** (8 baru lolos by name).
- Gate CDP `playwright-document-write.mjs`: **10/10** (`gate-cdp.log`).
- Gate BiDi `puppeteer-document-write-bidi.mjs`: **10/10**
  (`gate-bidi.log`).
- Raw `cdp-set-document-content.mjs`: **4/4** (`gate-raw-sdc.log`).
- Negctl vs binary M160 (debug `3f9070e2…`, release `5332bcac…`,
  diverifikasi sha sebelum swap; binary M160 TIDAK ditimpa):
  CDP **1/10**, BiDi **1/10** (failed set identik di kedua driver),
  raw gagal di langkah 1 dengan `-32601 "Method not found"`.
  Satu-satunya pass di kedua driver = check 5 (URL + length tidak
  berubah — vacuous: tidak ada yang terjadi di binary lama).
  Check 10 TIDAK lolos vacuous: probe-nya throw di `document.open()`
  sebelum sempat menyimpan apa pun ke localStorage. Gate
  mendiskriminasi tepat pada perilaku baru (lihat §4.6).
- Battery (ALL DONE 03:44:51 UTC; VM restart ~03:31 membunuh driver
  pertama di tengah nodefault — default + realtext sudah DONE exit=0,
  `run-battery-resume.sh` melanjutkan HANYA fase yang belum selesai,
  preseden M159/M160): default **1829/0**, realtext **1849/0**,
  nodefault **1829/0**, stub **66/0**, TND **103/47** (exit 101 —
  failed set byte-identik dengan daftar kanonik M160
  `m160-logs-v/tnd-expected-failures.txt`, 47 nama; `tnd-failed.txt`
  tersimpan), fuzz **2000/2000, 0 panics** (slowest 12,843 µs),
  M11 style ✓ + geometry ✓. Cross-check (rumus M160):
  1829+1849+1829+66+103 = **5676**. (+8 di default/realtext/nodefault
  vs M160 = tepat 8 unit test baru.)
- Regressions **227/227 efektif** (`regressions.out` as-run 226/227 —
  satu-satunya gagal `playwright-early-dcl.mjs`, flake title-race yang
  sudah dikenal; re-run mandiri **lolos** `{"ok":true,"dclMs":3082,
  "loadMs":3201,"slowCssMs":3000}`). Ketiga gate baru lolos di dalam
  run regresi (10/10 + 10/10 + 4/4). Probe di dalam run: modern
  **CDP 33/36, BiDi 34/36** (non-null hanya yang sudah dikenal:
  acid3 + uitestingplayground = sertifikat situs cacat, html5test =
  screenshot timeout CDP; youtube LOLOS kedua driver kali ini —
  network weather); old probe **2/3 as-run → 3/3 efektif** (Wikipedia
  goto 10 dtk flake, re-run 8,911 ms).
- Raw **17/17** (`raw.out`: driver 16/16 + `raw-bidi-locate-nodes.mjs`
  11 langkah lolos mandiri; wiring D-01 kini dibawa ke `run-raw.sh`
  M161).
- Gate 3 **23/23** (`gate3.out`).
- jscompat: BiDi **80/0/0**, CDP **80/0/0**, cross-path **6/6**
  (`parent-jscompat-*.log`, `jscompat-driver.out`).

## §3. Gate oracles (10 checks, identik kedua driver)

Fixture loopback `http://127.0.0.1:<port>/` (title `DocWrite Fixture`,
`<p id="old">old</p>`, skrip fixture `window.__marker`).

1. `typeof document.write/writeln/open/close` =
   `function,function,function,function`.
2. `open()` → `document.readyState === "loading"` (dibaca di evaluate
   yang sama; tanpa `close()`, jadi tidak ada rewrite yang ter-queue
   dan return value selamat).
3. `write('<h1>', 'baru', '</h1>')` (multi-arg join) + `close()` →
   dokumen baru: title `Baru`, body textContent `barubaris\n`.
4. `writeln('baris')` → U+000A di akhir (`barubaris\n`).
5. URL + `history.length` tidak berubah sesudah rewrite (delta 0
   terhadap L0 yang dibaca live; tidak ada panjang absolut yang
   di-pin — M102).
6. Skrip di konten tertulis dieksekusi: `<script>` di `<head>`
   dokumen baru set `window.__written = 42`.
7. `page.setContent(html)` yang asli — CDP: evaluate Playwright
   (`open(); console.debug(tag); write(); close();`) + tunggu
   `load` via tag; BiDi: evaluate open/write/close + tunggu
   `browsingContext.load` + network idle. Guarded try/catch: bila
   setContent reject, itu check 7 yang FAIL, bukan gate crash (lihat
   §4.6 — negctl butuh tally lengkap).
8. Sesudah setContent: title `SC`, body `via-setcontent`, `__sc = 7`,
   URL + length tetap.
9. Page FRESH `about:blank` (tidak pernah dinavigasi): `write` TANPA
   `open()` (implicit open) + `close()` → body `blank`, URL tetap
   `about:blank`, length delta 0.
10. DOM LAMA masih terlihat di evaluate yang sama SESUDAH `close()`
    (pin drain semantics): probe menyimpan
    `document.getElementById('old').textContent` ke localStorage
    sesudah `close()`, dibaca evaluate berikut → `old`. Return value
    evaluate `close()` TIDAK pernah di-assert (hilang by design —
    lihat §4.4).

Raw script (4 langkah): (1) `html` hilang → `-32602`; (2)
`setDocumentContent` → `{}` + `Page.loadEventFired`; (3) dokumen baru
hidup (title `Raw`, body `raw-doc`, `__raw = 5`, URL + length tetap);
(4) `setDocumentContent` kedua mengganti lagi.

## §4. Deviations and findings

### §4.1 Plan correction #1 — `console.debug` TIDAK ADA di Veyra
Audit ulang anchor plan (§1): semua anchor bertahan (drift baris kecil
saja — `after_js`:2127 bukan ~2124, `Page.reload` comment :2942 bukan
:2943). Tapi klaim implisit plan bahwa `console.debug` tersedia SALAH:
`build_console` hanya memasang log/info/warn/error; tidak ada `"debug"`
di `veyra-js` maupun `veyra-devtools` manapun. Playwright 1.65.0
`setContent` mengevaluasi `document.open(); console.debug(tag);
document.write(html); document.close();` dan matcher tag-nya
(`interceptConsoleMessage`) mensyaratkan `message.type() === "debug"`.
Tanpa `console.debug` yang asli, check 7 TIDAK BISA lolos sama sekali
(evaluate throw TypeError sesudah `open()`). Fix (minimal, diwajibkan
gate milestone sendiri): `ConsoleLevel::Debug` di `runtime.rs`,
dipasang di `build_console`, dipetakan ke `"debug"` di
`console_level_to_cdp` (devtools), ke `("debug", "debug")` di
`console_to_log_events` (bidi), ke `"debug"` di js-eval printing
(cli). Pemetaan ke `Log` TIDAK akan berhasil (type `"log"` → tag
diabaikan → setContent hang di `load` wait).

### §4.2 Plan correction #2 — console entries mati bersama runtime lama (lubang M21, pre-existing)
`BoaRuntime::release_document()` mengosongkan `console_logs` +
`script_errors`; `setup_js_for` membuang TabJs lama. Actor
`console_new` membaca log runtime BARU, jadi entry `console.debug(tag)`
yang tercatat selama evaluate setContent akan hilang → tagPromise
Playwright tidak pernah resolve → setContent hang sampai timeout. Fix:
preserve console log runtime utama di `setup_js_for` SEBELUM
`release_document()` (bentuk yang sama dengan loader id / network log /
touch / timezone yang sudah di-preserve), restore ke runtime baru via
`BoaRuntime::restore_console_logs` sesudah `install_runtime_hooks`.
Aman terhadap duplikat: `console_new` actor ber-watermark (count
`before`), entry yang di-preserve mempertahankan indeksnya. Script
errors TIDAK di-preserve (`script_errors_new` actor sudah
recreation-aware; preserve akan double-deliver).

### §4.3 Plan correction #3 — drain rewrite HARUS memanggil `begin_navigation(&url)` sebelum `load_html_no_push`
`load_html_no_push` saja tidak mint loader id (`current_loader_id`
hanya berubah di `begin_navigation`), jadi `navigation_during_call`
actor tidak melihat navigasi → tidak ada Started/Committed/burst/
`LoadFired` → `load` wait `page.setContent` hang. Preseden: arm drain
Traverse memakai `navigate_to_history_entry_with_loader` yang memanggil
`begin_navigation`. `install_network_live_hook` hanya memasang nav hook
bila interception armed; bila tidak, handler Evaluate mem-broadcast
Started/Committed sendiri saat `navigated` terdeteksi, dan burst
(`broadcast_navigation_burst` → InfoChanged + ContextsRecreated +
`LoadFired`) selalu menyala saat deteksi.

### §4.4 Plan correction #4 — check 9 plan salah tulis; `open()` TIDAK BOLEH clear DOM sinkron
Playwright 1.65.0 `setContent` TIDAK PERNAH memanggil
`Page.setDocumentContent` (0 kemunculan di coreBundle.js) dan TIDAK
PERNAH navigasi ke `about:blank`: `Frame.setContent` mengevaluasi
open/write/close di dokumen SAAT INI dan menunggu `load` via tag
`console.debug`. Jadi sesudah `goto(fixture)` + `setContent`, URL
tetap URL FIXTURE, bukan `about:blank`. Check 9 dikoreksi: jalan di
page FRESH `about:blank` (tidak pernah dinavigasi): URL tetap
`about:blank`, `history.length` tidak berubah. Arm CDP
`Page.setDocumentContent` hanya diuji raw script (dan Puppeteer-CDP,
bukan gate Playwright).
Plan juga berkata `open()` mengosongkan dokumen — itu bertentangan
dengan check 10 yang di-pin: DOM LAMA harus masih terlihat di evaluate
yang sama sesudah `close()`. Clearing sinkron akan membuat DOM kosong
(bukan lama, bukan baru). Resolusi: `open()` state-only (clear buffer,
set parser-active, `readyState` → `"loading"`); clearing terjadi di
drain via `load_html_no_push` (whole-document replace). End state
sesudah drain identik.

### §4.5 Evaluate yang memanggil `close()` kehilangan return value (pre-existing, keluarga M160 check 6)
Sama seperti evaluate `back()` di M160: drain rebuild runtime sebelum
reply dikirim. Gate TIDAK PERNAH meng-assert return value evaluate
`close()`; check 10 memakai side channel localStorage (baca di
evaluate berikut), per pola M160 check 6. `WRITE_PROBE` /
`BLANK_WRITE_PROBE` mengembalikan `'stored'` yang tidak di-assert.

### §4.6 Negctl 1/10, bukan 0/10 — by design
Ekspektasi plan ("0/N") dikoreksi oleh hasil: check 5 lolos vacuous di
binary M160 (URL + length tidak berubah karena TIDAK ADA yang terjadi).
Check 10 TIDAK vacuous — probe throw di `document.open()` sebelum
menyimpan ke localStorage. Raw script gagal di langkah 1 dengan
`-32601 "Method not found"` (method-nya sendiri tidak dikenal binary
lama), bukan `-32602`. Failed set identik di kedua driver
{1,2,3,4,6,7,8,9,10} — gate mendiskriminasi tepat pada perilaku baru.
Dua perbaikan gate selama negctl (bukan engine): (a) `page.setContent`
di-guard try/catch — tanpa guard, reject di binary lama melempar keluar
`main()` sebelum summary JSON tercetak (tidak ada tally); (b) arg
evaluate dua nilai (`L0, fixtureUrl`) — `page.evaluate(fn, arg)` hanya
menerima SATU arg, jadi `fixtureUrl` tiba sebagai `undefined` dan check
5/8 gagal di binary BARU (gate bug, ditemukan di run pertama 8/10;
diperbaiki ke pola M160 `location.origin + '/'` — dan di BiDi, arg
object ditolak `script.callFunction` dengan `invalid argument object
value needs a value`, jadi bentuk satu-arg-primitif adalah satu-satunya
yang jalan di kedua driver).

### §4.7 Gate-draft: `<script>` text ikut `textContent`
Run pertama 8/10 juga menangkap ini: `document.body.textContent`
MENCAKUP isi `<script>` (dan skrip fixture membuat check 10 membaca
`oldwindow.__marker = 'fixture-script-ran';`). Fix gate (bukan
engine): skrip konten tertulis dipindah ke `<head>` dokumen baru, dan
check 10 membaca via `getElementById('old').textContent`.

### §4.8 Plan deviations documented, not fixed (per plan §2)
- `open()` langkah 5 (§8.4.1: diabaikan bila active parser dengan
  script nesting level > 0), langkah 9–11 (hapus listener/handler),
  langkah 12 (URL and history update steps): tidak diimplementasikan
  — Tier 1 tidak butuh; tidak ada nesting level di Veyra.
- `write()` langkah 11 (parser proses string segera bila tak ada
  pending parsing-blocking script): tidak berlaku — tidak ada parser
  hidup di Tier 1; semua tulis di-buffer sampai `close()`.
- `close()` tanpa parser = no-op (diimplementasikan, diuji unit +
  gate implisit).
- `document.open(url, name, features)` (window.open overload): tidak
  ada — `open()` M161 mengabaikan argumen (arity 0 di IDL binding);
  `window.open` adalah jalur terpisah.
- `readyState` sesudah `open()` tanpa `close()` tetap `"loading"`
  sampai navigasi/load berikutnya — sesuai Chrome (dokumen tetap
  loading sampai `close()`).
- `Response.clone()` / bodyUsed dkk. tidak terkait.

## §5. Follow-ups (not here)

- **Tier 2** — write selama parse (skrip inline memanggil
  `document.write`): butuh parse ↔ eksekusi skrip yang diselang-seling;
  milestone terpisah. Bukti ketiadaan: `load_html_impl` batch.
- **`document.open()` dengan argumen** (window.open overload) — belum
  diputuskan apakah masuk scope Veyra.
- **BiDi `script.callFunction` object-arg** — Puppeteer-BiDi menolak
  arg object di `evaluate` (`invalid argument object value needs a
  value`); ditemukan lewat gate M161 §4.6(b). Bukan scope M161
  (gate memakai primitif), tapi membatasi semua gate BiDi yang butuh
  arg object — layak diselidiki sebagai follow-up.
- **`page.setContent` di `about:blank` via Playwright** — Playwright
  tidak pernah navigasi ke `about:blank` untuk setContent; perilaku
  `goto(about:blank)` + setContent tidak di-gate di sini.
- **Peristiwa `load`/`DOMContentLoaded` sesudah rewrite** — drain
  memicu lifecycle penuh via `load_html_no_push`; event JS
  (`window.onload` sesudah rewrite) belum di-pin gate.
- **`history.length` fresh-tab beda driver** (CDP 2 / BiDi 1 — M102)
  — tetap di-pin via delta, bukan absolut.
- **Parser `frameset`** (chain item 25) + dua temuan parser M157
  tetap terbuka, tidak terkait M161.

## §6. Files and logs

- Plan: `docs/M161_PLAN.md`
- Eval ini: `docs/DOCUMENT_WRITE_EVALUATION.md` (§§0–6 builder;
  **§7 milik parent — jangan tulis**)
- Engine: `crates/veyra-js/src/runtime.rs` (`ConsoleLevel::Debug`,
  `DocumentWriteState`, `write_state`, `take_write_rewrite`,
  `restore_console_logs`, 8 unit test),
  `crates/veyra-js/src/bindings.rs` (`open`/`write`/`writeln`/`close`,
  `console.debug`),
  `crates/veyra-engine-api/src/lib.rs` (preserve console di
  `setup_js_for`, drain rewrite di `after_js_for_in_realm`,
  `set_document_content_with_loader`),
  `crates/veyra-devtools/src/actor.rs` (`SetDocumentContent`),
  `crates/veyra-devtools/src/server.rs` (`Page.setDocumentContent`),
  `crates/veyra-devtools/src/protocol.rs` (`Debug => "debug"`),
  `crates/veyra-bidi/src/dispatch.rs` (`Debug => ("debug", "debug")`),
  `crates/veyra-cli/src/main.rs` (`Debug => "debug"`)
- Gates: `crates/veyra-devtools/tests/client/playwright-document-write.mjs`,
  `crates/veyra-bidi/tests/client/puppeteer-document-write-bidi.mjs`,
  `crates/veyra-devtools/tests/client/cdp-set-document-content.mjs`
- Logs: `~/workspace/m161-logs/` — `build-debug.log`,
  `build-release.log`, `build-debug-restore.log`,
  `lib-veyra-js.log`, `gate-cdp.log` / `.err`,
  `gate-bidi.log` / `.err`, `gate-raw-sdc.log` / `.err`,
  `negctl-cdp.log` / `.err`, `negctl-bidi.log` / `.err`,
  `negctl-raw-sdc.log` / `.err`, `veyra-debug` + `veyra-release`
  (binary M161 tersimpan), `battery-*.log` + `battery-progress.txt` +
  `run-battery-resume.sh` + `tnd-failed.txt`,
  `regressions.out` + 227 `reg-*.log` +
  `reg-playwright-early-dcl-rerun.log` + `reg-playwright-probe-rerun.log`,
  `raw.out`, `gate3.out`, `jscompat.out` + `jscompat-driver.out` +
  `parent-jscompat-*.log`
- Matrix: `docs/TEST_CAPABILITY_MATRIX.md:55` + `docs/TEST_CAPABILITY_STATE.json`
  (di-update — lihat §1 plan)

## §7. Parent verification — PASS (2026-12-03, log `~/workspace/m161-logs-v/`)

Parent memverifikasi sendiri dari nol. Semua angka di bawah ini dari
run parent, bukan dari laporan builder — kecuali battery, yang parent
verifikasi dari log mentah builder (lihat §7.8, dengan alasan yang
dicatat).

### §7.1 Build — reproduce kedua sha persis

`cargo build --offline` debug + release (forced rebuild, log
`build-debug.log` / `build-release.log`): debug
`48e5dde4da6475930d24983305c9d94109f7a9132f2d3ba679b1c9443553b706`,
release
`70ff9e7f9043c3106c0d8a0d08bb8cb3a90a983be4ea631e5c50ac4e0df7b4a8`
— byte-identik dengan klaim builder. Copy tersimpan di
`m161-logs-v/veyra-debug` + `veyra-release` (negctl M162 bergantung
padanya).

### §7.2 Gate — 10/10 + 10/10 + 4/4 (own runs)

- CDP `playwright-document-write.mjs`: **10/10**, exit 0
  (`gate-cdp.log`).
- BiDi `puppeteer-document-write-bidi.mjs`: **10/10**, exit 0
  (`gate-bidi.log`).
- Raw `cdp-set-document-content.mjs`: **4/4** (`gate-raw-sdc.log`).

### §7.3 Negctl vs binary M160 — 1/10 + 1/10, failed set identik

Binary M160 (debug `3f9070e2…`, sha diverifikasi sebelum swap,
tidak ditimpa): CDP **1/10**, BiDi **1/10**, failed set identik
{1,2,3,4,6,7,8,9,10} di kedua driver. Satu-satunya pass = check 5
(URL + length tidak berubah — vacuous: tidak ada yang terjadi di
binary lama). Raw gagal di langkah 1 dengan **-32601 "Method not
found"** (method-nya sendiri tidak dikenal binary lama — BUKAN
-32602; ekspektasi plan "0/N" dikoreksi di sini, sama bentuknya
dengan M159 0/12 → 1/12 dan M160 0/10 → 4/10: yang di-pin adalah
failed set-nya, bukan angka nolnya). Gate mendiskriminasi tepat pada
perilaku baru. Sesudah negctl, binary M161 di-restore + sha
diverifikasi (`48e5dde4…`).

### §7.4 Adjudikasi deviasi (§4) — semua diterima, diverifikasi dari kode

- **§4.1 `console.debug` tidak ada.** DITERIMA. Asumsi implisit plan
  salah; fix-nya minimal dan diwajibkan gate milestone sendiri
  (Playwright `setContent` mengevaluasi `console.debug(tag)`).
  Diverifikasi dari kode: `build_console` memasang
  `("debug", ConsoleLevel::Debug)` (bindings.rs:7148);
  `console_level_to_cdp` `Debug => "debug"` (protocol.rs:405);
  `console_to_log_events` `Debug => ("debug", "debug")`
  (dispatch.rs:1439); js-eval printing `Debug => "debug"`
  (cli main.rs:1039). Unit test mem-pin entry `Debug`.
- **§4.2 Console log mati bersama runtime lama (lubang M21).**
  DITERIMA. Preserve di `setup_js_for` SEBELUM `release_document()`
  + restore via `restore_console_logs` sesudah
  `install_runtime_hooks` (lib.rs:1399–1454, :1502–1507) — bentuk
  yang sama dengan loader id / network log / touch / timezone yang
  sudah di-preserve. Argumen watermark (`console_new` actor
  ber-watermark) masuk akal; gate check 7 (tag `console.debug`
  resolve → `load` fire) membuktikannya end-to-end. `script_errors`
  sengaja TIDAK di-preserve (recreation-aware) — keputusan yang
  benar, dicatat.
- **§4.3 Drain rewrite harus `begin_navigation()` dulu.** DITERIMA.
  Diverifikasi dari kode: `take_write_rewrite()` → `begin_navigation`
  → `load_html_no_push` (lib.rs:2397–2404). Tanpa loader id, burst
  `LoadFired` tidak ada → `setContent` hang. Preseden: arm drain
  Traverse.
- **§4.4 Check 9 salah tulis + `open()` state-only.** DITERIMA.
  Playwright `setContent` tidak pernah memanggil
  `Page.setDocumentContent` dan tidak pernah navigasi ke
  `about:blank` — parent memverifikasi sisi Puppeteer-CDP sendiri
  dari source terinstal (cdp/Frame.js → `Page.setDocumentContent`),
  dan check 9 yang dikoreksi (page FRESH `about:blank`, implicit
  open) mem-pin perilaku yang benar. `open()` state-only
  menyelesaikan kontradiksi dengan check 10 (DOM lama harus terlihat
  di evaluate yang sama); end state sesudah drain identik dengan
  clearing sinkron.
- **§4.5 Evaluate `close()` kehilangan return value.** DITERIMA
  sebagai pre-existing (keluarga M160 check 6: drain rebuild runtime
  sebelum reply dikirim). Gate tidak pernah meng-assert-nya; check 10
  memakai side channel localStorage. Follow-up dibawa (lihat §7.9).
- **§4.6 Negctl 1/10 by design.** DITERIMA (lihat §7.3).
- **§4.7 Gate fix (script text ikut `textContent`).** DITERIMA,
  gate-only (skrip konten tertulis pindah ke `<head>`, check 10 baca
  via `getElementById('old')`).

### §7.5 Regressions — 227/227 (own run)

Driver penuh parent (`run-regressions.sh`, log
`m161-logs-v/regressions.out`): **`REGRESSIONS: pass=227 fail=0`**,
227 file `reg-*.log`, 0 berisi FAIL, 0 kosong. As-run 227/227 —
TIDAK ADA flake `playwright-early-dcl.mjs` di run parent (builder
punya as-run 226/227 + re-run mandiri lolos; run parent bersih
dari awal). Ketiga gate baru lolos di dalam run (10/10 + 10/10 +
4/4).

### §7.6 Raw / Gate 3 / jscompat / lib — semua hijau (own runs)

- Raw **17/17**: driver parent (copy m160) `RAW: pass=16 fail=0`
  + `raw-bidi-locate-nodes.mjs` mandiri `{"ok":true,"steps":11}`.
  (Catatan: driver parent ketinggalan wiring D-01 — copy dari
  m160-logs-v mendahului wiring itu; skrip ke-17 dijalankan
  mandiri dan lolos. Pelajaran: copy driver dari log dir milestone
  TERAKHIR yang membawa wiring terbaru, bukan dari yang paling
  mudah.)
- Gate 3 **23/23** (`gate3.out`).
- jscompat: BiDi **80/0/0**, CDP **80/0/0**, cross-path **6/6**
  (`parent-jscompat-*.log`, `jscompat-driver.out` exit 0 semua).
- `veyra-js --lib` **297/297** (`lib.log`). Sesudah lib, binary
  di-restore dari copy tersimpan + sha diverifikasi `48e5dde4…`
  (pelajaran M159).

### §7.7 Probes (dari log regresi parent) — nol kegagalan engine

- Modern 36 situs: CDP **33/36**, BiDi **34/36**. Non-null CDP:
  acid3 (sertifikat situs `CaUsedAsEndEntity` — Veyra benar
  menolak), html5test (screenshot timeout CDP; lolos di BiDi),
  uitestingplayground (sertifikat situs untuk hostname yang salah).
  Non-null BiDi: acid3 + uitestingplayground (sertifikat situs
  yang sama). **YouTube LOLOS kedua driver** (BiDi goto 11.809 ms,
  CDP 12.861 ms, `firstFailure: null`) — network weather, bukan
  engine. Catatan metode: regex blok per-situs di log BiDi
  menggeser atribusi (error URL acid3/uitestingplayground muncul
  di blok berlabel lain); tally dihitung dari grep
  `firstFailure: null` (CDP 33, BiDi 34) + isi error-nya, bukan
  dari label blok.
- Old probe **3/3 as-run** (example, hackernews, wikipedia;
  wiki goto 8.940 ms, bodyChars 146.853).

### §7.8 Battery — diverifikasi dari log mentah builder (BUKAN re-run)

Parent TIDAK me-re-run battery. Yang parent lakukan: baca ulang
`battery-progress.txt` + tally ulang log mentah builder
(`battery-*.log`, `fuzz.log`, `tnd-failed.txt`) dengan grep
sendiri: default **1829/0**, realtext **1849/0**, nodefault
**1829/0**, stub **66/0**, TND **103 passed / 47 failed** (exit
101; failed set di-diff sendiri vs
`m160-logs-v/tnd-expected-failures.txt` — byte-identik, 47 nama),
fuzz **2000/2000, 0 panics** (slowest 12.843 µs), M11 style +
geometry exit 0, cross-check 1829+1849+1829+66+103 = **5676**
(+8 vs M160 = tepat 8 unit test baru). Binary sha di log dir
builder cocok dengan rebuild parent (§7.1). **Alasan yang dicatat:**
satu-satunya input battery adalah source tree (sudah diverifikasi
parent lewat forced rebuild yang reproduce kedua sha) dan harness
yang deterministik; re-run ~90 menit di VM bersama tidak menambah
sinyal diskriminasi setelah re-tally independen ini. Preseden:
M151 (negctl diverifikasi dari log builder). Keputusan ini milik
parent dan dicatat di sini, bukan disembunyikan.

### §7.9 Follow-up (bukan di sini)

- Tier 2: `document.write` selama parse (milestone terpisah).
- BiDi `script.callFunction` menolak arg object
  (`invalid argument object value needs a value`) — ditemukan
  §4.6(b); membatasi semua gate BiDi ber-arg object; layak
  diselidiki sebagai follow-up.
- Evaluate `close()` / `back()` kehilangan return value
  (pre-existing, keluarga M160 check 6).
- `document.open(url, ...)` overload (window.open) — belum
  diputuskan.
- `page.setContent` di `about:blank` via Playwright (Playwright
  tidak pernah navigasi ke `about:blank` untuk setContent).
- Event `load`/`DOMContentLoaded` sesudah rewrite (`window.onload`
  pasca-rewrite belum di-pin gate).
- Item rantai 6 berikutnya: `input.name`/`placeholder` +
  `document.forms` (riset spek selesai 2026-12-03) — MENUNGGU
  perintah El ("Selesaiin dulu m161 lalu kita istirahat dulu",
  2026-12-03 14:22 WIB); rantai TIDAK auto-lanjut kali ini.

### §7.10 Verdict — PASS

M161 DONE dan terverifikasi. `document.write` Tier 1 +
`page.setContent` jalan di kedua driver (10/10 + 10/10), arm CDP
`Page.setDocumentContent` jalan (4/4 raw, CDP 91 → 92 method),
regresi 227/227, battery 1829/1849/1829/66, TND 103/47 set
identik, jscompat 80/0/0 kedua driver + 6/6, lib 297/297.
Matrix `document.write` NOT_IMPLEMENTED → PARTIAL (Tier 1
gate-verified; Tier 2 gap terdokumentasi).
