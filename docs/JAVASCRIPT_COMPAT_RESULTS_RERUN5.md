# Re-run 7 Fase 3 — JavaScript Compatibility vs Baseline M182: Hasil Builder

Builder fase 3, 2026-12-10. Plan: `docs/JAVASCRIPT_COMPAT_PLAN_RERUN5.md`.
Log mentah: `~/workspace/jscompat6-logs-v/` (15 file: driver
`run-jscompat6.sh` + `driver.out` + log/err tiap run + `findings.md`).
Binary M182 diverifikasi sha sebagai perintah abort di driver
(debug `bb280b87…`, release `76993a36…`); `pgrep -x cargo/veyra`
bersih sebelum run. Nol perubahan `.rs`/engine, nol perubahan skrip
suite. DEFERRED **0**.

## Tally vs baseline re-run 6 (M160)

| Run | Hasil | Baseline |
|---|---|---|
| jscompat BiDi (Puppeteer) | **`{"ok":true,"passed":80,"failed":[],"deferred":[]}`** | 80/0/0 |
| jscompat CDP (Playwright) | **`{"ok":true,"passed":80,"failed":[],"deferred":[]}`** | 80/0/0 |
| Cross-path `veyra both` | **`{"ok":true,"passed":6,"failed":[]}`** | 6/6 |
| Diag G2 `BOTH7_SLEEP_MS=0` ×2 | exit 0 dua-duanya, `polling_order:"sync,promise,queue,timeout"` | sama |
| Diag3 (N1/N2) | exit 0, nilai di bawah | sama |

Per-section kedua jalur identik: **A 11, B 10, C 4, D 11, E 12,
F 24, G 8 = 80**. Nol baris FAIL, nol DEFERRED di kedua `.err`.
Semua exit 0 (`driver.out`).

Catatan diag:

- **G2**: `polling_order` tetap `sync,promise,queue,timeout` pada
  0 ms, dua kali. `after_goto` kali ini sudah menampilkan urutan
  penuh (run 6: `unset`) — variansi timing observasi; urutan yang
  menjadi bukti G2 sama. Workaround 300 ms tetap tidak ada.
- **N1** tetap nilai M160: `same_evaluate_pathname:"/pushed3"`,
  `later_command_pathname:"/pushed3"`.
- **N2 tidak berubah walau bfcache Tier 1 (M181) sudah ada**:
  `after_back` tetap `evalMarker:"<wiped>"`,
  `popMarker:"popstate:/"`. Traversal diag3 adalah same-document
  (pushState), bukan restore dokumen bfcache — perilaku konsisten,
  dicatat apa adanya.
- **N3** (exception BiDi tanpa pesan) terkonfirmasi fase 2 sebagai
  limitasi terdokumentasi; tidak diulang di fase ini.

## F1–F4 + G2 tetap CLOSED

Empat baris PASS ada di **kedua** log (di `.err`, pola yang sama
seperti run-run sebelumnya):

- F1 `(A) window.onerror records the thrown error` — PASS BiDi+CDP
- F2 `(D) mouse click moves focus to the clicked input` — PASS BiDi+CDP
- F3 `(F) URL.href includes the fragment (WHATWG)` — PASS BiDi+CDP
- F4 `(F) location.href assignment navigates` — PASS BiDi+CDP
- G2 — diag probe 0 ms ×2 di atas (bukan check bernomor, tetap begitu)

## Audit cakupan permukaan JS M161–M182

Suite jscompat tidak berubah sejak run 4 (80 check); permukaan baru
M161–M182 **tidak ada yang ter-cover penuh oleh check jscompat** —
semuanya ter-cover gate milestone yang jalan di regresi fase 1
(`~/workspace/testcap7-logs-v/reg-*.log`, kedua driver kecuali
dicatat). Ini bahan fase 4 (report-first), bukan kegagalan.

| Permukaan | jscompat | Gate regresi fase 1 |
|---|---|---|
| document.write Tier 1 + `page.setContent` (M161) | — | document-write kedua driver |
| Form/DOM APIs (M162) | hanya `(D) input event` | form + document-forms kedua driver |
| AX events (M163) | — (automation, fase 2) | playwright-ax-events |
| BiDi accessibility locator (M164) | — (automation, fase 2) | locate-nodes-accessibility BiDi |
| Pause arbitration (M165) | — (automation, fase 2) | combined-pause-arbitration BiDi |
| `Headers` (M166) | — | headers BiDi |
| `bodyUsed` (M167) | — | (di gate headers/request-response) |
| `X-HTTP-Method*` (M168) | — | xhttp-method BiDi |
| XHR upload + ProgressEvent (M169) | hanya `(F) XHR async` | xhr-upload BiDi |
| `Request`/`Response` + `fetch(Request)` (M170) | fetch checks ada, konstruktor tidak | request-response BiDi |
| Sibling family (M171) | — | sibling-family BiDi |
| Worker `navigator` (M172) | — (suite tanpa check worker) | worker-navigator BiDi |
| Import-map `"scopes"` (M173) | `(B) import maps` dasar | import-map-scopes BiDi + import-maps kedua driver |
| `location.hash` + assign/replace/reload (M174) | `(F) location.href assignment` saja | location-hash-reload kedua driver |
| `ErrorEvent`/`DOMException`/`reportError` (M175) | `(A) window.onerror` saja | error-event-dom-exception kedua driver |
| Timer/handler throws (M176) | — | timer-handler-error kedua driver |
| `TextEncoder`/`TextDecoder` (M177) | — | text-encoding kedua driver |
| WebSocket binary frame (M178) | `(F) WebSocket echo` teks | websocket-binary kedua driver |
| iframe Tier 1 (M179) | — | iframe + iframe-nocontext kedua driver |
| Shadow DOM Tier 1 (M180) | — | shadow kedua driver |
| bfcache Tier 1 (M181) | — (diag3 N2 same-document) | bfcache kedua driver |
| Frameset Tier 1 (M182) | — | frameset kedua driver |

Tidak ada permukaan M161–M182 yang tanpa cover sama sekali; yang
belum ada adalah baris jscompat-nya. Usulan penambahan check adalah
materi fase 4 — tidak dibangun di fase ini sesuai aturan
report-first.

## Deliverables

- Log: `~/workspace/jscompat6-logs-v/` (driver + 6 run log/err +
  `driver.out` + `findings.md`).
- Doc hasil ini. Verifikasi independen parent Testing menyusul di
  doc yang sama.

## Verifikasi independen parent Testing (2026-12-10 ~09:2x WIB)

Parent memeriksa log mentah `~/workspace/jscompat6-logs-v/` (15
file): tally JSON `{"ok":true,"passed":80,"failed":[],"deferred":[]}`
kedua jalur, cross-path `{"ok":true,"passed":6}`; `.err` masing-
masing 80 PASS / 0 FAIL / 0 DEFERRED, both 6 PASS. Check F
(window.onerror, URL.href fragment, location.href) PASS di log.
Diag G2 `polling_order:"sync,promise,queue,timeout"` ×2; N1
same-evaluate `/pushed3`; N2 `evalMarker:"<wiped>"` +
`popstate:/` — konsisten, traversal same-document bukan restore
bfcache. Git hanya doc berubah, nol `.rs`.

**Verdict parent: fase 3 VERIFIED — 80/0/0 kedua jalur, cross-path
6/6, DEFERRED 0, persis baseline; permukaan JS M161–M182 ter-cover
gate milestone fase 1, usulan cakupan jscompat masuk fase 4
report-first.**
