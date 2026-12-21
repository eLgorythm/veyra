# M39 Evaluation — Network events (`page.on('request')`, `networkidle`)

**Status: DONE** (implementation done by subagent; parent
verification complete — see §7)
**Plan:** `docs/M39_PLAN.md`
**Date:** 2026-11-09

## §1. What was built

Playwright can now observe Veyra networking over CDP: `page.on('request' | 'response' | 'requestfinished' | 'requestfailed')`, `page.goto(..., { waitUntil: 'networkidle' })`, `page.waitForLoadState('networkidle')`, and `response.body()` — all through the real CDP `Network` domain, fed by a new engine-side network log.

### veyra-net — redirect hops + error mapping (`crates/veyra-net/src/client.rs`)

- **`RedirectHop { url, status, location, headers }`** (new, exported from the crate root): one followed redirect hop — the URL that answered, its status, the raw `Location` value, and the hop's response headers. The headers are an extension beyond plan §3.1's `{url, status, location}`: the client already had the per-hop headers in the loop, and the engine needs them for an honest `redirectResponse` (an empty header object would be fabricated).
- **`HttpResponse.redirects: Vec<RedirectHop>`**, filled in `fetch_async`'s redirect loop (all four return paths: cache hit, 304, raw-4xx, 2xx). The two other `HttpResponse` constructions in the tree (the CLI fuzz client, the loader's `CannedClient`) were updated with `redirects: vec![]`.
- **`net_error_text(err: &NetError) -> &'static str`** (new, exported): the Chrome `net::ERR_*` mapping. Verified against the driver before writing (§2): DNS → `ERR_NAME_NOT_RESOLVED`, TLS → `ERR_CERT_AUTHORITY_INVALID`, connect-refused → `ERR_CONNECTION_REFUSED` (message-sniffed; `reset` → `ERR_CONNECTION_RESET`, anything else → `ERR_FAILED`), timeout → `ERR_TIMED_OUT`, downgrade / invalid URL / bad scheme / body-too-large / HTTP-status / unclassified I/O → `ERR_FAILED`. `TooManyRedirects` → `ERR_TOO_MANY_REDIRECTS` — the plan's table does not list it; the real Chrome name is more honest than the default (recorded as a deviation in §3).

### veyra-resource — real headers through the loader (`crates/veyra-resource/src/loader.rs`)

- **`LoadedResource` gains `headers: Vec<(String, String)>` + `redirects: Vec<RedirectHop>` + `final_url: String`.** `final_url` is an addition beyond the plan's §3.3 (which only required headers): without it the engine cannot emit the correct `responseReceived.url` for a redirected subresource (the loader is the only place that knows the final URL). `fetch_data` fills all three with empty / `req.url`.
- **`ApiFetch` gains `redirects: Vec<RedirectHop>`** (for the `fetch()` hook's chain).
- **`ResourceError` gains `http_response: Option<HttpResponse>`** + `with_response()` helper: when the loader received an HTTP response but refused to USE it (4xx/5xx status, content-type rejection, over-cap body), the response rides along so the engine can emit an honest `responseReceived` + `loadingFinished` for it. `None` when no response was received (DNS/connect/TLS/timeout, cap refusals before any fetch) — those are `loadingFailed`.
- **`ResourceLoader` gains `last_net_error: Option<NetError>`** + `last_net_error()` accessor (cleared at every `fetch`/`fetch_api` attempt, set on transport failure): the engine's `loadingFailed.errorText` source for subresource failures.
- **`fetch` switches from `client.fetch` to `client.fetch_raw`**: a 4xx/5xx status is now a RESPONSE the engine must report, not a transport error. Non-2xx-with-response → `ResourceError` with reason `HttpStatus({s})` (same string as before — the `/missing.css` assertions in `tests/resources.rs` still pass) and the response attached. Transport errors keep the old mapping (`net_reason`).

### veyra-engine-api — the network log (`crates/veyra-engine-api/src/network.rs`, new, 600+ lines)

- **`NetworkLog`**: per-document records (by requestId, for `getResponseBody`) + the pending CDP event queue, emptied on every navigation. Body store cap 32 MiB total (same as the resource loader's total cap); a body that would overflow is NOT stored and `getResponseBody` honestly errors `"body not retained"`.
- **`NetworkEvent` enum** (`RequestWillBeSent` / `ResponseReceived` / `LoadingFinished` / `LoadingFailed`) with `method()` + `to_json(frame_id)` — `frameId` is injected by the server, not carried by the engine (the engine does not know target ids). Timestamps are `epoch_now()` at record time (consistent with the existing Page events).
- **`emit_chain`** (one helper for every successful fetch): one `requestWillBeSent` per request URL (hop URLs, then the final URL), the 2nd+ carrying the previous hop as `redirectResponse`; one `responseReceived` per hop + the final one; one `loadingFinished`. ALL events share the ONE requestId. Hop `encodedDataLength` is honestly 0 (the client never reads hop bodies).
- **`status_text`**: small standard table only (200/201/202/204/301/302/303/304/307/308/400/401/403/404/405/408/500/501/502/503); anything outside it reports `""` — never guessed.
- **`response_json`**: `fromDiskCache` is ALWAYS `false` — Veyra's cache is in-memory, never disk, and Chrome has no `fromMemoryCache` field here. (The `from_cache` plumbing the plan implied was deliberately dropped; see §3.)
- **Header objects**: original casing kept, duplicate names collapse last-wins (recorded limitation, plan §8).
- **`data:` URLs are never emitted** (single choke point `is_data_url`, applied in every record path): no network fetch happened, and the driver skips them too.
- **Recording entry points**: `record_document_ok` (prepends the document block at position 0 of the pending queue — it runs AFTER `load_html`, so the subresource events are already queued), `record_document_failed`, `record_loaded`, `record_failed_resource` (response-chain vs `loadingFailed` split on `http_response`), `record_fetch` (hook sink records; a failed fetch WITH a received response emits the response chain via the shared `record_response_chain` helper).
- **`NetworkFetchRecord`** (the hook sink payload): request id (minted in the hook), requested + final URL, document URL, kind, status, headers, mime type, body, redirects, `error_text`, `http_response`.

### veyra-engine-api — engine plumbing (`crates/veyra-engine-api/src/lib.rs`)

- **Loader id known BEFORE the fetch (plan §3.2)**: `Engine::navigate_with_loader(url, loader_id)` (actor path) + `pending_loader_id` consumed by `begin_navigation()`; direct `navigate()` calls mint via a static counter (`mint_loader_id`, `"loader-N"`). Exactly ONE `begin_navigation` per navigation: the network path begins in `navigate_network`, the local path in `navigate` — so the actor's id is never discarded by a second mint (that double-mint trap was caught while writing the code, before any test ran).
- **`navigate_network` now uses `fetch_raw`**: a 4xx/5xx status LOADS as the document (Chrome behaviour — the M6 test `navigate_404_is_http_status` was updated to the new behaviour, see §3). Only a transport failure fails the navigation, recorded as `requestWillBeSent` + `loadingFailed` first. The document triplet is recorded after `load_html` returns (prepended). A fetch that succeeds but is refused by the content-type gate is still recorded (the fetch DID happen) before the `UnsupportedContentType` error returns.
- **`fetch_resource_logged(req)`**: the ONE wrapper for all three engine subresource call sites (stylesheets, scripts, images in `load_subresources` / `load_images`) — fetch + record, never scattered. Failed `data:` images are skipped by the log (no network event), and a decode failure after a successful fetch keeps its `loadingFinished` (the HTTP fetch succeeded).
- **Hook sink**: `network_hook_records: Rc<RefCell<Vec<NetworkFetchRecord>>>`, cloned into the `fetch()` hook (kind `Fetch`, always GET) and the module hook (kind `Script`, with `http_response` on failure). `after_js` drains it into the log after EVERY JS entry point — so `evaluate` / `call_function_on` / `run_scripts` / timer ticks all land before the actor drains.
- **Public API**: `take_network_events()`, `get_response_body(request_id) -> Result<(String, bool), String>` (base64-encodes via the existing `encode_base64` when the body is not valid UTF-8), `current_loader_id()`, `navigate_with_loader()`.
- `load_html` clears the log (a directly loaded document is a new document); `load_subresources` clears the hook sink as part of its per-document reset.

### veyra-devtools — actor + server (`crates/veyra-devtools/src/actor.rs`, `server.rs`)

- **`TargetEvent::NetworkEvents { target_id, events: Vec<NetworkEvent> }`** (new variant). The actor drains `engine.take_network_events()` and broadcasts after EVERY engine call that can fetch: `navigate_on_tab` (BEFORE `InfoChanged` / `ContextsRecreated` / `LoadFired`, and after a FAILED navigate too — a refused host still produced events), `Evaluate`, `CallFunctionOn`, `CreateTarget` (when it navigates), and the 10 ms timer-tick branch (for `fetch()` inside a `setTimeout`, broadcast for the active tab).
- **`navigate_on_tab` restructured**: the actor's `NEXT_LOADER` id is minted FIRST and passed via `navigate_with_loader` (the old code minted it AFTER the navigate — that ordering is exactly what M39 inverts).
- **`EngineCommand::GetResponseBody` + `EngineActor::get_response_body`** (reply `Option<Result<(String, bool), String>>`: `None` = no such target).
- **Server arms**: `Network.enable` / `Network.disable` split OUT of the M21 accept-only arm into real arms (enable sets `session.network_enabled`, accepts any params, replies `{}`); `Network.getResponseBody` arm (`requestId` required → actor → `{body, base64Encoded}` / honest error). Other Network methods stay unarmed (-32601).
- **`event_texts` `NetworkEvents` arm**: serializes each event with `frameId` injected from the target id, sent ONLY to sessions on that target with `network_enabled` (named sessions AND the default page session, mirroring the `LoadFired` pattern).
- **BiDi** (`crates/veyra-bidi/src/dispatch.rs`): the exhaustive `target_event_to_bidi_events` match gained a `NetworkEvents { .. } => Vec::new()` arm — CDP Network events have no BiDi equivalent in this milestone (no `network` module in the BiDi server yet); a BiDi `network.beforeRequestSent` stream is a separate milestone. This was a compile error (E0004), not a design choice made in advance.

## §2. Driver evidence (playwright-core 1.65.0, re-verified)

Verified from the driver source before mapping `errorText` (plan §3.5), by reading `node_modules/playwright-core/lib/server/registry/dependencies/.../coreBundle.js` (the M39 subagent's audit; line numbers are from that bundle):

- **`errorText` is passed through verbatim**: `CRNetworkManager._onLoadingFailed` stores `params.errorText` as the request's failure text (`request._setFailureText(params.errorText)`), and `Request.failure()` exposes it as `errorText`. The navigation-abort error reads `request.failure().errorText`. So the string MUST be a real Chrome `net::ERR_*` name — a Veyra-internal message would surface verbatim to the user as the goto failure reason.
- **Redirect = same requestId + `redirectResponse`**: `_handleRequestRedirect` is called with the `redirectResponse` of the N+1-th `requestWillBeSent`, looking the old request up by requestId. A new requestId per hop would create a phantom second request in the driver.
- **`_onResponseReceived` requires the request to already exist** (from a prior `requestWillBeSent`); it returns early for an unknown requestId (unless from a service worker). So the event order per request is load-bearing: `requestWillBeSent` first, always.
- **`isNavigationRequest = requestId === loaderId && type === "Document"`**: the document requestId MUST equal the loaderId — the reason the actor mints the loader id before the fetch.
- **`data:` URLs are skipped by the driver**; `frameId` must resolve via `frameNavigated` (Veyra emits it with `frame_id(target_id)`); `initiator` is only read when interception is on.
- **`networkidle` is driver-side** (in-flight tracking + 500 ms quiet timer): Veyra needs only the correct event triplets, NO networkidle timer of its own.
- **`Network.setCacheDisabled` / `setExtraHTTPHeaders`** are only called on-demand (the driver tolerates them staying unarmed); **`requestWillBeSentExtraInfo` / `responseReceivedExtraInfo`** absence is tolerated — Veyra does NOT emit them.

## §3. Design decisions (deviations from the plan, with reasons)

1. **404/5xx loads as the document (plan §5 Gate 1 step 5 required it; the M6 test contradicted it).** `navigate_network` uses `fetch_raw` and only transport failures fail the navigation. `NavigationError::HttpStatus` is kept (still reachable via the 304-no-cache edge in `fetch_raw`) and the M6 test `navigate_404_is_http_status` was replaced by `navigate_404_loads_as_document` (loads, title `""`, `last_http_status == Some(404)`, triplet with status 404, body retained). No other test depended on the old behaviour (checked by grep: only `network.rs:47-48`).
2. **`RedirectHop` carries `headers`** (plan §3.1 lists only `{url, status, location}`). The client already had the hop headers; without them `redirectResponse.headers` would be `{}` — fabricated. The extra field costs nothing and makes the redirect chain honest.
3. **`TooManyRedirects` → `net::ERR_TOO_MANY_REDIRECTS`** (plan §3.5's table defaults it to `ERR_FAILED`). The real Chrome name exists and is more honest than the default.
4. **`LoadedResource` gains `final_url`** (plan §3.3 only required headers). Without it the engine cannot emit the correct `responseReceived.url` for a redirected subresource — the loader is the only place that knows the final URL.
5. **`fromDiskCache` is always `false`, and the `from_cache` plumbing was dropped** (plan §3.5 lists the field without fixing its value). Veyra's cache is in-memory; Chrome's `fromDiskCache` is literally disk, and there is no `fromMemoryCache` field. Reporting `true` for a memory-cache hit would be a lie about disk.
6. **Document triplet recorded AFTER `load_html`, prepended at position 0** (plan §3.3's literal wording). The fetch completes before `load_html`, but the log is cleared by `load_html` — recording before it would be wiped. The prepend (drain + splice) keeps the wire order document-first without a second clear.
7. **A fetch refused by the content-type gate is still recorded** (plan does not cover it). The fetch DID happen; the network event describes the fetch, not the parse. Same reasoning as a 404 subresource the loader refuses to use.
8. **One `begin_navigation` per navigation, split by path** (plan §3.2). Putting the begin in both `navigate()` and `navigate_network()` would double-mint and discard the actor's id — the engine's events would carry a different loaderId than the `Page.navigate` reply. The begin lives in `navigate_network` (network path) and in `navigate`'s local branch.
9. **Hook sink drained in `after_js`, not in the loader** (plan §3.3's "ONE wrapper helper" covers the engine call sites; the JS hooks cannot call it because they cannot borrow the engine). The sink is the same pattern as the M10 `module_resources` sink, and `after_js` runs after every JS entry point, so no hook record can sit undrained past the actor's drain.
10. **`NetworkFetchRecord` carries `http_response`** (not in the plan's §3.3 sketch). Without it a failed module import with a received 4xx response could only be `loadingFailed` — the same dishonesty the `ResourceError.http_response` field exists to prevent for subresources.
11. **BiDi `NetworkEvents` arm returns `Vec::new()`** (not in the plan — forced by the compiler, E0004). CDP-only in M39; BiDi network events are a separate milestone.
12. **`statusText` table has 21 entries** (plan §3.5 names 200/404 as examples and says "small table, DON'T guess outside the table"). The table is the standard reason phrases only; anything outside it is `""`.

## §4. Test results (subagent's own runs)

Per-suite counts from the subagent's own runs (sequential; logs in `~/workspace/m39-logs/`):

- **veyra-net**: 31 passed (was 29 pre-M39: +2 in `tests/client.rs` — `redirect_chain_raw_reports_same_hops` and `net_error_text_maps_to_chrome_names`; the pre-existing `redirect_chain_reaches_final_url` already covered the follow path). Log: `net.txt`.
- **veyra-resource**: 17 passed (unchanged count; loader behaviour preserved — the 404 reason string is still `HttpStatus(404)`). Log: `resource.txt`.
- **veyra-engine-api `--test network`**: 11 passed (5 pre-existing + 6 new M39 tests: document triplet, subresource types, redirect same-requestId, failed navigation `ERR_CONNECTION_REFUSED`, `fetch()` recording, store emptied after second navigation). Log: `engine-network.txt`.
- **veyra-devtools `--test integration network_`**: 3 passed (new: triplet + `getResponseBody`, disable stops events, unknown id errors). Log: `devtools-network.txt`.
- **Full battery** (sequential, exit 0, 0 failed everywhere): default **768/768** (baseline 757 → +11), real-text **788/788** (baseline 777 → +11), no-default **768/768** (baseline 757 → +11). Per-binary diff against the M38 logs (`m38-logs/test-default-rerun.txt`, `test-no-default.txt`) shows exactly three binaries moved in each configuration — devtools `integration.rs` 82→85, engine-api `network.rs` 5→11, veyra-net `tests/client.rs` 12→14 — and nothing else; no other suite lost or gained a test. Logs: `battery-default.txt`, `battery-real-text.txt`, `battery-no-default.txt`.
- **Fuzz** (release binary, rebuilt): **2000/2000 iterations, 0 panics** (slowest iteration 934 µs, #1710). Log: `fuzz.txt`.
- **M11 hashes**: `m11_style_hashes_unchanged` and `m11_geometry_hashes_unchanged` both pass — byte-identical, never updated. Logs: `m11-style.txt`, `m11-geometry.txt`.

## §5. Gates

- **Gate 1 — `playwright-network.mjs` (NEW): GREEN, `{"ok":true}`.** `page.goto('/', { waitUntil: 'networkidle' })` resolves; document + css + js + img requests seen, all responses 200, `requestfinished` == request count, `requestfailed` empty; `response.body()` for the document contains `NETWORK-MARKER`; redirect goto resolves to `/final` with the `/final` request seen and still no failures; 404 goto resolves with the 404 response recorded and `requestfailed` still empty; refused-host goto rejects and the `requestfailed` entry carries `net::ERR_CONNECTION_REFUSED`; `waitForLoadState('networkidle')` resolves after a normal goto. Log: `gate1.txt`.
- **Gate 2 — `cdp-network.mjs` (NEW): GREEN, `{"ok":true}`.** Raw CDP: `Network.enable` replies `{}`; document triplet arrives first with requestId == the navigate reply's loaderId and real `content-type` headers; stylesheet + script triplets with types `Stylesheet` / `Script` and fresh `req-` ids; `Network.getResponseBody` returns the document body (marker, `base64Encoded: false`) and the stylesheet body; unknown requestId errors with "unknown request id"; `Network.disable` replies `{}`. Log: `gate2.txt`.
- **Regressions (NOT modified, all byte-identical, all GREEN)**: `playwright-dom-mo.mjs` (`{"ok":true,"text":"Target text","liCount":3,"lateText":"Late text","box":{"x":0,"y":0,"width":200,"height":100},"hiddenBox":null}`), `playwright-stable.mjs` (rect 200×100, rAF + `performance.now()` increasing), `playwright-click.mjs` (`{"ok":true,"count":"5"}`), `playwright-keyboard.mjs` (`{"ok":true,"value":"!Efan"}`). Logs: `regr-*.txt`.

## §6. Known gaps & deviations (recorded, not hidden)

- **NO interception** (no Fetch domain): `Network.setRequestInterception` / `Fetch.enable` stay unarmed. The driver never calls them unprompted.
- **NO WebSocket events** (`Network.webSocketCreated` etc.): Veyra has no WebSocket client API.
- **NO `Network.setCacheDisabled` / `setExtraHTTPHeaders`** (unarmed; the driver only calls them on-demand).
- **NO `requestWillBeSentExtraInfo` / `responseReceivedExtraInfo`** (the driver tolerates their absence).
- **NO `Network.getRequestPostData`** (Veyra never POSTs), no service-worker events.
- **`data:` URLs are not emitted** (the driver skips them too).
- **Duplicate headers collapse last-wins** in the header objects (original casing kept).
- **All Network events arrive after the `Page.navigate` response** (synchronous burst — same as `LoadFired` since M21). The driver tolerates it: its in-flight tracking processes the burst, then `networkidle`'s quiet timer runs.
- **`encodedDataLength` = received body length** (no compression info; hyper does not decompress).
- **Hop `encodedDataLength` is 0** (hop bodies are never read by the client).
- **`statusText` is `""` outside the 21-entry table** — never guessed.
- **BiDi has no network events yet** (`target_event_to_bidi_events` returns nothing for `NetworkEvents`); Puppeteer's BiDi network observation (`page.on('request')` over BiDi) is therefore still unavailable — CDP is the path for it.
- **Blur-`change` double-fire for setValue-type fills and Backspace-at-caret-0 `beforeinput`-without-`input`** (M38 §7 findings) are untouched by M39.

## §7. Parent verification

**DONE — M39 dinyatakan selesai 2026-11-09 ~05:50 WIB.**
Semua angka di bawah dari run saya sendiri (log di
`~/workspace/m39-logs/v-*.txt`; log agent di `m39-logs/`
tanpa prefix `v-`).

**Baterai (sekuensial, exit 0):** default **768/768** (0
warning); real-text **788/788** (2 baris warning =
pre-existing `veyra-paint` raster.rs:241 + summary, sama
seperti M38); no-default **768/768**. Per-crate: paint
35 (+5 engine-api = 40), bidi 28, devtools **90** (+3),
stub 9, veyra-net 31, engine-api network 11. **M11
hashes** keduanya hijau, byte-identik. **Fuzz**
(release, rebuild): **2000/2000, 0 panics** (slowest
953 µs #1710 — nomor iterasi sama dengan run agent).

**Gate 1** `playwright-network.mjs`: **HIJAU**,
`{"ok":true}`, exit 0 (run saya). **Gate 2**
`cdp-network.mjs`: **HIJAU**, `{"ok":true}`, exit 0
(run saya). **Regresi** (tidak dimodifikasi, run saya):
dom-mo byte-identik M34, stable hijau, click
`{"ok":true,"count":"5"}`, keyboard
`{"ok":true,"value":"!Efan"}`.

**Probe saya (temp script di client dir, dihapus
sesudah run):**
1. Redirect dokumen (raw CDP): `/redir` 302 →
   `/final` 200, requestId SAMA = loaderId
   (`"loader-1"`), `redirectResponse.status` 302 pada
   hop kedua, urutan RWS → RR(302) → RWS → RR(200) →
   LF. Bentuk Chrome persis.
2. Subresource redirect: `/img-redir` 302 →
   `/img.png` 200, requestId SAMA (`req-2`),
   `responseReceived.url` = URL FINAL (`/img.png`) —
   deviasi 4 terbukti benar; `getResponseBody`
   `base64: true`, len 96 (PNG 70 byte → 96 karakter
   base64, hitungannya cocok). Urutan event: dokumen
   dulu, lalu subresource — prepend deviasi 6 bekerja.
3. `fetch()` di dalam `setTimeout` (Playwright):
   `page.on('request')` + `response` 200 untuk
   `/api.json` terlihat, title ter-set — jalur drain
   timer-tick actor (yang tidak dicakup Gate 1/2)
   terbukti bekerja lewat driver asli.

**Pemeriksaan deviasi 1 (404/5xx load sebagai
dokumen) — DITERIMA, dengan alasan:** perilaku lama
(goto 404 = error) SALAH menurut Chrome — Playwright
`goto` resolve pada 404 dan driver memperlakukannya
sebagai `loadingFinished` dengan status 404, bukan
failure. Tes lama diganti, bukan dihapus diam-diam
(grep: tidak ada lagi `navigate_404_is_http_status`);
tes baru menegaskan triplet 404 + body `"nope"` +
`last_http_status == Some(404)`. `NavigationError::
HttpStatus` tetap bisa dicapai lewat edge 304-tanpa-
cache (`client.rs:605`) — saya baca kodenya.

**Deviasi lain — semua DITERIMA:** 2 (headers di
`RedirectHop` — tanpa itu `redirectResponse.headers`
bohong), 3 (`ERR_TOO_MANY_REDIRECTS` nama Chrome
asli), 4 (`final_url` — dibuktikan probe 2), 5
(`fromDiskCache` selalu `false` — jujur, cache Veyra
in-memory bukan disk; TIDAK ADA perubahan perilaku
vs M38 karena Network events belum ada sebelumnya),
7 (content-type gate tetap tercatat — fetch memang
terjadi), 8 (satu `begin_navigation` — saya baca
`begin_navigation()`: ambil `pending_loader_id` atau
mint; actor id tidak pernah terbuang), 9 (drain hook
sink di `after_js` — dibuktikan probe 3), 10
(`http_response` di `NetworkFetchRecord`), 11 (arm
BiDi kosong, dipaksa compiler — BiDi network events
milestone terpisah), 12 (tabel `statusText` 21 entri,
di luar itu `""`).

**Catatan kecil:** probe pertama saya sendiri gagal
di fixture (subresource saya taruh di `/`, bukan di
`/final` yang dinavigasi) — bukan bug Veyra; probe
kedua dengan fixture benar hijau. Tidak ada server
liar tersisa (`ps` bersih sesudah semua run).

Kriteria DONE §7 plan terpenuhi: Gate 1 + Gate 2
hijau, regresi hijau, baterai naik persis +11 di
ketiga konfigurasi (hanya 3 suite bergerak), fuzz
hijau, M11 identik. **M39 DONE.**

## §9. Files changed

- `crates/veyra-net/src/client.rs` — `RedirectHop`, `HttpResponse.redirects`, `net_error_text`, hop recording in `fetch_async`.
- `crates/veyra-net/src/lib.rs` — export `RedirectHop`, `net_error_text`.
- `crates/veyra-net/tests/client.rs` — redirect-hop assertions (+2 tests), `net_error_text` mapping test.
- `crates/veyra-resource/src/loader.rs` — `LoadedResource` (+`headers`/`redirects`/`final_url`), `ApiFetch` (+`redirects`), `ResourceError` (+`http_response`), `ResourceLoader.last_net_error`, `fetch` → `fetch_raw` with HttpStatus handling.
- `crates/veyra-cli/src/resource_fuzz.rs` — fuzz client `HttpResponse` gains `redirects: vec![]`.
- `crates/veyra-engine-api/src/network.rs` — NEW: `NetworkLog`, `NetworkEvent`, `NetworkRecord`, `NetworkFetchRecord`, `NetworkKind`, `status_text`, `content_type_of`, `epoch_now`, `next_request_id`, `ResponseBodyError`, `NETWORK_STORE_CAP_BYTES`.
- `crates/veyra-engine-api/src/lib.rs` — `mod network` + re-exports, `network_log` / `current_loader_id` / `pending_loader_id` / `network_hook_records` fields, `navigate_with_loader`, `begin_navigation`, `fetch_resource_logged`, hook-sink recording in the `fetch()` + module hooks, `after_js` drain, `take_network_events`, `get_response_body`, `navigate_network` → `fetch_raw` + document recording, `load_html` log clear.
- `crates/veyra-engine-api/tests/server.rs` — `/redir` (302 → `/final`) + `/final` routes.
- `crates/veyra-engine-api/tests/network.rs` — `navigate_404_is_http_status` → `navigate_404_loads_as_document` + 6 new M39 tests.
- `crates/veyra-devtools/src/actor.rs` — `TargetEvent::NetworkEvents`, `EngineCommand::GetResponseBody` + `EngineActor::get_response_body`, `broadcast_network_events` helper, `navigate_on_tab` loader-id-first restructure, drains in Evaluate / CallFunctionOn / CreateTarget / timer-tick arms.
- `crates/veyra-devtools/src/server.rs` — `Session.network_enabled`, real `Network.enable` / `Network.disable` / `Network.getResponseBody` arms, `event_texts` `NetworkEvents` arm.
- `crates/veyra-devtools/tests/integration.rs` — `network_fixture_server` + `send_collect_navigation` helpers, 3 new M39 tests.
- `crates/veyra-devtools/tests/client/cdp-network.mjs` — NEW Gate 2.
- `crates/veyra-devtools/tests/client/playwright-network.mjs` — NEW Gate 1.
- `crates/veyra-bidi/src/dispatch.rs` — `NetworkEvents => Vec::new()` arm (compile fix, E0004).
- Docs: `docs/NETWORK_EVALUATION.md` (this file), `DEVTOOLS_EVALUATION.md` §3.19, `ENGINE_DECISIONS.md` §48, `ARCHITECTURE.md` §3.43, `ROADMAP.md`, `COMPATIBILITY.md`.
