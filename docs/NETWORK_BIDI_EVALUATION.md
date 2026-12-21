# M59 — BiDi network events + `network.getData`: Evaluation

Milestone M59 (plan: `docs/M59_PLAN.md`), fourth and last step of the
M56–M59 chain El authorized on 2026-11-10 ("oke selesaikan semua").
Closes the gap the M39 code itself named
(`TargetEvent::NetworkEvents {..} => Vec::new()`, `dispatch.rs:2516`):
BiDi `network.beforeRequestSent` / `responseStarted` /
`responseCompleted` / `fetchError` + `network.getData`. Unlocks
Puppeteer's `page.on('request' | 'response' | 'requestfinished' |
'requestfailed')`, `response.text()` / `response.buffer()`, redirect
chains, and `waitUntil: 'networkidle0'` over BiDi.

## 1. What was built

### Engine side (`veyra-net`, `veyra-resource`, `veyra-engine-api`)

- **Real protocol version + cache state, threaded end-to-end.**
  `version: String` added to `HttpResponse` (`client.rs`, from the
  hyper `Response::version()` via `version_string()` =
  `format!("{version:?}").to_ascii_lowercase()` → `"http/1.1"` /
  `"http/2"`), to `RedirectHop`, to `CachedResponse` (`build_cached`
  gains a version param), to `LoadedResource`, to `ApiFetch`, and to
  `NetworkFetchRecord` (which also gains `from_cache: bool`).
  `HttpResponse.from_cache` already existed. No fabricated
  `"http/1.1"` for real responses — the value comes from the transport
  at the four `HttpResponse` construction sites
  (`client.rs:831/860/888`) and the hop push.
- **`NetworkEvent` gains what BiDi needs** (`network.rs`):
  `redirect_count: u32` on all four variants, `protocol: String` +
  `from_cache: bool` on `ResponseReceived` and `LoadingFinished`
  (constructed only inside `emit_rest`), the final `response_json`
  `Value` carried in `LoadingFinished` (BiDi's `responseCompleted`
  needs the response, and LF is the only event that says loading is
  done — this keeps the BiDi conversion a pure function instead of a
  stateful lookup), `url` on `LoadingFailed` (BiDi's `fetchError`
  carries the full `request` object), and a `request_id()` helper.
  `emit_rest` / `emit_chain` gain `protocol` / `from_cache` params;
  `emit_failed_rest` gains a `url` param; all record callers
  (`record_document_ok`, `record_document_response`, `record_loaded`,
  `record_response_chain`, `record_fetch`,
  `record_document_from_memory`) updated. `NetworkKind::destination()`
  (Document → `"document"`, Stylesheet → `"style"`, Script →
  `"script"`, Image → `"image"`, Fetch → `""`, as Chrome reports)
  and `to_json` patterns gain `..` — **no CDP output change** (CDP
  serializes the `response: Value` as-is; the new fields are not in
  it).
- **Redirect counting is computed once in the engine at emission,
  not by a stateful counter** (§5a): `emit_started` sets 0,
  `emit_rest` sets hop RR = `i`, hop RWS = `i+1`, final RR/LF =
  `hops.len()`, `emit_failed_rest` sets 0.

### BiDi side (`veyra-bidi`)

- **`TargetEvent::NetworkEvents` arm now converts**
  (`dispatch.rs`, `network_bidi_events`): one `BidiEvent` per engine
  event, each gated by its own `wants_event` call. Shapes per §2:
  `beforeRequestSent` carries `context`, `navigation` (see §5),
  `redirectCount`, `request` (`request`, `url`, `method`, `headers`
  `[]`, `cookies` `[]`, `destination`, `initiatorType`, `bodySize`
  0, `timings: {timeOrigin}`), `initiator: {type}`,
  integer-ms `timestamp`, `isBlocked: false`;
  `responseStarted` / `responseCompleted` carry the same `request`
  plus `response` (`url`, `protocol`, `status`, `statusText`,
  `fromCache`, `headers` as an ARRAY of `{name, value}` converted
  from the CDP response object's headers — duplicate names already
  collapsed last-wins by that object, the M39 limitation, unchanged
  — `mimeType`, `bytesReceived: encodedDataLength`);
  `fetchError` carries `request` + `errorText` (the engine text).
  Timestamps are integer ms since epoch via `epoch_ms_f64`
  (`(wall_time * 1000.0) as i64`).
- **`network.getData` command** (`dispatch.rs`, `network_get_data`):
  params `dataType` (`"response"` | `"request"`, else
  `invalid argument`), `request` (string id, else
  `invalid argument`). Routing via a `network_targets` index
  (`ServerState.network_targets: Mutex<HashMap<String, u64>>`,
  populated on EVERY event conversion — even when the session is
  unsubscribed, pinned by a lib test); the body lookup reuses the
  tab's `NetworkLog` store through the existing
  `EngineActor::get_response_body` (the same accessor CDP
  `getResponseBody` reads — no second store). `Ok((body, base64))`
  → `{bytes: {type: "base64" | "string", value: body}}`; unknown id
  / unknown tab / `dataType: "request"` → error code
  `no such request` (new `NO_SUCH_REQUEST` in `protocol.rs`) with
  the message exactly `No resource with given identifier found`
  (verbatim, no suffix — Puppeteer maps exactly that string);
  engine `Err("body not retained")` → reported as-is with code
  `unknown error`; actor dead → `engine_gone()`.

## 2. Design notes

- **One store, two readers.** The response body lives once, in the
  engine's per-tab `NetworkLog` (32 MiB cap, pre-existing M39).
  CDP `getResponseBody` and BiDi `getData` both read it through
  `Engine::get_response_body_for`, which base64-encodes only when
  the bytes are not valid UTF-8. BiDi adds only the routing index
  (request id → tab id), because `getData` has no context param.
- **Pure conversion, no per-session network state.** The
  `ServerState` holds no redirect counters and no response cache:
  the engine counts redirects at emission (one `TargetEvent` is
  converted once per session, so a stateful counter would
  double-count with two connections), and the final response rides
  inside `LoadingFinished`. The only new BiDi state is the routing
  index.
- **Document navigation id.** A document request's id IS its loader
  id, and `browsingContext.navigate` returns that id as
  `navigation`. The BiDi conversion reuses it for the document's
  `navigation` field (see §5) — no new engine tracking.
- **`network.addDataCollector` is NOT implemented** (tolerated, not
  faked): Puppeteer sends it at `Browser.create` for Request +
  Response dataTypes, but ignores the error ("Data collectors might
  be not implemented... ignore protocol errors" — `Browser.js`), so
  the `unknown method` reply is harmless.

## 3. Gates

- **Gate 0 — Rust, 10/10 green.**
  - Engine `crates/veyra-engine-api/tests/network_bidi.rs` (NEW, 6
    tests, `cargo test --offline -p veyra-engine-api --features
    network --test network_bidi`): `redirect_chain_counts_zero_one_two`
    (counts [0,0,1,1,1], hop 302 + final 200, protocol `"http/1.1"`,
    from_cache false, CDP `to_json` contains no `redirectCount` /
    `"protocol"` / `fromCache`); `direct_document_counts_zero`
    ([0,0,0], LF kind Document, body string);
    `not_found_is_response_completed_not_fetch_error` (404 → RR 404
    + LF, no LoadingFailed);
    `failed_navigation_is_fetch_error_with_engine_text`
    (127.0.0.1:1 → [RWS 0, LF 0], `net::ERR_CONNECTION_REFUSED`);
    `cache_hit_reports_from_cache_true` (document false both navs;
    CSS true on FIRST nav — preload-warmed, pinned with comment —
    and true on second; Fetch `/data.json` false + `"http/1.1"`);
    `get_response_body_round_trip_string_and_binary` (NetworkLog raw
    bytes + flag for string/binary synthetic; Engine-level
    `/page.html` img PNG → `(base64-string, true)` decodes to the
    `PNG_100_B64` fixture bytes).
  - BiDi lib tests in `crates/veyra-bidi/src/dispatch.rs` tests
    module (4 tests, `cargo test --offline -p veyra-bidi --lib
    network` → **4 passed, 0 failed**):
    `network_events_convert_field_for_field` (synthetic 1-hop chain
    → 5 BiDi events; asserts context `"7"`, navigation `"req-1"`
    for the document, redirectCount 0/1, request fields incl.
    `headers []`, `cookies []`, `destination "document"`,
    `initiatorType "other"`, `bodySize 0`, `timings.timeOrigin`
    i64 == 1794300000500, `initiator.type "other"`, integer
    `timestamp`, `isBlocked false`; responseStarted 302/200,
    `protocol "http/1.1"`, `fromCache false`, headers as ARRAY with
    `{name:"location",value:"/final"}`, `bytesReceived`;
    responseCompleted 200/11; routing index `req-1 → 7`);
    `network_fetch_error_converts` (LoadingFailed → `fetchError`,
    errorText `net::ERR_CONNECTION_REFUSED`, integer timestamp);
    `network_events_unsubscribed_is_empty_but_routes` (no
    subscription → no events, but routing index still populated);
    `network_get_data_rejects_bad_params_and_unknown_ids` (bad
    dataType → `invalid argument`; missing request →
    `invalid argument`; unknown id → error `no such request` +
    message exactly `No resource with given identifier found`;
    `dataType: "request"` for a known id → same error).
- **Gate 1 — NEW `crates/veyra-bidi/tests/client/puppeteer-network-bidi.mjs`,
  7 steps, 29 assertions, ALL STEPS OK, exit 0.** Fixture routes
  `/page` (HTML + stylesheet + script + 1×1 PNG), `/style.css` +
  `/app.js` (`Cache-Control: max-age=60`), `/img.png` (canonical 1×1
  transparent PNG), `/redir` (302 → `/final`), `/final`,
  `/not-found` (404). (1) goto `/page` → 4 requests, all GET,
  `hasPostData()` false, `canBeIntercepted()` false,
  `timing().timeOrigin` integer > 0, 4× `requestfinished`, 0×
  `requestfailed`; (2) 4× status 200, `response.text()` for the doc
  and the CSS via `getData`, `response.buffer()` PNG magic
  `89 50 4E 47` + exact length, `request.response()` round-trip;
  (3) redirect chain via `request.redirectChain()` + hop status 302
  + final URL (and `page.goto()` returns the 200 response — see
  §5); (4) refused host `http://127.0.0.1:1/` → goto rejects + 1×
  `requestfailed` with `failure().errorText` containing
  `net::ERR_CONNECTION_REFUSED`; (5) 404 loads, no new
  `requestfailed`, `requestfinished` fires; (6)
  `waitUntil: 'networkidle0'` resolves (elapsed ≥ 400 ms — proves
  the 500 ms idle wait, not instant); (7) second goto → CSS
  `response.fromCache() === true`, document `false`.
- **Gate 2 — NEW `crates/veyra-bidi/tests/client/raw-network-bidi.mjs`,
  ALL STEPS OK, exit 0** (~200 assertions). Raw WebSocket, no
  Puppeteer: subscribe `network`, navigate, assert the four event
  types + §2 shapes field-for-field (headers arrays, integer
  timestamps, `navigation` = loader id for the document and null
  for subresources, `initiatorType`, `bodySize` 0, `isBlocked`
  false); `getData` round-trip (document → `string`, PNG →
  `base64` with PNG magic + exact length); unknown id → error
  `no such request` + message verbatim; `dataType: "request"` →
  same error; bad dataType → `invalid argument`; redirect counts
  0→1 with one request id, hop 302 + final 200, exactly one
  `responseCompleted` (for the final — hops have none, §5);
  404 → one `responseCompleted` status 404, no `fetchError`;
  refused host → one `fetchError`, errorText
  `net::ERR_CONNECTION_REFUSED`, navigation = loader id.
- **Gate 3 — CDP parity, no new script: `playwright-network.mjs`
  + `cdp-network.mjs` green unmodified (`{"ok":true}` each); watch
  scripts `playwright-intercept.mjs` + `cdp-intercept.mjs` also
  green unmodified.**

## 4. Battery + regressions

- **Battery** (driver `~/workspace/m59-logs/run-battery.sh`, `L=`
  verified `~/workspace/m59-logs-v` by grep before the run; logs
  `~/workspace/m59-logs-v/battery-*.log`, progress
  `battery-progress.txt`): default **1072/0** (exit 0), real-text
  **1092/0** (exit 0), no-default **1072/0** (exit 0), stub **45/0**,
  true-no-default **70/47** (exit 101, expected — failure set
  diffed by test name against M56's and M58's: **identical 47/47**).
  Breakdowns measured from `battery-default.log`: paint **38**
  (lib 11 + display_list 17 + raster 10), bidi **46** (lib 25 +
  integration 21 — was 42, +4 new lib tests), devtools **106**
  (lib 5 + integration 101), engine `network_bidi.rs` **6**.
  Baselines post-M58 were default 1062, real-text 1082, no-default
  1062 — **each is exactly +10: the 6 new engine Gate 0 tests +
  the 4 new BiDi lib tests**, no other movement. M11 hashes:
  style `m11_style_hashes_unchanged` 1 passed, geometry
  `m11_geometry_hashes_unchanged` 1 passed — **hashes unmoved**.
  Fuzz: **2000/2000 iterations, 0 panics** (slowest 24,038 µs).
- **Regressions: 61/61 green, 0 failed** (`run-regressions.sh`,
  `~/workspace/m59-logs-v/regressions.log`,
  `REGRESSIONS: pass=61 fail=0 failed:`) — the 60 baseline scripts
  post-M58 plus the new `puppeteer-network-bidi.mjs` (Gate 1). The
  raw Gate 2 script is not matched by the regression glob and was
  run separately (§3).

## 5. Deviations from the plan (and why)

- **(a) `navigation` is NOT null for document requests — it is the
  loader id (plan §2 said `null` unless cheaply knowable; this IS
  cheaply knowable, and `null` breaks `page.goto()`).**
  Puppeteer's `Navigation` (`core/Navigation.js:80`) only adopts a
  request whose `navigation` is non-null; with `null` everywhere,
  `navigation.request` stayed undefined and `page.goto()` returned
  `null` (Gate 1 step 3 first failed exactly there:
  `redirRes.status()` on null). The fix is one helper,
  `navigation_for(kind, request_id)` (`dispatch.rs`): Document →
  the request id (which IS the loader id — the same id
  `browsingContext.navigate` returns and
  `browsingContext.navigationStarted` carries); every other kind →
  `null`, as in Chrome (subresources belong to a navigation but are
  not one — and if they carried the id, Puppeteer's Navigation
  would adopt the last subresource and `goto()` would return ITS
  response). After the fix, Gate 1 step 3 passes and `goto()`
  returns the final 200 response. The lib test assertion was
  updated accordingly (`navigation == "req-1"` for the synthetic
  document chain).
- **(b) §5f `initiatorType`: the plan said `null`, but the engine
  ALREADY computes it.** `NetworkKind::initiator_type()`
  (`network.rs:150`): `"parser"` for Stylesheet/Script/Image,
  `"other"` for Document/Fetch (CDP values, verified against the
  driver). BiDi reuses it for both the top-level
  `initiator: {type}` object (which Puppeteer's `Request.initiator`
  getter spreads) and `request.initiatorType`. The plan's `null`
  was written before the parent noticed `initiator_type()`.
- **(c) §5a redirect counting: engine-side at emission, not a
  stateful `ServerState` counter.** `emit_chain` emits a whole
  chain in one call, BUT `emit_started` + `emit_rest` is the split
  path (M50 interception): the actor drains after each engine call
  (`broadcast_network_events`, `actor.rs:2127`), so a chain's hops
  CAN span two `TargetEvent::NetworkEvents` batches. AND
  `target_event_to_bidi_events` runs once PER connected session
  (`drain_broadcast_events` in `server.rs` is per-connection, each
  with its own `broadcast::Receiver`), so a stateful counter in
  `ServerState` would double-count with two connections. The engine
  stamps `redirect_count` on every event; conversion is a pure
  function of the event.
- **(d) `LoadingFinished` carries the final response; `LoadingFailed`
  carries the `url`.** BiDi's `responseCompleted` needs the
  response and LF is the only event that says loading is done; the
  final `response_json` is built once in `emit_rest`, cloned for
  the final RR, moved into LF. `fetchError` carries the full
  `request` object, so the failure path needed the URL threaded
  in (`emit_failed_rest` gains a `url` param).
- **(e) The `network_targets` routing index is not a second body
  store.** `getData` has no context param, so the conversion
  records request id → tab id on every event (even unsubscribed);
  the body itself is read from the engine's `NetworkLog` through
  the existing `EngineActor::get_response_body`.
- **(f) Confined `"http/1.1"` approximations (the only fabricated
  values in the milestone, each documented in code):**
  (i) `record_document_from_memory` (M52 synthetic triplet) —
  version genuinely unknowable (the history store keeps HTML
  only), `from_cache: true`, protocol `"http/1.1"`;
  (ii) `HttpResponse::synthetic` (M50 fulfill) + the loader
  fulfill site + fuzz harness + test `CannedClient` →
  `"http/1.1"` by convention, commented (no transport produced
  them); (iii) `data:` image `LoadedResource` → `version: ""`
  (never emitted — `record_loaded` skips `data:` URLs);
  (iv) `NetworkFetchRecord` failure-path constructions →
  `version: ""`, `from_cache: false` (unused there — a failed
  fetch with a response emits its chain from `http_response`, not
  from these fields).
- **(g) Cache-hit version = the stored `CachedResponse.version`
  (replayed, real); a 304 serves the cached body so it uses the
  cached version, not the 304's.** (No version is stored in the
  cache entry before M59 — the entry now stores it.)
- **(h) CDP `fromDiskCache` stays `false` always** (that field
  means disk; Veyra's cache is memory-only); **BiDi `fromCache` =
  engine `from_cache`** (true on a fresh hit or a 304
  revalidation). No CDP output change (verified by Gate 3 + Gate 0
  `to_json` assertions).
- **(i) Preload warming makes first-load `from_cache: true` for
  cacheable subresources.** The M46 preload thread
  (`start_preload`, `lib.rs:3415` — "Results are dropped: the
  shared HTTP cache holds the bodies, and the loader re-reads them
  from cache") warms the cache before the main fetch, so the CSS
  is `from_cache: true` even on the FIRST navigation. Correct
  behaviour, pinned in Gate 0 with that explanation (the first
  Gate 0 run asserted `false` here and was corrected — the
  implementation was right, the test was wrong).
- **(j) A redirect hop has NO `responseCompleted`.** The engine
  emits `LoadingFinished` only for the final response of a chain
  (hop = RWS + RR only), so BiDi emits `responseStarted` 302 for
  the hop and a single `responseCompleted` 200 for the final.
  Puppeteer handles this (the hop's `requestfinished` never fires;
  the chain is read via `redirectChain()`), and Gate 2 asserts
  exactly one `responseCompleted` for a redirect.
- **(k) Two test bugs found and fixed during the gates (implementation
  was correct in both cases):** (1) Gate 0's `NetworkLog::get_response_body`
  returns RAW bytes `(Vec<u8>, bool)`, not `(String, bool)` — the
  base64 encoding lives in `Engine::get_response_body_for`
  (`lib.rs:2750`); the test was split into a NetworkLog-level
  raw-bytes half and an Engine-level base64 half. (2) Gate 1's
  `hasPostData` and `isBlocked` are not properties in Puppeteer
  25.16.0 — `hasPostData()` is a method and `isBlocked` is not
  public at all (`canBeIntercepted()` is); the redirect chain is
  read via `finalReq.redirectChain()`, not `firstReq.redirect()`
  (no such method). All three were test-side, verified against
  `bidi/HTTPRequest.js` / `bidi/core/Request.js`.
- **(l) The first Gate 1 run failed with zero `page.on('request')`
  events — a stale binary, not a code bug.** The builder had run
  `cargo build -p veyra-bidi -p veyra-engine-api` (libraries only);
  `target/debug/veyra` was from 09:51 UTC, the dispatch edit from
  10:48 UTC. A full `cargo build --offline` rebuilt the binary
  (11:01 UTC) and the events flowed. Lesson for the parent's
  workflow note: gate scripts run the binary, so the binary build
  is part of the gate precondition, not just the lib build.
- **(n) `version_string` broke the true-no-default build
  (E0433).** The helper takes `http::Version`, but `http` is an
  optional `veyra-net` dependency behind the `network` feature —
  and the helper sat at module top level, outside the
  `#[cfg(feature = "network")]` gates (which start at
  `client.rs:438`). Workspace-level `--no-default-features` never
  noticed (feature unification keeps `network` on), but the true
  no-default run (`-p veyra-engine-api --no-default-features`)
  failed to compile `veyra-net` in 1 s with `E0433: cannot find
  module or crate 'http'`. Fix: `#[cfg(feature = "network")]` on
  `version_string` (its sole caller, line 807, is already inside
  the gated region; the `version: String` fields and
  `HttpResponse::synthetic` use no `http` type). After the fix,
  true-no-default is **70/47, exit 101**, failure set identical
  to M56/M58 (47/47 by test name) — and Gates 1+2 were re-run
  against a rebuilt debug binary (both still ALL STEPS OK) since
  the fix touched a file the binary builds from. Lesson: any new
  use of an optional-dependency type in `veyra-net` must sit
  behind the `network` gate, and the true-no-default run is the
  only battery step that catches it.
- **(m) `network.addDataCollector`: tolerated, not implemented**
  (§2). Puppeteer ignores the error; no fake success.
- **Step 0 probe** (`~/workspace/m59-logs/step0-probe.log`):
  pre-M59 build, raw BiDi subscribe `network` + navigate + `getData`:
  **0 network events** (`{"networkEvents":0,"methods":[]}`),
  `network.getData` →
  `{"type":"error","error":"unknown method","message":"unknown method: network.getData"}`.
  Gap confirmed exactly as planned.

## 6. Follow-ups (not done, need a pick or a later milestone)

- BiDi interception (`addIntercept` / `continueRequest` /
  `continueWithAuth` / `authRequired`) — out of scope (§8); the
  `isBlocked: false` and `canBeIntercepted()` plumbing is already
  in place for it.
- `network.setCacheDisabled` (BiDi); WebSocket events.
- `network.getData` for `dataType: "request"` can never succeed
  today: no request bodies are stored anywhere (every engine
  request is a GET with no body; the JS `fetch()` hook is GET-only).
  A POST-body story needs body capture in `emit_started` first.
- `beforeRequestSent` `headers` are `[]` for every request today —
  the engine emits `headers: vec![]` for all request events. Real
  request headers (at least the ones the engine itself sends) would
  need threading from the HTTP client through `emit_started` /
  `emit_rest`.
- The `navigation` id for a document is its loader id; a
  `browsingContext.navigate` that reuses a loader id across a
  same-document navigation (pushState) emits no network events, so
  no confusion — but a future navigation-id source distinct from
  the loader id would need the conversion updated in one place
  (`navigation_for`).
- (Carried from M59's plan §8 / earlier chain:) the remaining
  follow-ups listed in the M58 eval §6 — `values`-maps audit,
  304 heuristic freshness, IDB cursor advance/delete/update +
  `onversionchange`, bfcache, the 47 ungated js-dependent
  true-no-default tests, `history.state` identity caching,
  `scrollRestoration` behaviour, the corrupt 1×1 PNG fixture in
  `cdp-preload.mjs:57`, select width = longest option, form
  submission, and the rest.

## 7. Parent verification (2026-11-10 ~18:50 WIB) — M59 HIJAU, rantai M56–M59 SELESAI

Builds: debug already current, release rebuilt by the parent
(`cargo build --offline --release`, 1m16s, exit 0 — this release
build is the first to include the §5n `cfg` fix; the builder's
release binary predated it). Code read by the parent:
`dispatch.rs` `network_bidi_events` / `navigation_for` /
`network_get_data` (2515–2830) — conversion is a pure function
of the event, routing index updated before the subscription
check, `navigation` = loader id for Document only;
`network.rs` `emit_rest` (558–660) — hop RR = `i`, next RWS =
`i + 1`, final RR/LF = `hops.len()`, first RWS = 0 from
`emit_started`; `epoch_now()` is `SystemTime` since
`UNIX_EPOCH`, so `epoch_ms_f64` is a real epoch-ms conversion;
`version_string` carries `#[cfg(feature = "network")]`
(`client.rs:117`) and its only caller sits inside the gated
region. Gate 0 re-run by the parent: engine `network_bidi`
**6/6**, BiDi lib `network` **4/4**. Gate 1 re-run:
`puppeteer-network-bidi.mjs` **ALL STEPS OK, 7 steps, 29
assertions** — the parent grep-confirmed the headlines in its
own log: `response.text()` for doc + CSS via `getData`,
`response.buffer()` PNG magic + exact length,
`redirectChain()` + hop 302, refused host →
`net::ERR_CONNECTION_REFUSED`, `networkidle0` resolves, CSS
`fromCache() === true` on second goto. Gate 2 re-run:
`raw-network-bidi.mjs` **ALL STEPS OK** (201 OK lines, ~200
assertions). Gate 3 re-run: `playwright-network`,
`cdp-network`, `playwright-intercept`, `cdp-intercept` all
green unmodified. Battery (parent's own run, driver copied
from `m58-logs-v/run-battery.sh` with `L=` updated to
`m59-logs-v` FIRST): **default 1072/0, real-text 1092/0,
no-default 1072/0, stub 45/0, true-no-default 70/47**
(exit 101, expected; failure set diffed by test name against
M56's: **identical 47/47**), paint 38 (lib 11 + display_list
17 + raster 10), bidi 46 (lib 25 + integration 21), devtools
106 (lib 5 + integration 101) — each count is exactly +10
over M58 (6 new engine Gate 0 tests + 4 new BiDi lib tests),
no other movement. M11 style ✓ / geometry ✓. Fuzz
**2000/2000, 0 panics** (slowest 18,462 µs). Every number
matches the builder's exactly.

**Regressions: 60/61 in the parent's run — one failure, and it
is NOT an M59 regression.** `playwright-wikipedia.mjs` failed
3× in a row on the debug binary (`page.goto: Timeout 10000ms
exceeded`, `load` on en.wikipedia.org/wiki/Internet). The
parent proved the cause is environmental, not the engine:
(1) the same script against the RELEASE binary resolves in
**8,206 ms** (`{"ok":true,"ms":8206}`); (2) a 30 s-timeout
copy against the DEBUG binary resolves in **13,153 ms** —
the engine works, the debug goto is just slower than the
10 s line today; (3) a plain `curl` to the same URL took
3.05 s with TTFB 2.74 s — the network leg to Wikipedia is
slow right now (release goto was 3.9 s at M47, 8.2 s today);
debug/release ratio 1.60× is the normal debug penalty.
The builder's run passed it (61/61) ~40 min earlier on the
same code — a threshold-marginal live-network gate flapping
on a slow-network day. The parent records it as 60/61 with
the numbers above, not as 61/61, and does NOT weaken the
gate. All other 60 scripts green, including the new Gate 1.

**Deviations (a)–(n): all accepted.** The parent verified
the load-bearing ones from the code, not just the eval text:
(a) `navigation` = loader id for Document — read in
`navigation_for` and proven by Gate 1 step 3 (`goto()`
returns the final 200); (b) `initiatorType` reuses the
engine's existing `NetworkKind::initiator_type()`; (c)
redirect counting at emission — read in `emit_rest` (the
split-path + per-connection double-count arguments hold);
(n) the `version_string` `cfg` fix — read in `client.rs`
and proven by the true-no-default run compiling. No parent
correction to the code was needed.

**Parent findings (new, not in §5):** (1) the wikipedia
gate above — recorded, not fixed, not hidden. (2)
`bidi_request` hardcodes method `"GET"` for the
`responseStarted` / `responseCompleted` / `fetchError`
events — the engine's `ResponseReceived` /
`LoadingFinished` / `LoadingFailed` variants carry no
method; honest while every Veyra request is a GET, but the
method must be threaded through those variants the day a
POST exists (named follow-up). (3) The builder's
`run-regressions.sh` / battery driver copies already had
`L=~/workspace/m59-logs-v` — the builder ran its battery
into the parent's verification dir; the parent preserved
those logs under `m59-logs/builder-battery/` before
overwriting them with its own run. (4) Lesson for
`AGENTS.md`: the builder's first Gate 1 failure was a
stale binary from building only the libraries (`cargo
build -p veyra-bidi -p veyra-engine-api`) — gate scripts
run the binary, so the binary build (not just the lib
build) is part of the gate precondition.

**Rantai M56–M59 SELESAI.** No fresh pick is outstanding
for this chain; the next milestone waits on El's call.

**Correction to an older doc found during wrap-up:**
`COMPATIBILITY.md`'s BiDi row said "Implemented (26
methods)" but never listed `browsingContext.traverseHistory`
(M57) — the true count was already 27 at M57, and is 28
with M59's `network.getData`. Fixed in the row (method
added to the list, count corrected to 28).
