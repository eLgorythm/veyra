# M59 — BiDi network events (`network.beforeRequestSent` / `responseStarted` / `responseCompleted` / `fetchError`) + `network.getData`

**Status: DONE — verified by parent 2026-11-10 ~18:50 WIB. See `docs/NETWORK_BIDI_EVALUATION.md` §7. Chain M56–M59 COMPLETE.**

Last milestone of the M56–M59 chain El authorized 2026-11-10 ("oke selesaikan semua").
Closes the gap the M39 code itself names: BiDi drops every network event today
(`TargetEvent::NetworkEvents { .. } => Vec::new()`, `dispatch.rs:2516`).

## 0. Step 0 probe (do FIRST, record the numbers)

Against the current build, raw BiDi over websocket: `session.subscribe` with
`events: ["network"]`, `browsingContext.navigate` to the fixture server, then
`network.getData` with `{dataType: "response", request: "req-0"}`. Expected
today: **zero** `network.*` events arrive, and `network.getData` errors as an
unknown method. If either already works, stop and re-audit — the plan is stale.

## 1. What the driver needs (parent-verified from Puppeteer-core 25.16.0)

Puppeteer subscribes to the whole `network` module at `Browser.create`
(`subscribeModules` in `bidi/Browser.js` includes `'network'`) — no
subscription work is needed on our side; `Session::subscribed_to`
(`session.rs:45`, prefix match) already covers `network.*`.

`bidi/core/BrowsingContext.js:241` — `page.on('request')` comes from
`network.beforeRequestSent` with `redirectCount === 0` and
`event.context === this.id`; redirect hops (`redirectCount > 0`) are
ignored there and handled in `Request`.

`bidi/core/Request.js` — one `Request` per `beforeRequestSent` (matched by
`event.request.request === this.id` AND `redirectCount`); it subscribes to:
- `network.beforeRequestSent` (redirect hop: `redirectCount === old + 1` →
  `this.#redirect`, emit `redirect`; also the after-auth workaround — read
  the code, do not re-derive it);
- `network.fetchError` (same request id + same `redirectCount` → `#error =
  event.errorText`, emit `error`);
- `network.responseStarted` (same match → `#response = event.response`,
  emit `response`; also copies `event.request.headers` and
  `event.request.timings` over the stored event);
- `network.responseCompleted` (same match → emit `success`; 3xx does NOT
  dispose, everything else does).

Fields Puppeteer actually reads (everything else in the event is ignored,
but the spec shape must still be complete — see §2):
- `event.context` (string tab id), `event.redirectCount` (number),
  `event.navigation` (nullable — `?? undefined` is tolerated, but a real
  navigation id for the document request is better if cheap; see §5c),
  `event.request.request` (string id), `.url`, `.method`,
  `.headers` (**array** of `{name, value}` — `find(header =>
  header.name.toLowerCase() === 'authorization')` runs on it),
  `.timings` (copied on later events; `Request.timing()` returns it
  verbatim), `.bodySize` (`hasPostData` is `bodySize > 0`).
- `event.response.url` / `.status` / `.statusText` / `.headers` (**array** —
  `BidiHTTPResponse.headers()` iterates `for (const header of
  this.#data.headers)`), `.fromCache` (drives the
  `requestservedfromcache` page event).
- `event.errorText` (fetchError).

`response.text()` / `response.buffer()` / `request.fetchPostData()` do NOT
use CDP — they call **`network.getData`** (`bidi/core/Request.js:251,271`):
`{dataType: 'response' | 'request', request: <id>}` →
`{bytes: {type: 'string' | 'base64', value}}`. Unknown id must error with a
message containing **`No resource with given identifier found`** — Puppeteer
maps exactly that string to "Could not load response body for this request"
(`Request.js:277`). `getData` with `dataType: 'request'` is only ever called
when `hasPostData` is true, i.e. when our own `beforeRequestSent` reported
`bodySize > 0` — so **only report `bodySize > 0` when the request body is
actually stored** (see §5e).

## 2. The event shapes (W3C BiDi `network` module)

- `network.beforeRequestSent`: `{context, navigation, redirectCount,
  request: {request, url, method, headers: [{name, value}], cookies: [],
  destination, initiatorType}, timestamp, ...}` — `timestamp` is an integer,
  milliseconds since the Unix epoch.
- `network.responseStarted` / `network.responseCompleted`: same `request`
  object plus `response: {url, protocol, status, statusText, fromCache,
  headers: [{name, value}], mimeType, bytesReceived}`.
- `network.fetchError`: `{context, navigation, redirectCount, request,
  errorText, timestamp}`.
- `network.getData` result: `{bytes: {type, value}}` — `type: 'string'` when
  the bytes are valid UTF-8, `'base64'` otherwise (mirror the CDP
  `base64Encoded` convention in `network.rs`).

## 3. What the engine already has (do not rebuild it)

- `NetworkEvent` (`crates/veyra-engine-api/src/network.rs:164`):
  `RequestWillBeSent { request_id, loader_id, document_url, url, method,
  headers: Vec<(String, String)>, kind, redirect_response: Option<Value>,
  timestamp: f64, wall_time: f64 }`, `ResponseReceived { request_id,
  loader_id, kind, response: Value, timestamp }`, `LoadingFinished {
  request_id, encoded_data_length, timestamp }`, `LoadingFailed {
  request_id, kind, error_text, timestamp }`.
- **Redirects reuse ONE requestId** (`network.rs:15`): the N+1-th
  `RequestWillBeSent` for the same id carries `redirect_response: Some`.
  The BiDi side derives `redirectCount` from that (see §5a).
- `NetworkRecord { request_id, url, kind, status, body: Option<Vec<u8>>,
  encoded_data_length }` + `NetworkLog` — the response body store behind
  CDP `Network.getResponseBody`. Reuse it for `network.getData`.
- `response_json` (`network.rs:306`): the CDP response shape — `url`,
  `status`, `statusText` (small table, `status_text`), `headers` as an
  **object** (must be converted to an array for BiDi), `mimeType`,
  `fromDiskCache: false` (always — Veyra's cache is in-memory),
  `encodedDataLength`.
- `NetworkKind`: `Document | Stylesheet | Script | Image | Fetch`
  (`type_str` gives the CDP strings). BiDi `destination` mapping (builder
  verifies against the spec): Document → `"document"`, Stylesheet →
  `"stylesheet"`, Script → `"script"`, Image → `"image"`, Fetch → `""`.
- Per-tab drain: `Engine::take_network_events_for(tab_id)`
  (`lib.rs:2724`) — the same source the CDP actor drains in
  `broadcast_network_events` (`actor.rs:2127`). The BiDi server receives
  them as `TargetEvent::NetworkEvents { target_id, events }` — a
  **post-command burst** (same honest ordering as CDP `LoadFired`).
  `page.on('request')` therefore fires when the burst arrives, not while
  the fetch is in flight — observation only, which is what Puppeteer
  needs; `networkidle` is proven by Gate 1, not assumed.

## 4. Where the code goes

- **Events:** the `TargetEvent::NetworkEvents` arm of
  `target_event_to_bidi_events` (`crates/veyra-bidi/src/dispatch.rs:2326`,
  signature `(state: &Arc<ServerState>, session: &Option<String>, event:
  &TargetEvent) -> Vec<BidiEvent>`) — replace the `Vec::new()` at `:2516`.
  One `BidiEvent` per engine event, each gated by its own `wants_event`
  call (`network.beforeRequestSent`, `network.responseStarted`,
  `network.responseCompleted`, `network.fetchError`). `BidiEvent::new`
  takes the method name + the params object.
- **Command:** a `"network.getData"` arm in the `dispatch` match
  (`dispatch.rs:62–158`, next to `script.evaluate`). Params: `dataType`
  (`"response"` | `"request"` — anything else → `invalid argument`),
  `request` (string id — missing/non-string → `invalid argument`).
  Looks the body up in the tab's `NetworkLog` records (the same store CDP
  `getResponseBody` reads — find its accessor and reuse it, do not add a
  second store). Unknown id / unretained body → error whose message
  contains `No resource with given identifier found` (§1).
- No subscription, session, or protocol-table work: `subscribed_to`
  already prefix-matches `network`, and Puppeteer subscribes to the module.

## 5. Decisions the builder must make (record each in eval §5)

a. **redirectCount source.** Counting `RequestWillBeSent` hops per
   request_id *within one batch* works only if a redirect chain's hops
   always arrive in one `TargetEvent::NetworkEvents` batch. Check the
   loader: if hops can span batches, keep per-`(target_id, request_id)`
   counters in `ServerState` (reset when a `RequestWillBeSent` with
   `redirect_response: None` arrives for that id). Prove the choice with
   a Gate 0 test that feeds two batches.
b. **Timestamp.** `NetworkEvent.timestamp: f64` — establish whether it is
   epoch-based or monotonic, and whether `wall_time` (on
   `RequestWillBeSent`) is the epoch one. BiDi wants integer ms since
   epoch; use `wall_time` where present, else convert `timestamp` if it
   is epoch-based, else document the gap. Never emit a monotonic clock
   as an epoch timestamp.
c. **`navigation`.** `TargetEvent::NetworkEvents` carries no navigation
   id. `null` is tolerated by Puppeteer — use `null` unless the dispatch
   can cheaply find the current navigation id for the document request
   (check what `browsingContext.navigationCreated` / the actor's
   navigation tracking already holds; do NOT add engine tracking for
   this alone).
d. **`protocol` + `fromCache`.** The engine records neither the HTTP
   version nor a cache-hit flag on the response. Check the loader/fetch
   path: if the version is knowable, use it (`"http/1.1"` only if the
   client really speaks it); otherwise `"http/1.1"` as a documented
   approximation ONLY if the transport is in fact HTTP/1.1-only, else
   omit nothing and pick the honest value the code supports.
   `fromCache`: `false` unless the fetch path proves a memory-cache hit
   (the CDP side already answers `fromDiskCache: false` always).
e. **Request bodies.** Check whether the loader/engine stores request
   bodies anywhere. If yes, `getData`/`request` returns them and
   `bodySize` is their length. If no, `bodySize` is `0` for every request
   (so Puppeteer never asks) and `getData`/`request` errors with the
   §1 message. Do NOT report a nonzero `bodySize` for a body you cannot
   return.
f. **`initiatorType` / `cookies` / `isBlocked`.** Engine tracks none of
   them: `initiatorType: null`, `cookies: []`, `isBlocked: false`.
   Document all three as honest approximations in eval §5, not as spec
   claims.
g. **`timings`.** Veyra measures no per-phase timings. Emit
   `{timeOrigin: <request wall time in ms>}` and no other phases.
   Do not fabricate dns/connect/tls numbers.
h. **Failed requests with no response.** A refused host produces
   `LoadingFailed` (CDP) — map it to `network.fetchError` with
   `errorText` from the engine's `error_text`. A 404/5xx is NOT a
   fetch error (M39: it loads as a document) — it gets
   `responseStarted` + `responseCompleted` with the real status.
i. **No `isBlocked` / interception.** `network.addIntercept`,
   `network.continueRequest`, `continueWithAuth`, `authRequired` are OUT
   of scope — BiDi interception is a separate milestone. `fetchError`
   for an auth challenge is not attempted.

## 6. Gates (builder writes them)

- **Gate 0 (Rust, new `crates/veyra-engine-api/tests/network_bidi.rs`
  or inside `crates/veyra-bidi` lib tests — builder picks the crate that
  can see both the event conversion and the store):** event JSON shapes
  field-for-field (beforeRequestSent: context/navigation/redirectCount/
  request.{request,url,method,headers array,cookies,destination,
  initiatorType}/timestamp integer; responseStarted/Completed: response
  object with url/protocol/status/statusText/fromCache/headers array/
  mimeType/bytesReceived); redirectCount 0 → 1 → 2 across a chain
  (incl. the two-batch case if §5a chose stateful counters);
  `LoadingFailed` → fetchError with the engine's error text; 404 →
  responseCompleted with status 404 (not fetchError); `getData`
  response round-trip (string body + binary body → base64) and unknown
  id → the exact §1 message; `getData` with a bad dataType →
  `invalid argument`.
- **Gate 1 (NEW `puppeteer-network-bidi.mjs`, in
  `crates/veyra-bidi/tests/client/` — the headline gate):** `page.on(
  'request')` fires for the document + each subresource (method + url
  asserted); `page.on('response')` fires with status + headers;
  `response.text()` returns the fixture body (the `network.getData`
  path); `page.on('requestfailed')` fires for a refused host;
  a redirect fixture (`/redir` → `/final`) yields `redirectCount` 0
  then 1 and `request.redirect()` chains; `page.goto(url, {waitUntil:
  'networkidle'})` resolves. **How Puppeteer BiDi computes networkidle
  is the builder's to verify from the driver source — if it does not
  resolve on Veyra's burst ordering, that is a finding to record in
  eval §5, not a gate to weaken.**
- **Gate 2 (NEW raw-BiDi script, same client dir):** subscribe `network`,
  navigate, assert the four event types arrive with the §2 shapes and
  `timestamp` integers; `network.getData` round-trip + unknown-id error
  message verbatim.
- **Gate 3 (CDP parity — no new script):** the existing
  `playwright-network.mjs` + `cdp-network.mjs` must stay green
  unmodified. The engine events are shared — the BiDi conversion must
  not change CDP output. Watch `playwright-intercept.mjs` /
  `cdp-intercept.mjs` too (the interception path shares the log).
- **Regressions:** all 60 scripts (20 Gate 1 + 30 Gate 2 + BiDi 7 +
  the 3 extras) green unmodified.

## 7. Battery baselines (post-M58)

default **1062**, real-text **1082**, no-default **1062**, stub **45**,
paint **38**, bidi **42**, devtools **106**, true-no-default **70/47**.
New Gate 0 tests raise the first three counts by exactly N. M11 hashes
must not move. Fuzz 2000/2000. Logs to `~/workspace/m59-logs/`; eval doc
`docs/NETWORK_BIDI_EVALUATION.md` §§1–6 by the builder, §7 by the parent.
**Copy the fixed battery driver from `~/workspace/m58-logs-v/run-battery.sh`
and update its hardcoded `L=` to `~/workspace/m59-logs-v` FIRST** (the
M58 lesson — the parent forgot this once and overwrote M57's raw logs).
Same for `run-regressions.sh`.

## 8. Out of scope

BiDi interception (`addIntercept` / `continueRequest` /
`continueWithAuth` / `authRequired`); `network.setCacheDisabled`
(no such BiDi command — CDP M50 already covers it); WebSocket events
(no WebSocket in the engine); `network.beforeRequestSent` `isBlocked`
flows; any CDP output change; any layout/geometry change.
