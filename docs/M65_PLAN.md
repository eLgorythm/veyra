# M65 — POST request bodies + `network.getData {dataType: "request"}`

## §1. Goal

Make request bodies real, end to end, so `network.getData` can return them:

1. **POST exists.** JS `fetch()` accepts `method: "POST"` with a string body and
   actually sends it. Today POST does not exist at any layer of the stack.
2. **The body is captured.** The network log records the request method and the
   request body next to the response body, at the same capture points.
3. **`network.getData {dataType: "request"}` works.** It returns the captured
   body in the same `{"bytes": {"type": "string"|"base64", "value": ...}}`
   shape the response arm already returns (M59).
4. **Close the M59 method finding.** `bidi_request` stops hardcoding `"GET"`
   for response/error events; the real method is threaded through, and
   `bodySize` becomes the real request-body length.

Headline (honest, in advance): **Puppeteer's `request.fetchPostData()` returns
the posted string over BiDi** — that is the real Puppeteer gate. The
synchronous `request.postData()` does NOT work over pure BiDi in
Puppeteer-core 25.16.0 (it throws `UnsupportedOperation` before reading
anything — see §2.5); that is Puppeteer's own design, not a Veyra gap, and
must never be claimed green.

## §2. Audit (parent, 2026-11-11 ~02:45–03:15 WIB, direct reads)

### §2.1 POST does not exist at any layer

- **Client** (`crates/veyra-net/src/client.rs`): the `HttpClient` trait has NO
  POST at all — only GET variants (`fetch` :289, `fetch_no_cache` :290,
  `fetch_raw` :291, `fetch_many` :301, `fetch_with_headers` :329,
  `fetch_raw_with_headers` :337, `fetch_raw_with_headers_no_cache` :350).
  `fetch_async` (:734) hardcodes `.method("GET")` and
  `.body(Full::new(Bytes::new()))` (empty body) when building the hyper
  request. `FetchRequest` (:254–259) = `{context, url, headers, use_cache}` —
  no method, no body.
- **Loader** (`crates/veyra-resource/src/loader.rs`): `ResourceRequest` (:76)
  = `{url, kind, referrer, context_id, request_id}` — no method, no body.
  `loader.fetch_api(&ctx, url, headers)` is the JS-fetch entry and is
  GET-only.
- **JS binding** (`crates/veyra-js/src/bindings.rs`, `fetch_binding` :3589,
  doc comment :3583 "Same-origin `GET` only (M8)"): reads `init.method`
  (uppercased, default GET) and `init.headers` ONLY — `init.body` is not
  read at all ("every other field is ignored (documented)"). Non-GET is
  rejected at :3629 (`reject_type_error(ctx, "fetch() only supports GET
  in M8")`).
- **Hook type** (`crates/veyra-js/src/runtime.rs:181`): `FetchHook =
  Rc<dyn Fn(&str, &str, &[(String, String)]) -> Result<FetchResult, String>>`
  = `(url, method, headers)` — it already carries a method string but has
  NO body parameter. `BoaRuntime::set_fetch_hook` at :1116.
- **Engine hook** (`crates/veyra-engine-api/src/lib.rs:1119`): the closure
  ignores `_method` and calls `loader.fetch_api(&fetch_context_id, url,
  headers)`. The comment at :1143 says "fetch() is always GET from the JS
  side" — true today, false after this milestone.
- **Network log** (`crates/veyra-engine-api/src/network.rs`):
  `NetworkFetchRecord` (:432) has no request method and no request body
  (it has `body` = the RESPONSE body only). `emit_started` (:525) hardcodes
  `method: "GET"`, `headers: vec![]` in the `RequestWillBeSent` event (the
  M39 shape). Only **4** `NetworkFetchRecord {` construction sites exist,
  all in lib.rs (JS-fetch success/failure, module success/failure) — the
  record-field change is a small diff.
- **Record drain** (`network.rs:1187` `record_fetch`): JS-fetch records are
  drained into the log via `emit_chain` (success) / `emit_failed` (failure);
  document records go through `record_document_ok` (:759) → `emit_chain`.
  `emit_chain` → `emit_started` is the single RWS emission point for both
  paths (plus the M50 split path's direct `emit_started` call for
  intercepted documents). Method + body must be threaded through
  `emit_chain` → `emit_started` and through `record_fetch` /
  `record_document_*`.
- **Stored record** (`network.rs`, `NetworkRecord`): `{request_id, url, kind,
  status, body, encoded_data_length}` — the response-body store
  `get_response_body` (:494) reads. No method, no request body stored.

### §2.2 `network.getData` request arm is an honest stub

`crates/veyra-bidi/src/dispatch.rs:3461` `network_get_data`: `dataType ==
"request"` returns `no_such_resource()` unconditionally (:3473–3475). The
response path is the model to mirror: resolve the tab via
`state.network_targets` (request id → tab id, populated by
`network_bidi_events` for EVERY event), then call
`state.actor.get_response_body(target_id, request_id)` and shape the reply
as `{"bytes": {"type": "string"|"base64", "value": ...}}`. The request arm
needs a parallel `NetworkLog::get_request_body` + `EngineActor::get_request_body`.

### §2.3 The M59 method finding, precisely

`bidi_request` hardcodes method `"GET"` for response/error events because
the `ResponseReceived` / `LoadingFinished` / `LoadingFailed` variants carry
no method. The RWS event DOES carry one (once `emit_started` is fixed).
Decision (§3.4): thread it forwarder-side, not engine-side.

### §2.4 JS fetch DOES emit network events (so getData can route it)

The JS-fetch hook records every fetch into the shared `network_sink`
(lib.rs ~:1143 success / ~:1170 failure) and `after_js` drains the sink
through `record_fetch`, which emits the full chain (RWS + RR + LF). The
`network_targets` routing index is therefore populated for Fetch-kind
requests too — the builder must VERIFY this for a POST (Gate 2 Phase A
asserts the request id resolves), not assume it.

### §2.5 Puppeteer 25.16.0 — what actually reads a request body (parent-read)

`bidi/core/Request.js` / `bidi/HTTPRequest.js`:

- `HTTPRequest.postData()` (sync, :88–93): throws `UnsupportedOperation`
  when the browser is NOT CDP-supported (pure BiDi). It reads
  `this.#request.postData`, which reads
  `this.#event.request['goog:postData']` (`core/Request.js:214–216`) — a
  **Chrome extension field**, non-standard (`@ts-expect-error` in source).
  Veyra does NOT emit `goog:postData`; the spec path is `getData`.
- `HTTPRequest.fetchPostData()` (async, :100–102) → `core/Request.
  getRequestContent()` (:246–259): guarded by `hasPostData`
  (`bodySize > 0`, :218–220); sends `network.getData {dataType: "request",
  request: id}` and decodes `data.result.bytes`. **This is the real
  Puppeteer gate.** It makes the `bodySize` fix load-bearing, not cosmetic:
  a POST with `bodySize: 0` makes `fetchPostData()` silently return
  `undefined`.
- `HTTPRequest.method()` (:86) and `core/Request.get method()` (:182–184)
  read `event.request.method` — the RWS must carry the real method.
- `getResponseContent()` (:261–284) catches the verbatim error `No resource
  with given identifier found` and rethrows a friendlier message — the
  M59 error-message contract is load-bearing here too; the request arm
  must use the same verbatim message for unknown ids.

### §2.6 Spec shape (builder to confirm)

`network.getData` result is `{bytes: BytesValue}` for BOTH dataTypes (the
M59 response arm already implements this shape). The builder confirms the
request-data case against the W3C BiDi spec (WD 2026-06-22) and records
the section number in the eval; no new result shape is expected.

## §3. Design decisions (parent-made — not builder's choice)

1. **Surface: JS `fetch()` only.** Form submission is OUT (forms do not
   submit at all — M56; building submission is its own milestone). The
   prerequisite getData needs is "POST bodies exist", and JS fetch POST is
   the smallest surface that makes them real.
2. **String body only (Tier 1).** The binding reads `init.body` when it is a
   JS string; any non-string body (`FormData`, `Blob`, `ArrayBuffer`,
   `URLSearchParams` object, …) → honest `TypeError` (Veyra has no such
   globals to convert from today). No silent `"[object Object]"`.
3. **Default content-type.** When the body is a string and the caller set no
   `content-type` header, the client sends `content-type:
   text/plain;charset=UTF-8` (fetch-spec "extract a body" behaviour).
4. **POST never touches the cache.** No cache read, no cache write, no
   revalidation for non-GET — same rule as the M62 bypass, applied by
   method rather than by flag. GET behaviour is unchanged.
5. **Body cap = the existing 10 MB response-body cap.** A request body over
   the cap is an honest error at the binding/hook level, same value, same
   honesty as over-cap responses. The builder names the exact enforcement
   site in the eval.
6. **Record shape.** Add `method: String` + `request_body: Option<Vec<u8>>`
   to BOTH `NetworkFetchRecord` (transport) and `NetworkRecord` (store).
   `emit_started` / `emit_chain` take method + body; `record_fetch` /
   `record_document_*` pass them through. Document navigations are GET
   with `request_body: None`; subresources likewise; only JS-fetch POSTs
   carry `Some(body)`.
7. **getData request semantics.** Known request → `{"bytes": ...}` with the
   captured body; a GET's request body is **empty bytes** (`{"type":
   "string", "value": ""}`), NOT an error — the request exists, its body
   is just empty. Unknown id → `no such request` with the verbatim
   message `No resource with given identifier found` (same as the response
   arm). A body over the store cap cannot happen for request bodies (cap
   enforced at §3.5), so no "not retained" branch is needed; if the
   builder finds one is needed anyway, it mirrors the response arm's
   `UNKNOWN_ERROR` shape and says so in §5.
8. **Method threading for response/error events (closes M59).** The BiDi
   forwarder keeps a per-session `request_methods: HashMap<String,
   {method, body_size}>` populated from each RWS conversion (the RWS
   carries the real method once `emit_started` is fixed); response/error
   conversions read it; entries are dropped when the request completes
   (`responseCompleted` / `fetchError` conversion). BiDi-local, bounded by
   in-flight requests. REJECTED alternative: putting `method` on the
   `ResponseReceived` / `LoadingFinished` / `LoadingFailed` engine
   variants — a bigger diff touching every constructor for no extra
   honesty.
9. **`bodySize` is real.** The RWS conversion sets `bodySize` = request
   body length (0 for GETs). This is what `hasPostData` / `fetchPostData`
   gate on (§2.5).
10. **`goog:postData` is NOT emitted.** Non-standard Chrome extension; the
    spec path is `getData`. `postData()` sync stays `UnsupportedOperation`
    over BiDi by Puppeteer's own design.
11. **JS-fetch POSTs bypass interception.** The JS fetch path uses plain
    `fetch_many`, not `_with_hook` (M50 limitation, unchanged) — a POST via
    JS fetch is not interceptable in M65, exactly like a GET via JS fetch
    today. Parity, not a new hole. (The engine's request-phase `Continue`
    with a non-GET method / postData is still honestly refused — M60/M61.)
12. **Redirect after POST is a follow-up.** The record keeps the ORIGINAL
    method; if the client converts method on a 301/302/303 hop, the
    retried request's method differs and the record does not track it.
    No POST-redirect fixture in M65; named follow-up.
13. **CDP `Network.getRequestPostData` is NOT built.** BiDi-only milestone,
    same stance as M64 (CDP server needs no new arm: nothing new pauses).
    Named follow-up.

## §4. Implementation (ordered)

1. **Client** (`veyra-net`): thread method + body through `fetch_async`
   (build the hyper request with the real method and `Full::new(body)`),
   the `HttpClient` trait entry points the loader uses, and `FetchRequest`
   (add `method: String` + `body: Option<Vec<u8>>`; GET keeps
   `method: "GET"`, `body: None`). Skip cache lookup/write/revalidation
   for non-GET. Enforce §3.5 cap where the body enters the client.
2. **Loader** (`veyra-resource`): `ResourceRequest` gains method + body;
   `fetch_api` gains method + body parameters and forwards them to the
   client. `fetch_many` / `fetch_many_with_hook` document/subresource paths
   keep GET (no call-site behaviour change).
3. **JS** (`veyra-js`): `FetchHook` gains a body parameter
   (`Option<Vec<u8>>` or `&[u8]` — builder picks, names it in the eval);
   `fetch_binding` reads `init.body` (string only, §3.2), stops rejecting
   non-GET for POST (other methods → honest `TypeError`, same shape as the
   M8 rejection; only GET and POST are accepted in Tier 1), sets the
   default content-type per §3.3 when the caller did not.
4. **Engine hook** (`veyra-engine-api/src/lib.rs`, the `set_fetch_hook`
   closure): pass method + body through to `loader.fetch_api`; record
   `method` + `request_body` in the pushed `NetworkFetchRecord` (success
   and failure sites). Module records stay GET / `None`.
5. **Network log** (`veyra-engine-api/src/network.rs`): record fields per
   §3.6; thread method + body through `emit_chain` → `emit_started`
   (and the M50 split path's direct `emit_started` call); hop RWSs in
   `emit_rest` keep GET (§3.12); add `NetworkLog::get_request_body`
   parallel to `get_response_body` (same `ResponseBodyError`-style
   contract); `EngineActor::get_request_body` parallel to
   `get_response_body`.
6. **BiDi** (`veyra-bidi`): `network_get_data` request arm per §3.7
   (resolve tab via `network_targets`, call the actor, shape the reply);
   per-session method table per §3.8 + real `bodySize` per §3.9 in the
   `bidi_request` conversion for ALL event kinds.
7. **Fixtures.** Engine-api TestServer gains `/echo` (POST → 200 + JSON
   echo of `{method, body, contentType}`; GET on it → same echo) and the
   gate servers gain the same route. The echo must prove the body ARRIVED
   at the server, not just that the client claims to have sent it.
8. **Contract updates (precedent M57/M61/M64).** Check the M59 Gate 0 test
   `network_get_data_rejects_bad_params_and_unknown_ids`
   (dispatch.rs:4919): if it asserts the request branch → `no such
   request`, update it to the new behaviour (unknown id still errors;
   known POST returns bytes). Minimal diff, stated in §5.

## §5. Gates

- **Step 0 probe** (before code, log it): JS `fetch(url, {method: "POST",
  body: "x=1"})` → `TypeError: fetch() only supports GET in M8`;
  `network.getData {dataType: "request"}` → `no such request`;
  `page.evaluate` POST attempt fails the same way. Pins the gap.
- **Gate 0** (lib tests, all green): client tests (POST sends method +
  body + default content-type; POST never reads/writes cache — hit counts
  flat; GET unchanged); loader tests (`fetch_api` POST forwards method +
  body); binding tests (string body accepted; non-string body →
  `TypeError`; GET unchanged; PUT/DELETE → `TypeError`); network-log
  tests (record carries method + request body; `get_request_body`:
  unknown id → error, GET → empty, POST → exact bytes); BiDi lib tests
  (`getData` request arm: unknown id → `no such request` verbatim, POST
  → bytes, GET → empty bytes; method table populated from RWS and
  dropped on completion).
- **Gate 1** (Puppeteer — REAL gate): NEW
  `crates/veyra-bidi/tests/client/puppeteer-network-post-bidi.mjs`.
  Steps: (1) control GET (method `GET`, `hasPostData()` false,
  `fetchPostData()` → `undefined`); (2) POST via `page.evaluate(fetch)`
  → echo shows method POST + body + content-type; `request.method() ===
  "POST"`, `hasPostData()` true, `request.fetchPostData()` returns the
  exact posted string; (3) `response.text()` on the echo matches; (4)
  POST with an explicit `content-type: application/json` keeps the
  caller's header (no default override); (5) POST with a non-string body
  rejects with `TypeError`. The request id for `fetchPostData` comes from
  the `page.on('request')` handler's `HTTPRequest` — no raw `conn.send`
  needed for the happy path.
- **Gate 2** (raw BiDi — PRIMARY for spec shapes): NEW
  `crates/veyra-bidi/tests/client/raw-network-post-bidi.mjs`. Phases:
  (A) POST via JS fetch → exactly one `beforeRequestSent` with
  `method: "POST"`, `bodySize` = body length, `request` id resolves in
  `network_targets`; `network.getData {dataType: "request"}` returns the
  exact bytes (string type for UTF-8, base64 for non-UTF-8 — assert both
  with a binary-ish body); `getData {dataType: "response"}` still works
  on the same id; (B) GET → `beforeRequestSent` method `GET`,
  `bodySize: 0`, getData request returns empty bytes (string, `""`);
  (C) errors: unknown id → `no such request` verbatim; bad dataType →
  `invalid argument`; missing request id → `invalid argument`;
  (D) response/error events carry the real method: the `responseStarted`
  / `responseCompleted` for the POST show `request.method === "POST"`
  (this is the M59 close, asserted on the wire).
- **Gate 3** (no regression, all green unmodified except the §4.8 contract
  update): CDP 4 (`playwright-intercept`, `cdp-intercept`,
  `playwright-network`, `cdp-network`) + all M59–M64 BiDi scripts
  (12: `puppeteer-network-bidi`, `raw-network-bidi`,
  `puppeteer-network-intercept-bidi`, `raw-network-intercept-bidi`,
  `puppeteer-network-response-bidi`, `raw-network-response-bidi`,
  `puppeteer-network-cache-bidi`, `raw-network-cache-bidi`,
  `puppeteer-network-route-bidi`, `raw-network-route-bidi`,
  `puppeteer-network-auth-bidi`, `raw-network-auth-bidi`).
- **Regression**: full 72-script suite (runner + 6 raw) via a copied
  `run-regressions.sh` with `L=` updated to `~/workspace/m65-logs-v`.
  Wikipedia is a known environmental flake (prove with the release 30 s
  copy, §M59 note) — never weaken the gate.
- **Battery**: full driver via a copied `run-battery.sh` with `L=` updated
  FIRST, `--no-fail-fast` everywhere; M11 hashes must not move; fuzz
  2000/2000; true-no-default failure set diffed normalized against the
  M64 list (expect 70/47 unchanged — POST touches no js-gating).

## §6. Out of scope / follow-ups (do NOT build here)

Form submission; non-string bodies (`FormData`/`Blob`/`ArrayBuffer`/
`URLSearchParams`); other methods (PUT/PATCH/DELETE — `TypeError`, honest);
redirect-after-POST method conversion (§3.12); CDP
`Network.getRequestPostData`; JS-fetch interception at either phase (M50);
`urlPatterns` for `addIntercept` (M60); Digest auth (M64 Tier 2).

## §7. Wrap-up checklist (parent)

Eval `docs/NETWORK_POST_BIDI_EVALUATION.md` §7 (parent) + wrap-up docs:
ENGINE_DECISIONS §73, ARCHITECTURE §3.68, COMPATIBILITY (`getData`
request arm note; BiDi method count stays **36** — no new command),
ROADMAP, MEMORY.md, GOAL.md, goal entry. Report to El in Indonesian with
measured numbers only; the M62–M65 chain ENDS with this milestone — the
next direction is El's pick.
