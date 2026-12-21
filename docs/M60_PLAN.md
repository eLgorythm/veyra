# M60 — BiDi network interception (`network.addIntercept` + continue / provide / fail)

Status: **DONE** (verified by parent 2026-11-10 ~20:05 WIB; see `docs/NETWORK_INTERCEPT_BIDI_EVALUATION.md` §7)

## Goal

`page.route()` over Puppeteer/BiDi works end to end: `route.continue()` (with
url / method / header / body overrides), `route.fulfill()` (status / headers /
body), `route.abort()` — plus the raw-BiDi surface (`network.addIntercept`,
`network.removeIntercept`, `network.continueRequest`,
`network.provideResponse`, `network.failRequest`). This is the direct
continuation of M59: M59 made BiDi network events *observable*; M60 makes
them *blockable*.

Tier 1 = `beforeRequestSent` phase only. `responseStarted` phase /
`network.continueResponse` and `authRequired` phase /
`network.continueWithAuth` are Tier 2 (see §6) — Puppeteer 25.16.0 never
sends `continueResponse`, and `page.authenticate()` is the only caller of the
auth phase.

## §0 — Step 0 probe (run FIRST, log it)

Before touching code, prove the gap from the running server:

1. Start `veyra bidi` (127.0.0.1:9223), connect a raw WebSocket client,
   `session.new` → `browsingContext.create` → `session.subscribe` to
   `network` → `network.addIntercept` with
   `{phases: ["beforeRequestSent"], contexts: [<context id>]}`.
2. Expected pre-M60: `unknown method: network.addIntercept` (the dispatch
   match has no such arm — verify against `crates/veyra-bidi/src/dispatch.rs`).
   `network.continueRequest` / `provideResponse` / `failRequest` /
   `removeIntercept` → same `unknown method`.
3. Expected pre-M60: `page.route()` over Puppeteer throws at
   `setRequestInterception` (the `addIntercept` send fails).

Log the probe under `~/workspace/m60-logs/step0-probe.log`.

## §1 — What the driver actually needs (parent-verified, Puppeteer-core 25.16.0)

All paths below are under
`crates/veyra-bidi/tests/client/node_modules/puppeteer-core/lib/puppeteer/`.

- `bidi/Page.js:637` — `setRequestInterception(enable)` calls
  `#toggleInterception([Bidi.Network.InterceptPhase.BeforeRequestSent], …)`.
- `bidi/Page.js:656` + `bidi/core/BrowsingContext.js:415-420` —
  `addIntercept({phases})` sends `network.addIntercept` with
  `{...options, contexts: [this.id]}` and expects
  `{result: {intercept}}` — an opaque intercept id string. No `urlPatterns`
  are ever sent (driver-side filtering, exactly like CDP's single catch-all
  `"*"` at M50). `page.authenticate()` (`Page.js:651`) is the only other
  caller, with phase `AuthRequired`.
- `bidi/core/Request.js:207-208` — `Request.isBlocked` reads
  `event.isBlocked` from the `beforeRequestSent` event.
- `bidi/core/Request.js:221-230` — `continueRequest({url, method, headers,
  cookies, body})` sends `network.continueRequest` with
  `{request: this.id, url, method, headers, body, cookies}`.
  `this.id` is the **network request id from the event** (`event.request.request`),
  NOT an interception id.
- `bidi/core/Request.js:231-234` — `failRequest()` sends
  `network.failRequest {request: this.id}` — **no error parameter**.
- `bidi/core/Request.js:236-244` — `provideResponse({statusCode, reasonPhrase,
  headers, body})` sends `network.provideResponse` with the same field names.
- `bidi/HTTPRequest.js:68,70-74` — `canBeIntercepted()` is `request.isBlocked`;
  `interceptResolutionState()` is `Disabled` when not blocked (a route
  handler on a non-blocked request must NOT hang — it continues normally).
- `bidi/HTTPRequest.js:143-160` — `_continue(overrides)`: headers via
  `getBidiHeaders` (array of `{name, value: {type: 'string', value}}`),
  body as `{type: 'base64', value}` when `postData` is set.
- `bidi/HTTPRequest.js:163-168` — `_abort()` → `failRequest()`.
- `bidi/HTTPRequest.js:171-212` — `_respond(response)`: status defaults to
  200, `reasonPhrase` from `STATUS_TEXTS[status]`, body
  `{type: 'base64', value}`, `content-type` / `content-length` headers
  synthesized driver-side.
- `bidi/core/BrowsingContext.js:239-249` — the `network.beforeRequestSent`
  handler calls `Request.from(this, event)` and emits `'request'` for
  **every** event with `redirectCount === 0`. **There is no dedup by request
  id.** Two `beforeRequestSent` events for one request id = two `Request`
  objects + two `'request'` emissions. This is the central design constraint
  (§2.1).
- `bidi/core/Request.js:92` — `network.authRequired` is only acted on when
  `event.isBlocked` is true. (Tier 2; see §6.)

## §2 — Design

### §2.1 The one hard problem: the pause is a second `beforeRequestSent`

The engine emits the document's `requestWillBeSent` **before** consulting the
hook — load-bearing for CDP pairing (`crates/veyra-engine-api/src/lib.rs:2935`,
comment at 2923-2934), and subresource `requestWillBeSent` events are likewise
fired live before the loader consults the hook
(`crates/veyra-devtools/src/actor.rs:2280`, `NavigationMilestone::NetworkEvents`).
The hook then blocks the engine thread until the decision arrives. For CDP
this is fine: the pause is a *different* event (`Fetch.requestPaused`, its own
`requestId` = `intercept-N`). For BiDi the pause IS a `beforeRequestSent`
event — so a naive conversion emits it twice (once unblocked from the RWS,
once blocked from `FetchPaused`), and §1 shows Puppeteer double-counts.

**Prescribed design: hold-and-replace in the per-connection forwarder.**

- `drain_broadcast_events` (`crates/veyra-bidi/src/server.rs:384`) is the
  only place that sees events in order per connection. Give it per-connection
  mutable state (a small struct, NOT `ServerState` — two connections must
  never share held events): `held: HashMap<request_id, BidiEvent>` holding
  RWS-derived `network.beforeRequestSent` events, and `pending: HashMap<request_id, mpsc::Sender<InterceptDecision>>` holding decision channels.
- When a `NetworkEvents` conversion yields a `beforeRequestSent` for a request
  on a target with interception armed for this session, **hold it** (do not
  send yet) keyed by its request id.
- When `TargetEvent::FetchPaused` arrives for that request id: take the held
  event, set `isBlocked: true`, add `intercepts: [<matching intercept ids>]`,
  send it. Store the `decision_tx` clone in `pending` under the **network
  request id** (`FetchPaused.network_request_id` — the id Puppeteer will send
  back in `network.continueRequest` etc.).
- When a `responseStarted` / `responseCompleted` / `fetchError` conversion
  for a request id arrives while a held event for that id exists, the request
  was NOT paused (never-paused cases: `data:` URLs — the loader inlines them
  in phase 1, `crates/veyra-resource/src/loader.rs:536-540`; unsupported
  schemes; memory-served traversals — verify whether
  `navigate_to_history_entry_with_loader` consults the hook, it is believed
  not to): **flush the held event first, unblocked**, then the new event.
- Fail-open, mirroring the CDP server: on session end / connection close /
  `removeIntercept` disarming a target, resolve every pending pause to
  `InterceptDecision::cont()` and flush held events unblocked. The engine
  thread must never block forever.
- If no intercept matches the paused request (wrong context, or a
  `urlPatterns` filter — Tier 1 rejects urlPatterns, so this is the context
  case), auto-continue immediately without emitting a blocked event
  (CDP does the equivalent: a pause with no receiving session cannot hang).
- Alternative considered and REJECTED: suppress the RWS-derived event
  whenever interception is armed. It requires proving every RWS while armed
  is always followed by a pause for the same id — false for `data:` and
  (probably) memory traversals. Hold-and-replace is robust to the coverage
  because it only replaces when a pause actually arrives.

The blocked event is built from the HELD event, not from scratch: the held
event already carries `timestamp`, `navigation` (loader id for Document,
null otherwise — `navigation_for`, `dispatch.rs:2619`), `redirectCount`,
`destination`, `initiatorType`, `timings.timeOrigin`. `FetchPaused` only
adds `isBlocked: true` + `intercepts`. `request.headers` stays `[]`,
`request.cookies` stays `[]`, `bodySize` stays `0` — the M59 honest-empty
convention; the hook query's `default_headers` (`user-agent` + `accept`,
`loader.rs:566-574`) are what the client *would* send, not what was sent.

### §2.2 Intercept registry + arming (reuse the CDP mechanism)

- `Session` (`crates/veyra-bidi/src/session.rs`) gains an intercepts table:
  `intercept_id -> {phases, contexts, url_patterns}`. Intercept ids are
  server-minted (`intercept-{n}`, a process counter like the CDP one —
  check whether the CDP `NEXT_INTERCEPT` counter is reachable/shared or mint
  a BiDi-side one; the id only needs to be unique per server).
- `network.addIntercept` params: `phases` (required, non-empty array),
  `contexts` (optional; absent = all contexts — verify against the spec),
  `urlPatterns` (optional; **non-empty → honest error in Tier 1**: BiDi URL
  patterns are structured objects, NOT CDP globs — the CDP
  `url_pattern_matches` in `intercept.rs` must NOT be reused for them).
  Phases other than `beforeRequestSent` (`responseStarted`, `authRequired`)
  → honest error in Tier 1 (never silent accept-and-ignore). Record the
  exact error code chosen in the eval (§5) — recommendation: `invalid argument`
  naming the unsupported phase.
- Arming: for every target whose browsing context is covered by ≥1 intercept
  with the `beforeRequestSent` phase, call
  `state.actor.set_interception_enabled(target_id, true)`
  (`crates/veyra-devtools/src/actor.rs:707` — refcounted, shared with CDP).
  Disarm on `removeIntercept` when no intercept covers the target any more.
  The hook itself is installed per navigation inside the shared
  `navigate_with_loader` (`actor.rs:2292-2324`) — **no engine change is
  expected**; verify this by reading, do not re-implement. Consequence to
  document: arming mid-navigation only affects the NEXT navigation (same as
  CDP's `Fetch.enable` mid-navigation — see the `FetchPaused` comment in
  `actor.rs:130-154`).
- `network.removeIntercept {intercept}`: unknown id → new error code
  `no such intercept` (add to `crates/veyra-bidi/src/protocol.rs` alongside
  `NO_SUCH_REQUEST` from M59). Removing the last intercept for a target
  disarms it and resolves that session's pending pauses to Continue.

### §2.3 The three decision commands (reuse `InterceptDecision`)

No new engine types: `InterceptDecision::{Continue, Fulfill, Fail}` already
carries everything (`crates/veyra-resource/src/intercept.rs:36`).

- `network.continueRequest {request, url?, method?, headers?, body?, cookies?}`:
  `request` required → look up `pending` by network request id; unknown /
  already-resolved → `no such request` (same verbatim message as M59's
  `getData`: `No resource with given identifier found`). `headers` is an
  array of `{name, value: {type: 'string' | 'base64', value}}` — decode
  `string` as UTF-8, `base64` via the existing base64 helper; malformed →
  `invalid argument`. `body` is `{type, value}` → `post_data` (the engine
  refuses non-GET method / postData honestly with `NetError::Io` — see
  `lib.rs:2970` + `loader.rs:598`; do NOT silently drop a body). `cookies`
  present and non-empty → `invalid argument` (the engine cannot apply cookie
  overrides to the fetch; Puppeteer never sends it — `_continue` does not
  pass cookies). `url` / `method` overrides pass through. Send
  `InterceptDecision::Continue` into the channel, remove from `pending`.
- `network.provideResponse {request, statusCode, reasonPhrase?, headers?, body?}`:
  `statusCode` required (valid range — reject 0 / >999 with `invalid argument`).
  `reasonPhrase` accepted and IGNORED (the engine derives `statusText` from
  the code — same rule as CDP `Fetch.fulfillRequest`, `intercept.rs`
  Fulfill docs). `headers` / `body` decoded exactly as in `continueRequest`.
  Send `InterceptDecision::Fulfill`.
- `network.failRequest {request}`: no error parameter exists in the spec.
  Send `InterceptDecision::Fail { error_reason: "Aborted" }` — CDP parity:
  Playwright/CDP `route.abort()` sends `Fetch.failRequest` with
  `"Aborted"` → `NetError::Aborted` → `net::ERR_ABORTED`, and Gate 1 must
  assert `requestfailed` carries `ERR_ABORTED`. If the spec says otherwise,
  follow the spec and record the deviation.
- All three commands are answered from the **pending table of the session
  that holds the pause**. A decision for a request another session holds →
  `no such request` for this session (do not cross-resolve).

### §2.4 Event gating

The blocked `beforeRequestSent` is gated by `wants_event` for
`network.beforeRequestSent` exactly like the M59 events
(`dispatch.rs:297`, `network_bidi_events` at `:2627`). A session that
subscribed to `network` but never added an intercept never sees a blocked
event (nothing is armed for it, so nothing is held either).

## §3 — Files to touch (expected)

- `crates/veyra-bidi/src/dispatch.rs` — the three decision commands +
  `network.addIntercept` / `network.removeIntercept` arms in the dispatch
  match; `target_event_to_bidi_events` gains the `FetchPaused` arm (it must
  cooperate with the forwarder's hold state — see §2.1; if the pure function
  cannot hold state, restructure the forwarder loop to own the hold and let
  the arm return a "held/replaced" marker instead of a plain event list).
- `crates/veyra-bidi/src/server.rs` — per-connection hold + pending state in
  `drain_broadcast_events` / `run_connection`; fail-open on close.
- `crates/veyra-bidi/src/session.rs` — intercepts table on `Session`;
  pending table (or keep pending in the forwarder state — decide by reading
  how the CDP `Session.pending_interceptions` is structured and mirror it).
- `crates/veyra-bidi/src/protocol.rs` — `NO_SUCH_INTERCEPT` (+ reuse
  `NO_SUCH_REQUEST`, `INVALID_ARGUMENT`).
- `crates/veyra-devtools/src/actor.rs` — read-only expected (hook install +
  `set_interception_enabled` already exist). Touch ONLY if a real gap is
  found, and record it as a deviation.
- `crates/veyra-engine-api`, `crates/veyra-resource` — read-only expected
  (hook types + loader consultation already exist). Same rule.
- New tests: `crates/veyra-bidi/tests/` (lib) + two new gate scripts
  (§5). Follow the M59 test layout.

## §4 — What must NOT change

- CDP `Fetch` behaviour: Gate 3 runs `playwright-intercept` +
  `cdp-intercept` unmodified. The hook is shared; a BiDi-side change that
  alters CDP pause timing is a regression, not a deviation.
- M59 network events: `puppeteer-network-bidi` + `raw-network-bidi` stay
  green unmodified — including the `fromCache` / `redirect_count` /
  `navigation` semantics.
- The `network.getData` `dataType: "request"` follow-up from M59 stays OUT:
  Veyra only sends GETs, `bodySize` is 0, `hasPostData()` is false, so
  Puppeteer's `getRequestContent()` never calls it. A `route.continue()` with
  a `postData` override is refused honestly by the engine (§2.3).

## §5 — Gates

Run gates SEQUENTIALLY. `cargo build --offline` (debug + release) BEFORE
any gate — the binary is the gate precondition (M59 lesson: a lib-only build
leaves a stale binary and Gate 1 fails with zero events).

- **Gate 0 (Rust):** BiDi lib tests — header/body decoding (string + base64,
  malformed → error), `addIntercept` validation (missing/empty phases,
  unsupported phase, unknown context, non-empty urlPatterns), intercept
  registry add/remove + `no such intercept`, decision commands against an
  empty pending table (`no such request`), pending-table fail-open on
  session end. Engine tests: none new expected unless the hook path changes.
  Target: all new tests green; existing suites unchanged.
- **Gate 1 (`crates/veyra-bidi/tests/client/puppeteer-network-intercept-bidi.mjs`,
  NEW):** real Puppeteer over BiDi, against the fixture server. Steps:
  1. Control (no route): page loads doc + css + img normally.
  2. `page.route('**/style.css', route => route.fulfill({status: 200, contentType: 'text/css', body: 'body{background:#123456}'}))` →
     computed background is the fulfilled colour.
  3. `page.route('**/a.png', route => route.continue({url: <b-png-url>}))` →
     the image served is B's bytes (assert via `response.buffer()` or a
     marker route).
  4. `route.continue({headers})` → the fixture server echoes the overridden
     header (add a fixture route that returns the received header value in
     its body; assert it).
  5. `route.abort()` on `**/script.js` → `requestfailed` fires with
     `net::ERR_ABORTED`, page still loads, no other request fails.
  6. **Duplicate-event invariant (the §2.1 proof):** with interception armed,
     `page.on('request')` fires EXACTLY once per resource (count == the
     control count). A double count fails the gate even if everything else
     passes.
  7. `page.unroute(...)` → subsequent navigation loads everything normally
     (no blocked events).
  8. `page.route` + `response.text()` on a continued request still works
     (M59 `getData` path, unchanged).
- **Gate 2 (`crates/veyra-bidi/tests/client/raw-network-intercept-bidi.mjs`,
  NEW):** raw WebSocket BiDi. Steps: `session.new` → `browsingContext.create`
  → subscribe `network` → `addIntercept {phases: ["beforeRequestSent"],
  contexts: [id]}` → `{intercept}` is a non-empty string; navigate a
  fixture with doc + css + img → EXACTLY ONE `beforeRequestSent` per request,
  each with `isBlocked: true` and `intercepts: [intercept]`; `continueRequest`
  with a url override → the overridden URL is fetched; `provideResponse`
  with status/headers/body → the body is served; `failRequest` → `fetchError`
  with error text containing `ERR_ABORTED`; unknown request id on each of the
  three decision commands → `no such request`; `removeIntercept` with an
  unknown id → `no such intercept`; `removeIntercept` with the real id →
  next navigation has zero blocked events; `addIntercept` with
  `phases: ["responseStarted"]` → honest error; with non-empty `urlPatterns`
  → honest error; with an unknown context → `no such browsing context`.
- **Gate 3 (CDP, unmodified):** `playwright-intercept` + `cdp-intercept` +
  `playwright-network` + `cdp-network` all `{"ok":true}`; M59
  `puppeteer-network-bidi` + `raw-network-bidi` all steps OK.
- **Regression:** the full 61-script suite (20 Gate 1 + 30 Gate 2 + BiDi 8 +
  3 extras) + the two new gate scripts = 63. Every script green.
- **Battery / M11 / fuzz / true-no-default:** as every milestone — default,
  real-text, no-default, stub, paint, bidi, devtools counts; M11 style +
  geometry hashes unchanged (`0x6a9085a8656cf962` / `0xcb0928bc735737b3`,
  `0x4ce347036db9a169` / `0x4b8561e050956a0d` / `0x8c6fc9f7a14434c7` /
  `0xbe223f555cf2551a` / `0xd91d7e71817466e3` / `0x096f805fbe8b3dbc`);
  fuzz 2000/2000, 0 panics; true-no-default 70/47 with the failure set
  byte-identical to M56's. Battery runs use `--no-fail-fast`; copy
  `~/workspace/m58-logs-v/run-battery.sh` to `~/workspace/m60-logs-v/` and
  update its hardcoded `L=` FIRST. Logs outside /tmp.

## §6 — Out of scope (Tier 2, named follow-ups)

- `network.continueResponse` / `responseStarted` phase interception.
- `network.continueWithAuth` / `authRequired` phase / `page.authenticate()`:
  the engine has no 401/407 challenge surfacing — a 401 is just a document
  response today. `addIntercept` with `AuthRequired` errors honestly.
- `network.setCacheDisabled` (BiDi) — CDP already has it per-tab (M50).
- `browserContext.route()` fan-out (M50 follow-up) — per-context intercepts
  only; Puppeteer's context route is a separate milestone.
- `network.getData` for `dataType: "request"` (M59 follow-up) — no POST
  bodies exist to capture.
- Real request headers in `beforeRequestSent` (M59 follow-up) — `headers: []`
  stays.
- `network.addDataCollector` — already tolerated (M59 §5m), not implemented.

## §7 — Eval doc

Write `docs/NETWORK_INTERCEPT_BIDI_EVALUATION.md` with §§1–6 (scope, design,
driver evidence, gates with measured numbers, deviations). §7 is the parent's
independent verification — the builder does NOT write it.

## References (read before building)

- `docs/INTERCEPTION_EVALUATION.md` (M50 — the CDP side, hook + pause +
  fail-open, all still true) and `docs/NETWORK_BIDI_EVALUATION.md` (M59 —
  event conversion + `network.getData`).
- `crates/veyra-devtools/src/actor.rs:130-154` (`FetchPaused`), `:707`
  (`set_interception_enabled`), `:2280-2324` (hook install), `:2197`
  (`broadcast_network_events`).
- `crates/veyra-devtools/src/server.rs:4756` (`FetchPaused` forwarding),
  `:1191-1290` (Fetch command handlers), `:956-1000` (`fetch_matches`,
  session pending table).
- `crates/veyra-resource/src/intercept.rs` (hook types + CDP glob matcher —
  NOT for BiDi urlPatterns), `crates/veyra-resource/src/loader.rs:499-660`
  (`fetch_many_with_hook` — pause coverage: http(s) only, never `data:`).
- `crates/veyra-engine-api/src/lib.rs:2923-3060` (document hook consultation
  + pre-emit ordering).
- `crates/veyra-bidi/src/dispatch.rs:2328-2865` (event conversion),
  `crates/veyra-bidi/src/server.rs:277-410` (connection + forwarder),
  `crates/veyra-bidi/src/session.rs` (Session).
