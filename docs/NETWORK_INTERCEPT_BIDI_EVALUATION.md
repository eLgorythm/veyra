# M60 — BiDi network interception: Evaluation

Milestone M60 (plan: `docs/M60_PLAN.md`), the milestone El picked
on 2026-11-10 ("Gas BiDi interception (addIntercept)") after the
M56–M59 chain closed. Direct continuation of M59: M59 made BiDi
network events observable; M60 makes them blockable — `page.route()`
over Puppeteer/BiDi end to end (`route.continue()` with url/method/
header/body overrides, `route.fulfill()`, `route.abort()`), plus the
raw-BiDi surface (`network.addIntercept`, `network.removeIntercept`,
`network.continueRequest`, `network.provideResponse`,
`network.failRequest`). Tier 1 = the `beforeRequestSent` phase only;
the `responseStarted` phase / `network.continueResponse` and the
`authRequired` phase / `network.continueWithAuth` are Tier 2 (§6).

## 1. What was built

### BiDi side (`veyra-bidi`) — the whole milestone

No engine or CDP change: the engine hook (`InterceptionHook`,
`InterceptDecision`, `FetchPaused` with its `decision_tx`) and the
actor's refcounted `set_interception_enabled` already existed from
M50, and the engine consults the hook per navigation inside the
shared `navigate_with_loader` and per subresource inside
`fetch_many_logged` / `fetch_many_with_hook`. M60 is a BiDi-server
milestone on top of that mechanism.

- **`network.addIntercept` / `network.removeIntercept`**
  (`dispatch.rs`, `network_add_intercept` /
  `network_remove_intercept`): `{phases, contexts?, urlPatterns?}`
  → `{intercept}`. Ids are server-minted `intercept-{n}` (a
  process-wide `AtomicU64` counter, like the CDP one). Tier 1
  accepts ONLY the `beforeRequestSent` phase — any other phase is
  an honest `invalid argument` naming the phase, never a silent
  accept-and-ignore — and non-empty `urlPatterns` are an honest
  `invalid argument` (BiDi URL patterns are structured objects,
  NOT CDP globs; the `url_pattern_matches` matcher is NOT reused
  for them). `contexts` absent = all live targets, snapshotted at
  add time (a tab created later is NOT auto-armed — Tier 1
  limitation, §6); an unknown context is `no such browsing
  context` (the `get_target` double-`Option` is matched on both
  levels — see §5f). Arming is per target via the actor's shared
  refcount set (M50): `rearm_session` diffs the session's armed
  set against the union of its intercepts' targets and calls
  `set_interception_enabled` only for added/removed targets, so
  two sessions (or two intercepts) arming the same target never
  disarm it while the other still covers it. Removing the last
  intercept covering a target disarms it and resolves that
  target's pending pauses to Continue + flushes its held events
  unblocked (returned as dispatch events, sent right after the
  reply). Unknown intercept id → new error code
  `no such intercept` (`NO_SUCH_INTERCEPT` in `protocol.rs`,
  alongside M59's `NO_SUCH_REQUEST`).
- **The three decision commands** (`dispatch.rs`,
  `network_decision_inner` + `dispatch_network_decision`): one
  shared sync handler for the normal dispatch path and the pump's
  inline path. `network.continueRequest {request, url?, method?,
  headers?, body?, cookies?}` — `request` required; `headers` is
  an array of `{name, value: {type: "string" | "base64", value}}`
  decoded by `decode_bidi_string` (base64 via the engine's
  `decode_base64`, malformed → `invalid argument`); `body`
  `{type, value}` → `post_data` (the engine refuses a non-GET
  method / postData honestly with `NetError::Io` — never silently
  dropped); non-empty `cookies` → `invalid argument` (the engine
  cannot apply cookie overrides; Puppeteer never sends it).
  `network.provideResponse {request, statusCode, reasonPhrase?,
  headers?, body?}` — `statusCode` required, 0 or >999 →
  `invalid argument`; `reasonPhrase` accepted and IGNORED (the
  engine derives `statusText` from the code — same rule as CDP
  `Fetch.fulfillRequest`). `network.failRequest {request}` — no
  error parameter exists in the spec; sends
  `InterceptDecision::Fail { error_reason: "Aborted" }` (CDP
  parity: `Fetch.failRequest` with `"Aborted"` →
  `NetError::Aborted` → `net::ERR_ABORTED`). All three are
  answered from the pending table of the session that holds the
  pause — a decision for a request another session holds is
  `no such request` for this session (no cross-resolve), with the
  verbatim message `No resource with given identifier found`
  (the same string as M59's `getData`). Validation runs before
  the pending lookup (an `invalid argument` beats an unknown id
  — same order as CDP's `dispatch_fetch_action`).
- **Hold-and-replace** (`dispatch.rs`, `network_bidi_events` +
  `bidi_before_request_sent` + `take_held` / `take_held_raw`):
  the `beforeRequestSent` construction is factored into one
  helper so the held event and the live event are the same shape
  (M59 shape, `isBlocked: false`). When this session has a
  matching intercept for the target, the RWS-derived event is
  HELD in the session's `held` map (request id → (target,
  event)) instead of emitted. On `ResponseReceived` /
  `LoadingFinished` / `LoadingFailed` for a held request id
  (never-paused cases: `data:` URLs — the loader inlines them,
  `loader.rs:536-540`; unsupported schemes; memory-served
  traversals — see §5d), the held event flushes unblocked FIRST
  (gated by `wants_event("network.beforeRequestSent")`), then
  the new event. A redirect hop's RWS (same id,
  `redirectCount` 1) is never held: the pause already took the
  held event, and Puppeteer ignores `redirectCount > 0` anyway.
- **`TargetEvent::FetchPaused` arm** (`dispatch.rs`,
  `target_event_to_bidi_events` — replaces the M50 no-op that
  returned `Vec::new()`): no matching intercept on this session
  → auto-continue immediately without emitting a blocked event
  (the pause belongs to another session, which answers it).
  Otherwise take the held event, set `params["isBlocked"] =
  true`, add `params["intercepts"] = [matching intercept ids]`,
  store the `decision_tx` clone in the session's `pending` map
  under the NETWORK request id (the id Puppeteer sends back),
  and return the one blocked event. No held event (defensive —
  the RWS always precedes the pause when armed) → build one
  from the pause fields (`kind_from_resource_type` maps the CDP
  resource-type string back to a `NetworkKind`; `"Other"` and
  unknown map to `Fetch`). The blocked event is sent REGARDLESS
  of the `network` subscription (§5c).
- **`TargetEvent::Destroyed` arm**: defensively resolves this
  target's pending pauses to Continue and drops its held events
  (the tab is gone; sending them is pointless).
- **Per-session intercept state** (`session.rs`): `Session`
  gains `intercepts: HashMap<String, Intercept>` (`Intercept {
  phases, contexts, targets }`), `armed_targets: HashSet<u64>`
  (the union — at most one refcount unit per target per
  session), `held: HashMap<String, (u64, BidiEvent)>`,
  `pending: HashMap<String, (u64, mpsc::Sender<InterceptDecision>)>`.
  The intercepts table lives on `Session` (plan §2.2) — the
  held/pending maps do too, via `SessionStore` interior
  mutability (§5e).
- **Fail-open** (`dispatch.rs`, `resolve_session_intercepts`,
  shared by `session.end` and the connection-close path):
  resolve every pending pause to Continue (explicit send — the
  hook would also default to Continue on a dropped channel, but
  the explicit send is the documented fail-open), disarm every
  armed target, return held events unblocked. `session.end` now
  returns `(Result<Value, BidiError>, Vec<BidiEvent>)` and sends
  the flushed held events right after its reply; `run_connection`
  fails open before ending the session on close.

### The live-event pump (`server.rs`) — §5b

`pump_handle_text` wraps every command's dispatch future in a
`tokio::select! { biased; }` over (a) the dispatch future, (b)
`events_rx.recv()`, (c) `source.next()`, (d)
`shutdown_rx.changed()`. While the command is pending:
broadcast events drain live — a blocked `beforeRequestSent` is
sent the moment it converts, everything else defers into a
`deferred` vec returned to `run_connection` and sent after the
response (so the response-first ordering is unchanged for
non-blocked events); incoming decision commands
(`network.continueRequest` / `provideResponse` / `failRequest`)
are answered inline via `dispatch_network_decision` (parsed once
by `parse_command`, which only ROUTES — the message is still
dispatched/replayed through the normal path, so malformed
replies keep the old shape); every other message is buffered
for replay after the command (arrival order, via a `VecDeque`
queue in `run_connection` — a replayed command may itself
buffer more). `Ping` is answered with `Pong` inline. On client
close / socket error / shutdown signal, the session's
interception state fails open first, then the pump stops and the
dispatch future is awaited directly. On broadcast-channel close
(`RecvError::Closed`) the pump also stops (nothing can answer a
pause then); `Lagged` just skips the missed events.

The pump clones the session id before creating the dispatch
future (the future borrows the live session mutably) — a
decision can only arrive for the session that holds the pause,
and that id cannot change mid-pump (a `session.new`/`end`
arriving meanwhile is buffered, not executed).

## 2. Design notes

- **Hold-and-replace, not suppress.** The rejected alternative
  (suppress the RWS-derived event whenever armed) requires
  proving every armed RWS is always followed by a pause — false
  for `data:` URLs and memory-served traversals, both of which
  emit the event with no pause following. Holding + flushing on
  the first response/error event covers all three cases with one
  rule, and the pause arm only ADDS `isBlocked` + `intercepts`
  to the event that was already built.
- **The pump is what makes the pause answerable.** The old loop
  drained broadcast events only AFTER a command's response, and
  a paused navigate never produces a response until the client
  answers — a deadlock with no timeout and no fail-open. The
  pump mirrors the CDP server's `await_with_live_events` shape
  (biased select over the dispatch future / events / socket,
  decisions inline, the rest deferred or buffered), adapted to
  BiDi: the blocked event is the only event ever sent live, and
  `events_first` (`browsingContext.create`) still drains the
  deferred events BEFORE the response.
- **One hook, two readers.** The engine hook is shared with CDP
  `Fetch` (M50) — the refcount in `set_interception_enabled`
  counts CDP and BiDi arming together, so a target armed by both
  stays armed until both disarm. Gate 3 runs the CDP intercept
  gates unmodified to pin that.
- **Decisions are per-session, pauses are per-target.** The
  `pending` table is keyed by session id in the `SessionStore`,
  so two BiDi connections intercepting the same tab each hold
  their own pauses and answer only their own. A pause with no
  matching intercept on the converting session is auto-continued
  (never left hanging for another session's decision).
- **`network.addDataCollector` is still only tolerated** (M59
  §5m): Puppeteer sends it at `Browser.create` but ignores the
  error — unchanged by M60.

## 3. Gates

All gates run SEQUENTIALLY; `cargo build --offline` (debug AND
release, the full binary) before any gate. Logs in
`~/workspace/m60-logs/`.

### Gate 0 — Rust tests: BiDi lib 35/35

`cargo test -p veyra-bidi --offline --lib`
(`~/workspace/m60-logs/gate0-bidi-lib.log`): **35 passed, 0
failed** — 25 pre-existing + 10 new M60 tests
(`dispatch.rs`, tests module):

- `decode_bidi_string_and_bytes` — `"string"` as-is, `"base64"`
  decodes, malformed base64 → error, unknown type → error.
- `parse_bidi_headers_shapes` — `{name, value: {type, value}}`
  pairs, base64 value decoded, missing name / non-array → error.
- `add_intercept_validation` — missing/empty phases, Tier 2
  phase, non-empty `urlPatterns`, unknown context (all
  `invalid argument` / `no such browsing context`); valid adds
  with and without `contexts` both succeed with distinct
  `intercept-*` ids.
- `remove_intercept_unknown_then_known` — unknown id →
  `no such intercept`; add → remove → success; remove again →
  `no such intercept`.
- `decision_commands_against_empty_pending` — all three decision
  commands with an unknown request id → `no such request` with
  the verbatim message; validation beats the unknown id
  (malformed base64 header, non-empty cookies, missing/out-of-
  range `statusCode`, missing request id → `invalid argument`).
- `add_intercept_arms_target_and_remove_disarms` — `armed_targets`
  contains tab 1 after add, empty after remove.
- `hold_and_replace_blocked_event` — the §2.1 proof at unit
  level: RWS → held (empty); `FetchPaused` → exactly ONE
  `beforeRequestSent`, `isBlocked: true`,
  `intercepts: [intercept]`; `continueRequest` succeeds; a
  second decision for the same id → `no such request`; the
  response arrives with NO second RWS.
- `never_paused_request_flushes_held_event` — held RWS +
  `ResponseReceived` (no pause) → `[beforeRequestSent
  (isBlocked: false), responseStarted]` in that order.
- `blocked_event_sent_without_subscription` — pins deviation
  (§5c): the blocked event goes out even when the session never
  subscribed to `network`.
- `session_end_fails_open` — `session.end` returns the held
  event unblocked as a dispatch event, clears the session, and
  the planted pending pause resolves to `Continue`.

### Gate 1 — Puppeteer over BiDi: ALL STEPS OK (28 assertions)

`crates/veyra-bidi/tests/client/puppeteer-network-intercept-bidi.mjs`
(`~/workspace/m60-logs/gate1-puppeteer-intercept.log`):
**exit 0, 28 OK assertions.** Real Puppeteer-core 25.16.0 over
BiDi, fixture server, one handler dispatching on a `mode`
variable (a `page.on('request')` handler stays registered — per-
step handlers would stack and double-decide).

1. Control (no interception): 4 requests (doc + css + js + img),
   4 `requestfinished`, 0 `requestfailed`, none blocked.
2. `setRequestInterception(true)` + fulfill CSS →
   `response.text()` is the fulfilled body
   (`body{background:#123456}`) and `getComputedStyle(body)
   .getPropertyValue('background-color')` is `#123456` — the
   fulfilled stylesheet really applied.
3. Continue the image with a url override → the img response
   URL is `/img-b.png`, its buffer is B's bytes (and NOT A's),
   `naturalWidth` 1.
4. Continue the document with a header override → the fixture
   echoes `intercepted` as the document body.
5. Abort the script → exactly one `requestfailed` with
   `net::ERR_ABORTED`, the other three requests finished,
   `window.__app` is `undefined`, page still loads (title `Net`).
6. **The duplicate-event invariant:** with interception armed,
   `page.on('request')` fires EXACTLY the control count (4) for
   a fresh navigation — a double `beforeRequestSent` would fail
   the gate even if everything else passed.
7. `setRequestInterception(false)` → next navigation loads 4
   requests, none blocked, CSS text is the original, `#t` color
   is `#ff0000`.
8. `response.text()` on a continued request (url override to
   `/alt.css`) still works (M59 `getData` path) and the alt
   stylesheet applied (`#t` color `#0000ff`).

### Gate 2 — raw BiDi: ALL STEPS OK (54 assertions)

`crates/veyra-bidi/tests/client/raw-network-intercept-bidi.mjs`
(`~/workspace/m60-logs/gate2-raw-intercept.log`): **exit 0, 54
OK assertions.** Raw WebSocket, no Puppeteer: the event handler
answers each blocked `beforeRequestSent` while the navigate is
still pending (the navigate only resolves once every pause is
decided — that is the pump's whole point).

- `addIntercept {phases: ["beforeRequestSent"], contexts:
  [id]}` → `{intercept}` is a non-empty string.
- Navigate doc + css + js + img → EXACTLY ONE blocked
  `beforeRequestSent` per request (`redirectCount: 0`), each
  with `isBlocked: true` and `intercepts: [intercept]`, one
  event per request id; the img `responseCompleted` URL is the
  overridden `/img-b.png` (bytes are B's via `getData`); the
  fulfilled CSS body reads back via `getData`; exactly one
  `fetchError` with `ERR_ABORTED` for the script; 3
  `responseCompleted` (doc + css + img).
- Unknown request id on each of the three decision commands →
  `no such request` with the verbatim message.
- `removeIntercept` with an unknown id → `no such intercept`.
- `addIntercept` with `phases: ["responseStarted"]` → honest
  `invalid argument`; with non-empty `urlPatterns` → honest
  `invalid argument`; with an unknown context → `no such
  browsing context`.
- `removeIntercept` with the real id → next navigation has 4
  `beforeRequestSent` and ZERO blocked events.

### Gate 3 — CDP + M59 BiDi, unmodified: all green

- `playwright-intercept` `{"ok":true}`,
  `cdp-intercept` `{"ok":true}`,
  `playwright-network` `{"ok":true}`,
  `cdp-network` `{"ok":true}`
  (`~/workspace/m60-logs/gate3-*.log`) — the shared hook is
  unchanged for CDP.
- M59 `puppeteer-network-bidi` ALL STEPS OK,
  `raw-network-bidi` ALL STEPS OK
  (`~/workspace/m60-logs/gate3-*.log`) — M59 event shapes
  (`fromCache`, `redirect_count`, `navigation`) unchanged.

## 4. Battery + regressions

Battery driver copied from `~/workspace/m58-logs-v/run-battery.sh`
to `~/workspace/m60-logs/run-battery.sh` with `L=` updated FIRST
to `~/workspace/m60-logs`; all runs `--no-fail-fast`. One
incident: the full-driver run was killed by SIGTERM at ~7.5 min
during the `nodefault` suite (no cargo processes left, no error
in the logs — the backgrounded session did not survive the
turn). The remaining suites were re-run individually, each in
the foreground with the turn kept alive until it finished; the
numbers below are from those runs (the `default` and `realtext`
logs are from the killed driver's completed suites).

| Suite | M60 | M59 baseline |
|---|---|---|
| default | **1082/0** | 1072/0 (+10) |
| real-text | **1102/0** | 1092/0 (+10) |
| no-default | **1082/0** | 1072/0 (+10) |
| stub (`veyra-js` no-default) | **45/0** | 45/0 |
| true no-default (`veyra-engine-api`) | **70 passed / 47 failed** (exit 101, expected) | 70/47 |
| paint | **38/0** | 38/0 |
| bidi (lib 35 + integration 21) | **56/0** | 46/0 (+10) |
| devtools (lib 5 + integration 101) | **106/0** | 106/0 |
| M11 style hash | ✓ (`0x6a9085a8656cf962`) | ✓ |
| M11 geometry hash | ✓ | ✓ |
| fuzz 2000/2000, seed 42 | **0 panics**, slowest 13,444 µs | 0 panics |

Every total is exactly +10 over M59 (the 10 new Gate 0 lib
tests) or unchanged — no other movement. The true-no-default
failure set was diffed by test name against M56's:
**identical, 47/47** (`~/workspace/m60-logs/true-nodefault-failed.txt`).

**Regression: 62/63.** The runner
(`~/workspace/m60-logs/run-regressions.sh`, copied from M59)
runs 62 scripts (20 Gate 1 + 30 Gate 2 + 9 BiDi Puppeteer +
3 extras): **61 pass, 1 fails — `playwright-wikipedia.mjs`
only** (`~/workspace/m60-logs/regressions.log`). The 2 raw BiDi
scripts are not matched by the runner's glob and were run
separately: `raw-network-bidi.mjs` (M59) green,
`raw-network-intercept-bidi.mjs` (M60 Gate 2) green — so 62
of 63 scripts pass, and the new intercept gate passes inside
the regression run itself. The one failure is proven
environmental, NOT an M60 regression (same script, same
failure mode as the parent's M59 run — see §5l): the live
Wikipedia fetch against the DEBUG binary with a 10 s timeout.
Proof: a 30 s-timeout copy against the RELEASE binary resolves
twice — **10,787 ms** and **7,280 ms** (M59: 8,206 ms),
`{"ok":true,"title":"Internet - Wikipedia","bodyChars":145615}`
(`~/workspace/m60-logs/reg-wikipedia-30s-release*.log`); plain
`curl` to the same URL takes 1.92 s total (TTFB 1.39 s). The
goto time varies 7.3–10.8 s run to run — the 10 s line cuts
through the distribution, and the second sample is FASTER than
M59's, so the pump adds no measurable overhead. The gate was
NOT weakened and 63/63 was NOT claimed.

## 5. Deviations from the plan (and why)

(a) **`page.route()` / `page.unroute()` DO NOT EXIST in
Puppeteer-core 25.16.0.** Verified by grep of the whole lib (no
`route(` / `unroute` anywhere; `Page.prototype` has neither;
`BidiPage.prototype` has only `setRequestInterception`,
`setDragInterception`, `isNetworkInterceptionEnabled`,
`isDragInterceptionEnabled`) and at runtime
(`page.route is: undefined` in the Step 0 probe). The real
interception API in 25.16.0 is `page.setRequestInterception(true)`
→ `addIntercept([BeforeRequestSent])`, plus `page.on('request',
handler)` with `request.continue({url, method, headers,
postData})` / `request.respond({status, headers, contentType,
body})` / `request.abort()` (`api/HTTPRequest.js`: `continue`:262,
`respond`:328, `abort`:373). Gate 1 steps 2–8 were rewritten to
this API; the underlying wire behaviour
(addIntercept/continueRequest/provideResponse/failRequest) is
identical to what the plan specified — only the driver-side API
surface differs. (M50's `page.route()` was Playwright-over-CDP,
not Puppeteer — no contradiction.) Two driver behaviours the
gate relies on, both read from source: `continue()` /
`respond()` / `abort()` WITHOUT a `priority` act IMMEDIATELY
(not via the resolution state), and the gate's handler must
explicitly decide EVERY blocked request (the default resolution
is `None` — `finalizeInterceptions` does nothing, so an
undecided blocked request HANGS). `verifyInterception()` throws
when interception is disabled, so the handler returns without
deciding in control mode (§5g).
(b) **The BiDi server needed a live-event pump — plan §2.1
alone cannot work.** `run_connection` only drained broadcast
events AFTER a command completes; `browsing_context_navigate`
awaits `actor.navigate(...)` directly. A paused navigate would
deadlock: the engine blocks in the hook, the navigate future
never resolves, the connection loop never reads the client's
`continueRequest`, and the `FetchPaused` event sits undrained.
Hold-and-replace in `drain_broadcast_events` is necessary but
NOT sufficient — the pump (`server.rs`, `pump_handle_text`,
mirroring the CDP server's `await_with_live_events`) is
REQUIRED. Pumping ALL commands (not just navigating ones)
preserves today's ordering exactly for non-pause events — the
only behavioural changes are the live blocked event + inline
decisions.
(c) **The blocked `beforeRequestSent` is sent REGARDLESS of the
`network` subscription** (deviation from plan §2.4). Gating it
could hang the engine thread forever with no fail-open until
session end (a client that adds an intercept without
subscribing would never learn of the pause). It is a
must-deliver control message; normal/unblocked events stay
gated as in M59. Puppeteer always subscribes to network events,
so this is belt-and-braces for raw clients. Pinned by the
Gate 0 test `blocked_event_sent_without_subscription`.
(d) **Memory-served traversals do NOT consult the hook but DO
emit the document triplet.** The plan said "believed not to"
consult the hook — the hook half is right (stored HTML is
served directly, `traverse_to_stored`, `lib.rs:3333`), but the
triplet (`record_document_from_memory`) IS emitted via the live
milestone when a navigation hook is installed, so a
`beforeRequestSent` IS emitted with NO pause following. The
held-flush case is real, not hypothetical. (Subresources of a
traversed-to page DO go through `fetch_many_logged` / hook.)
(e) **Per-session state lives on `Session` via `SessionStore`
interior mutability** (plan said per-connection forwarder
state, NOT `ServerState` — isolation is preserved by
session-id keying, but the borrow structure of the pump
requires it: the dispatch future borrows the live session
mutably for its whole lifetime, so the pump works from a cloned
session id and the hold/pending maps must be reachable without
that borrow). `matching_intercept_ids`, `rearm_session`,
`resolve_session_intercepts`, `take_held` all go through
`SessionStore::with_session`.
(f) **`get_target` returns `Option<Option<TargetInfo>>` — the
first implementation checked only `.is_none()`.** That catches
engine-gone but NOT target-not-found, so an unknown context
would have been armed silently. Fixed (match on both levels)
before any gate ran; caught by the Gate 0 validation test
(`add_intercept_validation`, unknown context → `no such
browsing context`).
(g) **Gate 1 test bugs fixed during the gates (implementation
correct every time):** the handler called `req.continue()` in
control mode — `verifyInterception()` throws when interception
is disabled (handler now returns early when `mode ===
'control'`); `getComputedStyle().backgroundColor` / `.color`
camelCase accessors do not exist in Veyra (the camelCase set
is small — `display`, `visibility`, `opacity`, …) — the gate
uses `getPropertyValue('background-color' / 'color')`, which
returns the specified hex (`#123456`, `#ff0000`, `#0000ff`),
verified by a probe script first; `currentSrc` does not exist
in Veyra — replaced with a `naturalWidth` check; Gate 2's
`eq()` on arrays uses `===` (never true) — replaced with a
`JSON.stringify` comparison.
(h) **Step 0 probe** (`~/workspace/m60-logs/step0-probe.log`,
run after a full `cargo build --offline`): `session.new` →
success, `browsingContext.create` → context 2, `session
.subscribe network` → success, all five methods →
`unknown method: network.<method>`; Puppeteer
`setRequestInterception(true)` threw `Protocol error
(network.addIntercept): unknown method`. The gap was exactly
as planned — plus deviation (a), which the probe exposed.
(i) **`bidi_request` still hardcodes method `"GET"` for
`responseStarted` / `responseCompleted` / `fetchError`** (the
M59 parent finding): the engine's `ResponseReceived` /
`LoadingFinished` / `LoadingFailed` variants carry no method.
Honest while every Veyra request is a GET; the method must be
threaded through those variants the day a POST exists (§6).
(j) **Two `Utf8Bytes` fixes in `server.rs`**: this
tokio-tungstenite version's `Message::Text` carries `Utf8Bytes`,
not `String` — the replay queue and the buffered push convert
with `.to_string()`.
(k) **No engine change was needed** (plan §2.2's expectation
held): `navigate_network_impl` rejects non-http(s) schemes
before the hook consultation (`UnsupportedScheme` — a document
`data:` URL never pauses); document RWS is fired live before
the hook when intercepted+live (`lib.rs:2919-2935`); subresource
RWS is pre-recorded per `req-N` id and the milestone fired live
before `fetch_many_with_hook` consults the hook per entry;
`data:` gets an id but NO started event and is never paused;
`start_preload` returns early when a hook is installed (M50) —
no preload warming bypasses pauses; redirects after a continue
are NOT re-paused (M50 deviation).
(l) **The wikipedia regression failure is environmental**
(§4): release 30 s-timeout copies resolve in 10,787 ms and
7,280 ms (M59: 8,206 ms) against a 10 s line that cuts through
a 7.3–10.8 s distribution; `curl` 1.92 s. The gate was NOT
weakened and 63/63 was NOT claimed.

## 6. Follow-ups (not done, need a pick or a later milestone)

- **`network.continueResponse` / `responseStarted` phase
  interception** (plan §6, Tier 2): Puppeteer 25.16.0 never
  sends `continueResponse`; needs a second pause point after
  the response headers arrive.
- **`network.continueWithAuth` / `authRequired` phase /
  `page.authenticate()`** (plan §6, Tier 2): the engine has no
  401/407 challenge surfacing — a 401 is just a document
  response today; `addIntercept` with `AuthRequired` errors
  honestly.
- **`network.setCacheDisabled` (BiDi)** (plan §6): CDP already
  has it per-tab (M50); no BiDi equivalent yet.
- **`browserContext.route()` fan-out** (plan §6, M50
  follow-up): per-context intercepts only; Puppeteer's context
  route is a separate milestone.
- **`network.getData` for `dataType: "request"`** (M59
  follow-up): no POST bodies exist to capture; needs POST-body
  capture in `emit_started` first.
- **Real request headers in `beforeRequestSent`** (M59
  follow-up): `headers: []` stays — the engine emits
  `headers: vec![]` for every request today; threading from the
  HTTP client is needed.
- **Thread the request method through the
  `ResponseReceived` / `LoadingFinished` / `LoadingFailed`
  variants** (M59 parent finding, §5i): `bidi_request`
  hardcodes `"GET"` for response/error events.
- **Auto-arming for tabs created after `addIntercept`**: Tier 1
  snapshots the live targets at add time; a tab created later
  is NOT armed. Needs a hook in the target-creation path.
- **Idle-drain limitation (pre-existing, NOT fixed in M60)**:
  broadcast events only drain around commands; a pause from a
  client-idle navigation (e.g. a page-side timer navigation)
  needs a command to trigger the drain. The pump only runs while
  a command is in flight — a background drain task is the fix,
  and it changes the event-ordering guarantees, so it is its own
  milestone, not a drive-by.
- **`network.addDataCollector`** (M59 §5m): still only
  tolerated, not implemented.

## 7. Parent verification (written by the parent, 2026-11-10 ~20:05 WIB)

The builder's report was NOT taken on trust. The parent rebuilt
(debug + release, both exit 0, no recompile — the binaries already
matched the source), read the new code, and re-ran every gate and
the full battery from its own logs (`~/workspace/m60-logs-v/`).

**Code read:** `server.rs:303-470` (`run_connection`, replay queue),
`:577-711` (`pump_handle_text`), `dispatch.rs:289-380`
(`resolve_session_intercepts`, `matching_intercept_ids`,
`rearm_session`), `:2528-2620` (the `FetchPaused` arm),
`:2830-3080` (`bidi_before_request_sent`, `take_held_raw` /
`take_held`, the hold + flush branches), `:3179-3300`
(`network_add_intercept`, incl. the double-`Option` `get_target`
match), `:3391-3500` (`network_decision_inner`), `session.rs:28-72`
(the `Intercept` / `intercepts` / `armed_targets` / `held` /
`pending` fields). The pump is real and reads correctly: biased
select over the dispatch future / broadcast events / socket /
shutdown; blocked `beforeRequestSent` sent live, everything else
deferred (response-first ordering preserved); decision commands
answered inline via the shared `dispatch_network_decision`
handler; client-close and shutdown fail open via
`resolve_session_intercepts` before the session ends.

**Parent's own numbers — every one matches the builder's exactly:**
Gate 0 BiDi lib **35/35**; Gate 1 `puppeteer-network-intercept-bidi.mjs`
**ALL STEPS OK, 28 OK assertions** (parent grep-confirmed the
headlines in its own log: `step2-fulfilled-css-applied`,
`step3-img-is-B-bytes` + `step3-img-is-not-A-bytes`,
`step4-header-override-echoed`, `step5-err-aborted`,
`step5-script-never-ran`, `step6-request-count-equals-control`);
Gate 2 `raw-network-intercept-bidi.mjs` **ALL STEPS OK, 54 OK
assertions**; Gate 3 CDP `playwright-intercept` / `cdp-intercept` /
`playwright-network` / `cdp-network` all `{"ok":true}`, M59
`raw-network-bidi` + `puppeteer-network-bidi` green; regression
**61/62 in the runner, only `playwright-wikipedia.mjs` failing**
(+ both raw scripts green separately); battery **default 1082/0,
real-text 1102/0, no-default 1082/0, stub 45/0, paint 38/0, bidi
56/0 (lib 35 + integration 21), devtools 106/0, M11 style ✓ /
geometry ✓, fuzz 2000/2000, 0 panics (slowest 21,677 µs),
true-no-default 70/47 (exit 101, expected)**. The parent's
true-no-default failure set was diffed by test name against
M59's: **identical, 47/47**.

**Wikipedia, re-proven environmental by the parent (not a
regression):** the debug run fails `page.goto: Timeout 10000ms
exceeded`; a 30 s-timeout copy against the RELEASE binary
resolves in **7,162 ms** (`{"ok":true,"title":"Internet -
Wikipedia","bodyChars":145615}`) — the fastest sample yet (M59:
8,206 ms; builder: 10,787 ms / 7,280 ms), so the pump adds no
measurable overhead; plain `curl` to the same URL takes 2.35 s
total, TTFB 1.67 s. The 10 s line cuts through a 7–11 s
distribution on a slow-network day. The gate was NOT weakened
and 63/63 was NOT claimed.

**Deviations — all accepted, with two corrections to the record:**

(a) **`page.route()` does not exist in Puppeteer-core 25.16.0 —
the plan's premise was wrong, and the error is the parent's.**
The parent's audit assumed `page.route()` from the M50
Playwright precedent without checking Puppeteer 25.16.0. The
parent verified the builder's claim independently: no `route(` /
`unroute` anywhere in `api/Page.js` or `bidi/Page.js`, version
25.16.0 confirmed. The real API is
`page.setRequestInterception(true)` + `page.on('request',
handler)` with `request.continue()` / `request.respond()` /
`request.abort()`. The milestone's headline is therefore
RESTATED: BiDi network interception is GREEN — `addIntercept` /
`continueRequest` / `provideResponse` / `failRequest` over the
wire, exercised through Puppeteer's real interception API — but
**`page.route()` itself was never tested and does not exist in
this Puppeteer version**. The wire behaviour is identical to
what the plan specified; only the driver-side API name differs.
Anything downstream that says "page.route() works over BiDi"
must be corrected to the `setRequestInterception` form.

(b) **The pump is required, not optional — accepted.** The
parent verified the deadlock from the code: `dispatch.rs:1485`
awaits `state.actor.navigate(...)` directly, and the old
`run_connection` drained broadcast events only after a command's
response. A paused navigate never resolves until the client
answers a pause it never sees. Plan §2.1's hold-and-replace
alone cannot work; the pump is the fix, and it mirrors the CDP
server's `await_with_live_events` shape. The only behavioural
changes are the live blocked event + inline decisions.

(c) **Blocked event sent regardless of subscription — accepted.**
It is a must-deliver control message: gating it could hang the
engine thread until session end. Normal events stay gated as in
M59. Pinned by the Gate 0 test.

(d) **Memory traversals — confirmed real, not hypothetical.**
The triplet IS emitted with no pause following; the held-flush
path covers it.

(e) **Per-session state via `SessionStore` — accepted.** The
plan said forwarder-local; the pump's borrow structure (the
dispatch future borrows the live session mutably) requires the
state to be reachable by session id. Isolation is preserved by
session-id keying — one connection is one session.

(f) **`get_target` double-`Option` — fixed before any gate ran,**
caught by the Gate 0 validation test. No action.

(g) **Gate 1 test fixes only** — implementation correct every
time (control-mode handler early-return, `getPropertyValue`
instead of camelCase accessors, `naturalWidth` instead of
`currentSrc`, Gate 2 array comparison).

(h) **Step 0 probe** — the gap was exactly as planned, plus
deviation (a), which the probe exposed.

(i) **`bidi_request` still hardcodes `"GET"`** (M59 parent
finding) — unchanged, still open (§6).

(j) **`Utf8Bytes` fixes** — mechanical, tokio-tungstenite
version shape.

(k) **No engine change — confirmed.** The hook, the refcount
arming, and the pause coverage (http(s) only, never `data:`)
are all M50's, reused verbatim.

(l) **Wikipedia environmental** — re-proven above by the parent.

**Parent findings (new, recorded here):**

1. **Stale comment in the hold branch.** `dispatch.rs` says "A
   redirect hop's RWS (same id, `redirectCount` 1) is never
   held" — but the hold branch has no `redirect_count` guard, so
   the hop's RWS IS held and flushed on its response event. The
   behaviour is correct (Puppeteer ignores `redirectCount > 0`,
   Gate 2 asserts one blocked event per request), the comment is
   wrong. One-line comment fix, left as a named follow-up — the
   parent did not touch the verified tree for it.
2. **Multi-session auto-continue race (edge case, named
   follow-up).** When two sessions are connected and only one
   has a matching intercept, the non-matching session's forwarder
   auto-continues the pause immediately. If it wins the race
   against the matching session's conversion, the matching
   session's blocked event becomes unanswerable (first-send-wins
   on the decision channel; its decision send is ignored). Same
   shape as CDP's multi-session pause forwarding; single-session
   (the Puppeteer norm) is unaffected.
3. **Eval §5b wording.** "The message is still
   dispatched/replayed through the normal path" is muddy: the
   pump answers decisions inline and does NOT replay them
   (replaying would double-decide). What is true is that the
   handler is shared, so reply shapes match the normal path.
   The code is right; the sentence is not.
4. **Regression arithmetic.** The eval says "62 of 63". The
   parent's count: the runner covers 62 scripts (61 pass + 1
   wikipedia fail) and the 2 raw scripts run separately, both
   green — 63 passing of 64 total (the M59 raw script is the
   64th; M59's own total was 61 glob + 1 raw). The substance is
   unchanged: everything passes except the environmental
   wikipedia failure.
5. **The plan's §1 driver evidence was wrong about
   `page.route()`** (see (a) above) — the parent's audit error,
   owned here, not the builder's.

**M60 is DONE.** The next milestone waits on El's call.
