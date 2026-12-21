# Re-run 7 Fase 2 — Automation Audit BiDi vs CDP vs Baseline M182

Plan: `docs/AUTOMATION_COMPAT_AUDIT_PLAN_RERUN5.md`.
Log mentah: `~/workspace/autocompat6-logs-v/` (driver
`run-autocompat6.sh`, resume smoke BiDi `run-autocompat6-resume.sh`,
exit codes di `exits.tsv`, temuan di `findings.md`).
Binary M182 terverifikasi sebagai perintah abort di driver:
debug `bb280b87eeb998879240535430aa1852b349c2dbd59f0734822a66b6608c58c8`,
release `76993a369598927f4bd7635475a637319f4b26156ce6237d2ffc0a3f016e63c9`
(`sha-check.log` + `sha-check-resume.log`). Nol perubahan
`.rs`/engine di fase ini; tanpa mock; DEFERRED **0**.

## Verdict

- **BiDi (Puppeteer): GREEN** — jalur audit 22/22, semua gate
  pendukung hijau, smoke/probe 36 situs 34/36 dengan dua kegagalan
  sertifikat eksternal yang dikenal.
- **CDP (Playwright): GREEN** — jalur audit 22/22, semua gate
  pendukung hijau, smoke/probe 36 situs 33/36 dengan dua kegagalan
  sertifikat eksternal + satu timeout screenshot html5test yang
  dikenal.
- **Temuan engine baru: tidak ada.** Deviasi Tier 1 yang sudah
  tercatat tetap dicatat apa adanya di §4; tidak ada yang disembunyikan
  sebagai PASS.

## §1 Recount protokol dari source

Metode hitung bisa direproduksi dengan
`~/workspace/autocompat6-logs-v/recount-protocols.py`; output penuh
(daftar method, event, dan arm beserta barisnya) di `recount.log`.

### CDP — 92 metode / 16 domain

Distinct string `Domain.Method` di
`crates/veyra-devtools/src/server.rs`: **113**. Dikurangi **21 event**
eksplisit = **92 metode**. Cross-check region dispatch saja
(baris 1554–6288, Fetch pre-dispatch sampai unknown-method arm):
104 distinct − 12 event yang hadir di region = 92, set metode sama
persis (`same_method_set=True`).

Per domain: Accessibility 8, Audits 2, Browser 4, DOM 9,
Emulation 6, Fetch 6, Input 4, Inspector 2, Log 2, Network 6,
Page 17, Performance 2, Runtime 7, Storage 3, Target 12, WebMCP 2.

Event yang dikurangkan (21): `Accessibility.loadComplete`,
`Accessibility.nodesUpdated`, `DOM.setChildNodes`,
`Fetch.authRequired`, `Fetch.requestPaused`,
`Page.domContentEventFired`, `Page.frameAttached`,
`Page.frameDetached`, `Page.frameNavigated`, `Page.lifecycleEvent`,
`Page.loadEventFired`, `Page.navigatedWithinDocument`,
`Runtime.consoleAPICalled`, `Runtime.exceptionThrown`,
`Runtime.executionContextCreated`,
`Runtime.executionContextDestroyed`, `Target.attachedToTarget`,
`Target.detachedFromTarget`, `Target.targetCreated`,
`Target.targetDestroyed`, `Target.targetInfoChanged`.

Delta vs re-run 6 (91/16): Page 16→17 dari
`Page.setDocumentContent` (M161). Event baru sejak baseline:
`Accessibility.loadComplete`/`nodesUpdated` (M163) dan
`Page.frameAttached`/`frameDetached` (M179) — event, bukan metode,
jadi tidak menaikkan hitungan metode. Metode berbentuk pola gabungan
(`Browser.getTargets | Target.getTargets`,
`Page.goBack | Page.goForward`, grup enable/disable
Inspector/Log/Audits/Performance/WebMCP) terverifikasi ada di dispatch,
bukan sekadar string.

### BiDi — 39 arms

Pattern distinct di top-level `match method`
`crates/veyra-bidi/src/dispatch.rs` baris 89–230: **39**, termasuk
lima alternatif network-decision yang tergrup dalam satu arm
(`network.continueRequest`, `continueResponse`, `continueWithAuth`,
`provideResponse`, `failRequest`).

Per domain: session 5, browser 4, browsingContext 9, network 9,
script 7, input 2, storage 3. Delta vs re-run 6: **nol** — locator
`accessibility` M164 masuk ke `browsingContext.locateNodes` yang sudah
ada (arm baris 167), bukan arm baru. Ini dibuktikan dari source,
bukan diasumsikan.

Catatan proses: regex recount awal builder hanya menangkap sebagian
arm; script diperbaiki dan recount diulang sampai 39 pattern distinct.
Tercatat di `findings.md`; bukan temuan engine.

## §2 Audit suite vs baseline re-run 6

Semua angka dari log run ini di `~/workspace/autocompat6-logs-v/`;
PASS lines ada di file `.err`, summary JSON di `.log`.

| Check | Baseline | Run ini | Bukti |
|---|---:|---:|---|
| Jalur BiDi | 22/22 | **22/22** | `autocompat-bidi-path.log` `{"ok":true,"passed":22,"failed":[]}` |
| Jalur CDP | 22/22 | **22/22** | `autocompat-cdp-path.log` `{"ok":true,"passed":22,"failed":[]}` |
| Combined M122 | 13/13 | **13/13** | `gate-m122-combined.log` |
| Worker BiDi | 6/6 | **6/6** | `gate-m120-worker-bidi.err` 6 PASS |
| Worker CDP | 4/4 | **4/4** | `gate-m120-worker-cdp.err` 4 PASS |
| Both-live | 4/4 | **4/4** | `autocompat-both-live.log` |
| Attach M148 | 9/9 | **9/9** | `gate-m148-attach.log` |
| AX gate | 44/44 | **44/44** | `gate-ax-tree.log` |
| userContext | 12/12 | **12/12** | `gate-usercontext.log` |
| ariaSnapshot cross-check | 9/9 | **9/9** | `autocompat6-ax-crosscheck.log`, `"agree":true` |
| Evaluate origins | 10/10 | **10/10** | `autocompat-evaluate-origins.log` |
| Unknown method | `-32601` | **`-32601`** | `autocompat6-unknown-method.log` |
| Stale keep-alive | exit 1, 5/7 | **exit 1, 5/7** | `autocompat-stale-keepalive.log/.err` |

- F1–F3 lama tetap **CLOSED**: evaluate origins 10/10 (kasus tab
  pre-existing B 56 ms; C1 60 ms; C2 59 ms); stale keep-alive exit 1
  dengan dua baris persis `goto unexpectedly succeeded` (BiDi + CDP)
  adalah bukti closed; `page.content()` PASS di kedua
  `autocompat-*-path.err`.
- Cross-check ariaSnapshot vs CDP tree: 9/9 pasangan agree, termasuk
  labelled textbox `Your name` dan dua `columnheader` dari `<th>`
  (`Name`, `Age`) — fixture tanpa restriksi sejak M154 tetap sehat.
- Unknown method `Accessibility.noSuchMethod` →
  `{"code":-32601,"message":"Method not found"}`,
  `gotExpectedError:true`.
- Exception asymmetry terkonfirmasi ulang, limitasi terdokumentasi
  (bukan temuan): BiDi `exceptionDetails` tanpa pesan
  (`{"columnNumber":6,"exception":{"type":"error"},"lineNumber":0,
  "text":"Uncaught","url":"about:blank"}`); CDP membawa
  `exception.description` `"Error: hello-msg (<devtools>:1:7)..."`.
  Line/column sama di kedua jalur.
- Semua exit code sesuai harapan di `exits.tsv` (stale-keepalive
  exit 1 memang diharapkan). Runtime restart memutus driver saat
  smoke BiDi situs terakhir; log parsial 35/36 disimpan
  (`smoke-bidi-partial-35sites.log/.err`) dan hanya smoke BiDi yang
  diulang via `run-autocompat6-resume.sh` — fase bersih tidak diulang.

### Smoke / probe modern 36 situs

Script smoke sekarang probe modern 36 situs per driver (bukan 11
seperti re-run 6), jadi tally-nya 36, bukan 22.

- **CDP 33/36** `firstFailure: null` (`smoke-cdp.log`).
- **BiDi 34/36** `firstFailure: null` (`smoke-bidi.log`).
- Tabel gabungan: `smoke-table.md`.
- Kegagalan hanya eksternal yang dikenal, sama seperti fase 1:
  acid3 ditolak kedua driver (sertifikat CA dipakai sebagai
  end-entity), uitestingplayground ditolak kedua driver (sertifikat
  untuk hostname `*.azurewebsites.net`), html5test CDP timeout
  screenshot 30 detik menunggu font padahal halaman termuat dan BiDi
  lolos. `badssl-expired` terbaca PASS (penolakan TLS yang benar).
  Youtube lolos kedua driver run ini. Tidak ada kegagalan engine.

## §3 Audit permukaan automation baru M161–M182

Gate milestone tidak diulang; bukti dikutip dari log regresi fase 1
`~/workspace/testcap7-logs-v/` (binary M182 yang sama).

- **AX events CDP (M163) — 13/13**
  (`reg-playwright-ax-events.mjs.log`): tidak ada `loadComplete`
  tanpa `Accessibility.enable`; setelah enable, event root cocok
  dengan full tree; `nodesUpdated` hanya untuk node yang pernah
  diminta (`getPartialAXTree`/`queryAXTree`), tidak untuk node yang
  tidak pernah diminta; id stabil lintas insert; tidak ada event
  setelah disable; `loadComplete` juga setelah `setContent`.
  CDP-only — BiDi memang tidak punya AX events.
- **BiDi accessibility locator (M164)** — raw
  `raw-bidi-locate-nodes.mjs` 12/12 steps
  (`reg-raw-raw-bidi-locate-nodes.mjs.log`), Puppeteer `aria/`
  selector 2/2
  (`reg-bidi-puppeteer-locate-nodes-accessibility-bidi.mjs.log`),
  gate locate lama yang diperbarui 7/7
  (`reg-bidi-puppeteer-locate-nodes-bidi.mjs.log`). Total gate M164
  16 check menurut akuntansi eval-nya (raw check 1–14 + Puppeteer
  15–16); log fase 1 tidak memuat satu summary `16/16` tunggal, jadi
  angka itu tidak dikutip sebagai satu log. Match role/name exact
  case-sensitive; locator tanpa role/name → `invalid selector`.
- **Arbitrasi pause mode gabungan (M165) — 10/10**
  (`reg-bidi-puppeteer-combined-pause-arbitration-bidi.mjs.log`):
  override request/response/auth yang hanya di-arm satu sisi
  (CDP/BiDi) diterapkan; kedua sisi armed → satu override menang,
  yang kalah dapat error jujur; race dalam BiDi sendiri aman;
  tidak ada yang armed → load normal; tidak ada yang match → tidak
  hang; detach di tengah pause menguras pause dan navigasi kedua
  resolve. Deviasi tercatat tetap: CDP-only non-matching
  `FetchPaused` belum punya fail-open fallback (bentuk lama M50).
- **Iframe frame tree (M179) — 16/16 kedua driver**
  (`reg-playwright-iframe.mjs.log`,
  `reg-bidi-puppeteer-iframe-bidi.mjs.log`): same-origin
  `src`/`srcdoc`/`about:blank` termuat dan script anak jalan,
  `contentWindow` identity + `frames`/`length`/`name`/`src`,
  cross-origin `contentDocument === null` dengan `contentWindow`
  tetap ada, load event, nested iframe, `page.frames()` melihat
  anak, `frame.evaluate` masuk ke anak, CDP `Page.getFrameTree`
  childFrames + URL benar, BiDi `frames()` count/URL benar, src
  setter menavigasi, removal membuang context. Yang diharapkan
  skrip standar — `page.frames()` + `frame.evaluate` — bekerja di
  kedua transport.
- **Shadow DOM piercing (M180) — 15/15 kedua driver**
  (`reg-playwright-shadow.mjs.log`,
  `reg-bidi-puppeteer-shadow-bidi.mjs.log`): attach open/closed,
  enkapsulasi dua arah, retargeting + `composedPath` (closed
  tersembunyi), slot + fallback, declarative shadow DOM, selector
  piercing open root di kedua driver, piercing click retarget ke
  host, CDP `DOM.getDocument` melaporkan `shadowRoots`, BiDi
  ParentNode surface di shadow root.
- **bfcache restore (M181) — 13/13 kedua driver**
  (`reg-playwright-bfcache.mjs.log`,
  `reg-bidi-puppeteer-bfcache-bidi.mjs.log`): gate memakai
  `page.goBack()`/`goForward()` driver sungguhan; back/forward
  me-restore state tanpa re-run script, urutan
  pagehide/pageshow `persisted` + popstate benar, timer beku saat
  parkir dan lanjut setelah restore, reload selalu fresh, cap 2
  LRU (dalam cap restore, lewat cap reload jujur). Restore tidak
  membawa document network triplet sehingga `goBack()` mengembalikan
  null response — paritas Chrome bfcache.
- **Frameset contexts (M182) — 14/14 kedua driver**
  (`reg-playwright-frameset.mjs.log`,
  `reg-bidi-puppeteer-frameset-bidi.mjs.log`): `document.body`
  adalah frameset, frame src termuat + script anak jalan,
  `window.frames`/`length`/index/name, nested frameset + rows,
  layout cell cols/rows, `noframes` tersembunyi, cols setter
  relayout, evaluate via `page.frames()`, frame tree melihat
  3 frame, src setter menavigasi, cross-origin terblokir dengan
  `contentWindow` tetap ada, removal membuang frame context.

## §4 Deviasi tercatat (bukan temuan baru, tidak disembunyikan)

- Iframe/frameset: anak tidak di-paint ke box/cell-nya;
  `postMessage` belum ada; `frameLocator` click/fill penuh
  (node→frame mapping di DOM domain) belum dicoba — yang terbukti
  `page.frames()` + `frame.evaluate`; frame load sinkron di drain
  setelah script parent; fetch gagal memuat dokumen kosong di URL
  ter-resolve dan tetap fire `load`; frameset border/scrolling/margin
  hanya refleksi atribut, `target` navigation belum ada.
- Shadow DOM: tidak ada layout/paint composition (klik input asli ke
  tombol shadow tidak bisa mendarat; gate mem-pin retargeting via
  pierced `dispatchEvent`/`el.click()`), tidak ada CSS
  scoping/`:host`/`::slotted`, `adoptedStyleSheets`,
  `delegatesFocus`, `slotchange`; declarative shadow DOM adalah
  transform pasca-parse.
- bfcache: eligibility spek penuh belum diimplementasikan
  (Cache-Control no-store, unload handler, WebSocket/EventSource
  terbuka tidak memblokir parkir); tidak ada cross-tab bfcache,
  prerender, scroll restoration; bentuk event restore CDP/BiDi
  adalah navigasi standar aktor, bukan event bfcache spesifik spek.
- AX events hanya untuk node yang pernah diminta; BiDi tidak punya
  AX events. Exception BiDi tanpa pesan tetap limitasi
  terdokumentasi. Pause arbitration: CDP-only non-matching
  `FetchPaused` belum fail-open.

## §5 Deliverables

- Log mentah + driver + recount script:
  `~/workspace/autocompat6-logs-v/` (48 file sebelum doc ini ditulis,
  termasuk log parsial smoke BiDi 35/36 dan `smoke-table.md`).
- Doc ini: `docs/AUTOMATION_COMPAT_AUDIT_RESULTS_RERUN5.md`.
- Verifikasi independen parent Testing menyusul di doc yang sama.

## Verifikasi independen parent Testing (2026-12-10 ~09:2x WIB)

Parent memeriksa log mentah `~/workspace/autocompat6-logs-v/` (48
file) dan menjalankan ulang recount sendiri:

- **Kedua jalur GREEN 22/22**: `autocompat-{bidi,cdp}-path.err`
  masing-masing 22 PASS / 0 FAIL, JSON `{"ok":true,"passed":22}`.
- **Gate persis baseline**: combined M122 13/13, worker BiDi 6/6 +
  CDP 4/4, both-live 4/4, attach M148 9/9, ax 44/44, userContext
  12/12, ariaSnapshot cross-check 9/9, evaluate-origins 10/10 —
  semua `ok:true`, 0 FAIL. `exits.tsv`: semua exit 0 kecuali
  stale-keepalive exit 1 yang diharapkan (bukti F2 closed).
- **Recount direproduksi parent** (`recount-protocols.py` dijalankan
  ulang): CDP 113 distinct `Domain.Method` → **92 metode / 16
  domain**, cross-check region dispatch set sama; BiDi **39 arms**
  dari `dispatch.rs`. Delta nol dari M160 selain Page +1
  (`Page.setDocumentContent` M161) yang sudah tercatat.
- **Smoke 36 situs**: tepat 5 baris FAIL di `smoke-table.md` —
  acid3 + uitestingplayground kedua driver, html5test CDP — semua
  eksternal dikenal; CDP 33/36, BiDi 34/36. Log parsial smoke BiDi
  35/36 akibat runtime restart tersimpan apa adanya; hanya smoke
  BiDi diulang.
- **Hygiene**: git hanya doc berubah — nol `.rs`. `findings.md`
  hanya catatan proses, nol temuan engine, DEFERRED 0.

**Verdict parent: fase 2 VERIFIED — BiDi GREEN 22/22, CDP GREEN
22/22, recount 92/16 + 39 arms, permukaan baru M161–M182 terkonfirmasi
dari log fase 1 dengan deviasi Tier 1 tercatat apa adanya.**
