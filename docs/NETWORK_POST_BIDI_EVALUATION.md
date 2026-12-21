# M65 Evaluation — POST request bodies + `network.getData {dataType: "request"}`

## 1. What was built

JS `fetch()` accepts POST with a string body, the engine carries the
method + body through the client, loader, hook and network log, and
BiDi `network.getData {dataType: "request"}` returns the captured
request body. Headline (honest): **`request.fetchPostData()` returns
the posted string over BiDi** — the real Puppeteer gate. The
synchronous `request.postData()` does NOT work over pure BiDi in
Puppeteer-core 25.16.0 (it throws `UnsupportedOperation` before
reading anything); that is Puppeteer's own design, not a Veyra gap,
and is pinned in Gate 1, never claimed green.

Out of scope (per plan §6): form submission; non-string bodies
(`FormData` / `Blob` / `ArrayBuffer` / `URLSearchParams` — honest
`TypeError`, never `"[object Object]"`); other methods (PUT/PATCH/
DELETE — `TypeError`); redirect-after-POST method conversion (the
client resends the same method + body on redirect hops; the record
keeps the original method); CDP `Network.getRequestPostData`; JS
`fetch()` interception at either phase (M50); `urlPatterns` for
`addIntercept` (M60); Digest auth (M64 Tier 2).

## 2. Design

### 2.1 POST through the client (`veyra-net`)

- `FetchRequest` (`crates/veyra-net/src/client.rs:260`) gains
  `method: String` (default `"GET"`) + `body: Option<Vec<u8>>`
  (default `None`). Dedup keys on the whole struct, so a POST and a
  GET to the same URL are fetched separately.
- Trait gains `fetch_raw_with_method(context, url, method, headers,
  body)` (client.rs:385) with a default impl: GET-without-body
  delegates to `fetch_raw_with_headers`, anything else is an honest
  `Err(NetError::Io("method ... not supported by this client"))` —
  test doubles keep working without changes. The trait default
  `fetch_many` (client.rs:312) routes non-GET / with-body entries
  through it.
- `fetch_with_cache` + `fetch_async` (client.rs:781) gain
  `method: &str, body: Option<&[u8]>` params. `fetch_async`
  overrides `use_cache = use_cache && is_get` — a POST never reads,
  writes, or revalidates the cache (§3.4 of the plan). The body cap
  is enforced at entry (`BodyTooLarge { limit: max_body_bytes }`,
  client.rs:806 — the existing 10 MB response-body cap, reused for
  requests). The hyper request is built with the real method +
  `Full::new(Bytes::copy_from_slice(body))`; redirect hops resend
  the SAME method + body (no 303→GET conversion — §3.12 follow-up,
  the record stays truthful); the 304 branch is guarded with
  `is_get` (GET behaviour unchanged, including no-cache GETs).
- `HyperClient` impls pass `"GET", None`; the `fetch_raw_with_method`
  override (client.rs:1055) calls `fetch_with_cache(..., true, true,
  headers, method, body)`; `fetch_many` tasks clone method + body
  per request.

### 2.2 Loader (`veyra-resource`)

- `ResourceRequest` (`crates/veyra-resource/src/loader.rs:79`) gains
  `method: String` + `body: Option<Vec<u8>>`; all 8 literal sites
  updated to `method: "GET".to_string(), body: None` (subresources
  are GETs today). `fetch_api` (loader.rs:387) gains
  `method: &str, body: Option<&[u8]>` → `client.fetch_raw_with_method(...)`;
  `fetch_many_with_hook` phase 1 (loader.rs:521) forwards
  `req.method` / `req.body` into the `FetchRequest`.

### 2.3 JS binding (`veyra-js`)

- `FetchHook` (`crates/veyra-js/src/runtime.rs:182`) is now
  `Rc<dyn Fn(&str, &str, &[(String, String)], Option<&[u8]>) ->
  Result<FetchResult, String>>` — the 4th parameter is the body.
- `fetch_binding` (`crates/veyra-js/src/bindings.rs:3591`) reads
  `init.body`: undefined/null → `None`; string → bytes via
  `to_string` + lossy UTF-8; non-string → `TypeError: "fetch() only
  supports a string body"`. Method check is now GET/POST only
  (`TypeError: "fetch() only supports GET and POST"`). A string body
  with no caller-set content-type gets the fetch-spec default
  `text/plain;charset=UTF-8` appended (case-insensitive check); a
  caller-set content-type wins, with no duplicate. The hook is called
  with `body.as_deref()`.

### 2.4 Engine hook + record (`veyra-engine-api`)

- The fetch-hook closure (`crates/veyra-engine-api/src/lib.rs:1124`)
  now takes `(url, method, headers, body)` and calls
  `loader.fetch_api(&fetch_context_id, url, headers, method, body)`;
  both `NetworkFetchRecord` pushes record
  `method: method.to_string()` + `request_body: body.map(|b| b.to_vec())`.
  Module-hook records set `method: "GET"`, `request_body: None`.
- `NetworkRecord` + `NetworkFetchRecord`
  (`crates/veyra-engine-api/src/network.rs:417`, `:447`) gain
  `method: String` + `request_body: Option<Vec<u8>>`, threaded
  through `emit_chain` (network.rs:709) → `emit_started`
  (network.rs:562) and `record_fetch` (network.rs:1308) /
  `record_document_*`; documents and subresources pass `"GET", 0` /
  `"GET", None`; only JS-fetch POSTs carry `Some(body)`. Hop RWS in
  `emit_rest` keeps `method: "GET"`, `request_body_len: 0` (plan
  §3.12). The `NetworkEvent::RequestWillBeSent` variant gains
  `request_body_len: usize` (CDP `to_json` ignores it — the CDP
  request object has no body-size field; BiDi reports it as
  `request.bodySize`).
- `NetworkLog::get_request_body` (network.rs:530): unknown id →
  `UnknownRequest`; known → `request_body.unwrap_or_default()` +
  base64 flag — a GET yields empty bytes, never an error.
  `Engine::get_request_body` + `get_request_body_for`
  (lib.rs:2813, `:2820`) mirror `get_response_body` /
  `get_response_body_for`; unknown tab/id → `"unknown request id"`;
  base64 handled the same way via `encode_base64`.

### 2.5 Actor (`veyra-devtools`)

- `EngineCommand::GetRequestBody { target_id, request_id, reply }`
  (actor.rs:486), `EngineActor::get_request_body` (actor.rs:1135),
  and the handler arm (actor.rs:1937) — all mirror the
  `GetResponseBody` trio. The CDP server gains no new command:
  `Network.getRequestPostData` is a follow-up (§6).

### 2.6 BiDi (`veyra-bidi`)

- `network_get_data` (dispatch.rs:3546): the request arm mirrors
  the response arm — same routing (via `network_targets`), same
  shaping (`{"bytes": {"type": "string"|"base64", "value":...}}`),
  same error contract (unknown id / closed tab → `no such request`
  + verbatim `No resource with given identifier found`). Only the
  accessor differs (`actor.get_request_body` vs
  `actor.get_response_body`).
- Per-session method table: `Session.request_methods:
  HashMap<String, (String, usize)>` (session.rs:101) — request id →
  (method, request-body length). Populated from every RWS conversion
  (dispatch.rs:3291), whether the event is held or emitted. The
  `ResponseReceived` / `LoadingFinished` / `LoadingFailed`
  conversions read it back (dispatch.rs:3444, `:3503`, via
  `request_method_and_size`, dispatch.rs:3190) instead of
  hardcoding `"GET"` / 0 — **this closes the M59 finding**. Entries
  are dropped on completion (`responseCompleted` / `fetchError`);
  the table is bounded by in-flight requests. A session that never
  saw the RWS (connected mid-navigation) reads the `("GET", 0)`
  fallback — honestly empty, never guessed.
- `bidi_request` (dispatch.rs:3063) gains a `body_size: usize`
  parameter (`"bodySize": body_size` — real, 0 for GETs);
  `bidi_before_request_sent` (dispatch.rs:3154) gains the same.
  The three pause arms pass the table's body size (the pause query
  carries no body): FetchPaused defensive build reads the table
  (0 fallback); ResponsePaused / AuthPaused read it too — the
  method there was already real from the pause (M59's hardcode
  never applied to the pause arms).
- No new BiDi method: the count stays **36**.

### 2.7 Fixtures

- TestServer (`crates/veyra-engine-api/tests/server.rs`): new
  `/echo-post` route (POST → 200 + JSON echo of
  `{method, body, contentType}`; GET → the same echo) and
  `/page-post.html` (a page whose async IIFE POSTs
  `'hello=world'` to `/echo-post` and writes the echo into `#t`).
- The gate servers (Gate 1 + Gate 2) have their own `/echo` with
  the same shape plus a `/drop` route (Gate 2: destroys the socket
  so the client sees a network failure).

## 3. Spec conformance (W3C WD 2026-06-22, re-read by the builder)

- `network.getData` is §7.5.5.8; return type `{bytes: BytesValue}`
  for BOTH dataTypes. Remote-end steps: unknown collected data →
  `no such network data` (step 8), bytes null → `unavailable
  network data` (step 12). Veyra keeps its M59 mapping (unknown id
  → `no such request` + verbatim message) per plan §3.7 — the same
  error Puppeteer maps in `getRequestContent` /
  `getResponseContent`, so the mapping is load-bearing for the
  driver, not a spec-literal choice.
- No spec change was needed for the method threading: the RWS
  already carries `method` + `bodySize` in the BiDi shape; Veyra
  now fills them with real values instead of `"GET"` / 0.

## 4. Puppeteer conformance (25.16.0, source-read)

- `HTTPRequest.postData()` (sync, `bidi/HTTPRequest.js:88–93`)
  throws `UnsupportedOperation` when NOT CDP-supported; it reads
  `event.request['goog:postData']` (`core/Request.js:214–216`, a
  Chrome extension Veyra does NOT emit). Pinned in Gate 1, never
  claimed.
- `HTTPRequest.fetchPostData()` (async, `:100–102`) →
  `core/Request.getRequestContent()` (`:246–259`): guarded by
  `hasPostData` (`bodySize > 0`, `:218–220`); sends
  `network.getData {dataType: 'request', request: id}` and decodes
  the returned bytes with `TextDecoder`. **This is the real
  Puppeteer gate** — and `bodySize` must be real or it silently
  returns `undefined` (M65 supplies the real size).
- `HTTPRequest.method()` (`:86`) / `core/Request.get method()`
  (`:182–184`) read `event.request.method`.
- `getRequestContent` does NOT swallow the no-such-request error
  (unlike `getResponseContent`, `:261–284`, which catches the
  verbatim message) — so Gate 1 calls `fetchPostData()` AFTER the
  page settles, not from the `request` event handler: the engine
  records the request body when the fetch completes, and calling
  it earlier would race the record and throw. Recorded in the
  Gate 1 script header.

## 5. Deviations

(a) **Fixture route named `/echo-post`, not `/echo`, in the shared
TestServer.** `/echo` already exists there (M42 cookie echo, used by
`contexts.rs` and `puppeteer-contexts-bidi.mjs`) and its behaviour
must not change. The gate servers use `/echo` as planned.

(b) **Gate 1 drives the POST from the fixture page's own script,
not from `page.evaluate(fetch)`.** The plan's §5 step (2) says
"POST via `page.evaluate(fetch)`". The page navigated to runs the
same fetches on load and the observable assertions are identical
(`request.method()`, `hasPostData()`, `fetchPostData()` from the
`page.on('request')` handler, `response.text()`, server-side
receipt). No coverage lost; the script header records the shape.

(c) **The plan's §5 Gate 2 Phase A asked for a binary-ish body
asserting base64 on the wire.** No wire path can produce a
non-UTF-8 request body today: the JS binding lossy-converts every
string body to UTF-8 (`to_std_string_lossy().into_bytes()`), so
every body that reaches the log is valid UTF-8 and the `base64`
branch is unreachable over BiDi. The base64 half is instead proven
at the log level (Gate 0, `get_request_body_round_trip_string_and_binary`
in `tests/network_bidi.rs`): a directly-constructed fetch record
with non-UTF-8 request bytes returns `(bytes, true)`, the same
shape as the M59 response-body test. A non-string body that could
carry arbitrary bytes (`ArrayBuffer` / `Blob`) is a §6 follow-up.

(d) **§4.8 contract updates (M59 promotion, precedent M57/M61/M64).**
Two places asserted that `dataType: "request"` always errors —
both updated minimally, same behaviour now asserted as success:
- Gate 0 lib test `network_get_data_rejects_bad_params_and_unknown_ids`
  (dispatch.rs:5012): the comment is corrected — the request arm
  now routes to the engine; the error still fires in that test,
  but because the synthetic chain targets tab 7, which does not
  exist in the test engine (`unknown request id`), not because
  request bodies are never stored. Assertions unchanged.
- Gate 2 script `raw-network-bidi.mjs` (M59): the
  `getdata-request-type-is-error` / `...-message` assertions are
  replaced by `getdata-request-type-success` / `-string` /
  `-empty` (document GET → `{type: "string", value: ""}`).
  Minimal diff, same lines.

(e) **Three test-helper RWS literals missed the new
`request_body_len` field** (`synthetic_chain` ×2,
`synthetic_rws` ×1 in `dispatch.rs` tests). The earlier work ran
`cargo check` only, which never compiles test code, so the gap
was invisible until `cargo test -p veyra-bidi` was run. All three
are GETs: `request_body_len: 0`. No production code involved.

(f) **EchoServer header parsing lowercased values (test bug,
fixed in the test).** The first version of the veyra-net
`EchoServer` lowercased the whole header line before extracting
the value, so `text/plain;charset=UTF-8` arrived as `utf-8` and
the test failed once. The server now matches the header NAME
case-insensitively but takes the VALUE from the original line.
Implementation correct throughout — the failure was the test's
own normalisation.

(g) **Gate 2 first run failed on the evaluate reply shape (test
bug, fixed in the test).** The script read
`evalT.result.value`; the `script.evaluate` success reply is
`{result: {result: <RemoteValue>, realm: ...}}` (spec shape —
the locate-nodes gate unwraps it the same way), so the value
lives at `evalT.result.result.value`. Implementation correct;
the fix is two lines in the script.

(h) **The M59 Gate 0 test's request-branch error now fires via
unknown-tab routing** — see (d): the assertion still passes, but
its reason changed (tab 7 absent from the test engine). The
positive request-arm proof lives in Gates 1 + 2, not in the lib
test. Stated, not hidden.

(i) **Regression total is 74 scripts, not 72.** The plan's §5
says "full 72-script suite" — written before counting M65's two
new scripts (67 runner + 7 raw). The suite ran is 74.

(j) **No `goog:postData` emitted.** Puppeteer's sync `postData()`
reads that Chrome extension field; Veyra does not emit it (plan
§3.10). The async `fetchPostData()` path is the supported one.

## 6. Gates and numbers

Builds: `cargo build --offline` (debug, 60 s) + `--release`
(3 m 51 s), both exit 0, before any gate (M59 lesson — the binary
is part of the gate precondition).

Step 0 probe (`~/workspace/m65-logs/step0-probe.mjs`,
`step0-probe.log`, exit 0 — gap pinned exactly as planned): JS
`fetch POST` → `TypeError: fetch() only supports GET in M8`;
`network.getData {dataType: "request"}` → `Protocol error
(network.getData): no such request No resource with given
identifier found`; POST with JSON content-type header → same
TypeError.

### 6.1 Gate 0 detail

| Crate | Result | New tests |
|---|---|---|
| `veyra-net` lib | 28/28 | 3: `fetch_raw_with_method_posts_body_and_never_caches`, `fetch_many_posts_via_fetch_request`, `oversize_body_is_refused_before_network` |
| `veyra-resource` lib | 57/57 | 1: `fetch_api_forwards_post_method_and_body` (+ `methods_seen` on `CannedClient` + `fetch_raw_with_method` override) |
| `veyra-js` lib | 97/97 | 2 net (1 rewritten + 2 added): `fetch_other_methods_reject_and_hook_error_rejects` (was `fetch_non_get_rejects_and_hook_error_rejects` — POST now accepted), `fetch_post_sends_string_body_with_default_content_type`, `fetch_post_non_string_body_rejects` |
| `veyra-bidi` lib | 57/57 | 3: `rws_table_carries_post_method_and_body_size_to_response_events`, `fetch_error_carries_post_method_and_drops_table_entry`, `blocked_response_started_carries_body_size_from_rws_table` (+ §4.8 contract update, deviation (d)) |
| `veyra-engine-api` tests `network.rs` | 1 new, pass | `network_log_records_fetch_post_method_and_body` (POST via the real engine: echo JSON, `get_request_body` exact bytes, document GET → empty, unknown id → error) |
| `veyra-engine-api` tests `network_bidi.rs` | 1 new, pass | `get_request_body_round_trip_string_and_binary` (string → `string`, non-UTF-8 → `base64`, GET → empty — deviation (c)) |

Engine intercept lib tests: unchanged count (12/12, inside the
battery default total — no intercept test was added or changed).

### 6.2 Gate 1 — `puppeteer-network-post-bidi.mjs`

**ALL STEPS OK, 18 assertions** (`~/workspace/m65-logs/gate1.log`,
19 ` OK` lines = 18 + summary). Step 1 control GET
(method/`hasPostData`/undefined + sync `postData()` throws, pinned);
step 2 POST — `fetchPostData() === "hello=world"` (the REAL gate),
`response.text()` = echo, server saw POST + default content-type;
step 3 explicit `application/json` kept; step 4 non-string body →
`TypeError`; step 5 PUT → `TypeError`; `/echo` hit exactly 3×.

### 6.3 Gate 2 — `raw-network-post-bidi.mjs` (PRIMARY)

**ALL STEPS OK, 51 assertions** (`~/workspace/m65-logs/gate2.log`,
52 ` OK` lines = 51 + summary). Phase A: exactly one POST
`beforeRequestSent` (`method: "POST"`, `bodySize: 11`), one
`responseStarted` + one `responseCompleted` for the same id, both
carrying POST/11 (the M59 close, on the wire); `getData request`
→ `{type: "string", value: "hello=world"}`; `getData response` →
the echo JSON (method/body/content-type all exact); the page saw
the same echo in-band. Phase B: GET fetch + document GET →
`getData request` empty bytes (`""`), never an error. Phase C:
unknown id (both dataTypes) → `no such request` verbatim; bad
dataType → `invalid argument`; missing request → `invalid
argument`. Phase D: POST to `/drop` → one `fetchError` with
`method: "POST"`, `bodySize: 11`, same request id as its
`beforeRequestSent`; `/drop` hit once.

### 6.4 Gate 3 — no regression

**16/16 green** (logs `~/workspace/m65-logs/gate3-*.log`): CDP 4
(`playwright-intercept`, `cdp-intercept`, `playwright-network`,
`cdp-network`) + M59–M64 BiDi 12, all unmodified except the §4.8
contract update in `raw-network-bidi.mjs` (deviation (d)) — which
failed first with the old rejection assertions and passed after
the promotion, proving the update was load-bearing, not cosmetic.

### 6.5 Regression — 73/74

Runner: **66/67** (`~/workspace/m65-logs/run-regressions.sh`;
sole failure `playwright-wikipedia.mjs`). Raw scripts: **7/7**
(M59–M65). Total **73/74**. The wikipedia failure is the known
environmental flake, proven with the release 30 s copy
(`~/workspace/m65-logs/reg-wikipedia-30s-release.log`):
`{"ok":true,"ms":5599,"title":"Internet - Wikipedia","bodyChars":145621,...}`;
the diff showed ONLY the four `10_000`→`30_000` changes; the copy
was deleted afterwards. The frozen script was not touched.

### 6.6 Battery / M11 / fuzz / true-no-default

Driver `~/workspace/m65-logs/run-battery.sh` (copied from M64,
`L=` updated FIRST to `~/workspace/m65-logs`). **Incident:** the
first run was killed by a runtime restart 47 s in (mid-default;
progress file showed only `START default`, no suite had finished,
no live cargo survived) — the driver was re-run whole from scratch;
the re-run took 19 m 13 s wall, driver exit 0.

| Suite | M65 | M64 | Δ |
|---|---|---|---|
| default | **1132/0** | 1121/0 | +11 |
| real-text | **1152/0** | 1141/0 | +11 |
| no-default | **1132/0** | 1121/0 | +11 |
| stub (`veyra-js` no-default) | 45/0 | 45/0 | 0 |
| paint | 38/0 | 38/0 | 0 |
| bidi | **78/0** | 75/0 | +3 |
| devtools | 106/0 | 106/0 | 0 |
| true-no-default | 70/47 (exit 101, expected) | 70/47 | 0 |
| fuzz 2000/2000 seed 42 | 0 panics, slowest 13,575 µs | 0 panics | — |
| M11 style hash | `ok` | ✓ | — |
| M11 geometry hash | `ok` | ✓ | — |

The +11 is exactly the 11 new Gate 0 tests (9 lib + 2 engine
integration); no other movement anywhere. True-no-default failure
set: normalized diff against the M64 list is **IDENTICAL 47/47**
(`~/workspace/m65-logs/true-nodefault-failures.txt`).

## 7. Parent verification (Itzli, 2026-11-11 ~04:10 WIB)

Every number below is parent-measured, from the parent's own runs in
`~/workspace/m65-logs-v/` (drivers copied from M64, `L=` updated to
`~/workspace/m65-logs-v` FIRST). The builder's numbers are reproduced
exactly everywhere except the regression total, where the parent's run
is one script better.

### 7.1 Implementation reads — all match the eval

- Client (`veyra-net/src/client.rs`): `fetch_raw_with_method` (:385,
  trait default delegates GET-without-body to `fetch_raw_with_headers`,
  else honest `Io("method ... not supported by this client")`);
  `fetch_async` (:781) overrides `use_cache = use_cache && is_get`
  (POST never reads/writes/revalidates the cache), enforces the 10 MB
  cap at entry (`BodyTooLarge`, :806), builds the hyper request with
  the real method + `Full::new(Bytes::copy_from_slice(body))` (:847–851).
  Redirect hops resend the SAME method + body — see finding (4).
- Loader (`veyra-resource/src/loader.rs`): `ResourceRequest` gains
  `method` + `body` (:85–86); `fetch_api` (:387) forwards them.
- JS (`veyra-js/src/bindings.rs`): `fetch() only supports a string
  body` (:3637), `only supports GET and POST` (:3643), default
  content-type `text/plain;charset=UTF-8` (:3654); `FetchHook` 4th
  param (runtime.rs:182).
- Network log (`veyra-engine-api/src/network.rs`): `method` +
  `request_body` on both record types (:425, :454); `get_request_body`
  (:530) returns `unwrap_or_default()` for GETs (empty bytes, never an
  error) and the base64 flag by UTF-8 validity, mirroring
  `get_response_body`; `emit_started` takes method + body length.
- Actor: `GetRequestBody` command (actor.rs:486), accessor (:1135),
  handler (:1937); engine `get_request_body` / `get_request_body_for`
  (lib.rs:2813, :2820).
- BiDi: `network_get_data` request arm (dispatch.rs:3569) shares
  routing/shaping/error contract with the response arm, only the
  accessor differs; per-session `request_methods` table
  (session.rs:101), populated from every RWS conversion (:3291),
  read by the response/error conversions via `request_method_and_size`
  (:3190, fallback `("GET", 0)` when the session never saw the RWS),
  dropped on completion (:3444, :3503).

### 7.2 Parent-run numbers — match the builder exactly, except regression

Builds debug + release exit 0. Gate 0: net **28/28**, resource **57/57**,
js **97/97**, bidi **57/57**, engine intercept **12/12** (`--test
intercept`), plus the two new integration tests
(`network_log_records_fetch_post_method_and_body`,
`get_request_body_round_trip_string_and_binary`) — both pass. Gate 1
**ALL STEPS OK, 18 assertions** (19 ` OK` lines). Gate 2 **ALL STEPS
OK, 51 assertions** (52 ` OK` lines). Gate 3: CDP 4/4 `{"ok":true}` +
M59–M64 BiDi 12/12 ALL STEPS OK. Regression: **67/67 runner + 7/7 raw
= 74/74** — the parent's run is one script BETTER than the builder's
73/74: `playwright-wikipedia.mjs` PASSED in the parent's run, so no
environmental proof was needed this time. Battery driver 444 s, ALL
DONE: default **1132/0**, real-text **1152/0**, no-default **1132/0**,
stub **45/0**, paint **38/0**, bidi **78/0**, devtools **106/0**; M11
style + geometry both `ok`; fuzz **2000/2000, 0 panics** (slowest
13,594 µs vs the builder's 13,575 µs — VM load, no conclusion);
true-no-default **70/47**, failure set normalized-diff **IDENTICAL
47/47** to the M64 list (`~/workspace/m65-logs-v/true-nodefault-failures.txt`).
Every total is exactly +11 over M64 (3 net + 1 resource + 2 js + 3 bidi
+ 2 engine integration) — no other movement. No flakes in the parent's
run: no m12 flake in the default suite, wikipedia passed.

### 7.3 Deviations (a)–(j) — all accepted

(a) `/echo-post` in the shared TestServer — correct: `/echo` already
exists there (M42 cookie echo) and must not change. (b) Gate 1 drives
the POST from the fixture page's own script, not `page.evaluate(fetch)`
— parent verified in the script: the `fetch()` calls live in the
served page (:49–61), `page.evaluate` only reads `#t`; the observable
assertions are identical. (c) Base64-on-the-wire unreachable — the
reasoning checks out (the binding lossy-converts every string body to
UTF-8), and the base64 half is proven at the log level by the Gate 0
round-trip test. (d) Contract updates are minimal — parent read both:
`raw-network-bidi.mjs` now asserts `getdata-request-type-success` /
`-string` / `-empty` (document GET → `""`), and the Gate 0 test's
comment is corrected while its assertions are unchanged. (e) The three
test-helper RWS literals missed `request_body_len` because `cargo
check` never compiles test code — honest note, no production code
involved. (f)/(g) Test bugs, implementation correct both times.
(h) The M59 Gate 0 test's request-branch error now fires via unknown-tab
routing — stated in the eval, and the positive request-arm proof lives
in Gates 1 + 2. (i) The suite is 74 scripts, not 72 — the plan was
written before the two new scripts existed. (j) No `goog:postData` —
correct per plan §3.10; the async `fetchPostData()` path is the
supported one.

### 7.4 Parent findings

(1) **Redirect hops resend the same method + body** (client.rs:847–851,
comment at :~840: "A redirect hop resends the SAME method + body — no
303→GET conversion"). The plan §3.12 named redirect-after-POST a
follow-up with the record keeping the original method; the builder's
choice keeps the record truthful on every hop (the retried request
really is a POST) and is documented in-code. Accepted as the Tier 1
behaviour. The spec-faithful conversion (301/302/303 → GET, 307/308
preserve method + body) stays a named follow-up — it needs a
redirect-fixture gate, not a silent change.

(2) **`fetchPostData()` timing caveat, driver-side.** The Gate 1 script
header records it and the parent verified it from the Puppeteer source
during the audit: `getRequestContent` (`bidi/core/Request.js:246–259`)
does NOT swallow the no-such-request error (unlike
`getResponseContent`, :261–284, which catches the verbatim message).
The engine records the request body when the fetch completes (the
sink drains in `after_js`), so calling `fetchPostData()` from the
`request` event handler races the record and throws. The gate calls it
after the page settles. Same shape as the M59 response-body timing:
a request body is retrievable via `getData` only after the fetch
completes.

(3) **The M59 method finding is closed on the wire.** Gate 2 Phase A
asserts `method: "POST"`, `bodySize: 11` on `responseStarted` +
`responseCompleted` for the POST id, and Phase D asserts the same on
the `fetchError` for the `/drop` POST. The pause arms read the table
too (FetchPaused defensive build, ResponsePaused, AuthPaused) — the
method there was already real from the pause; now the whole chain is
consistent and no conversion hardcodes `"GET"` anymore.

(4) **No gate covers a POST through the interception hook.** The JS
fetch path uses plain `fetch_many` (M50), so a JS-fetch POST bypasses
interception exactly like a JS-fetch GET — parity, per plan §3.11.
If a future milestone routes JS fetch through the hook, a POST
intercepted at the request phase must re-prove the method/body
override path (the engine honestly refuses non-GET/postData overrides
today).
