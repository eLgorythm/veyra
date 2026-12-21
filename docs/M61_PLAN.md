# M61 — BiDi response-phase interception (`network.continueResponse` / `responseStarted`)

Status: **IN PROGRESS** (plan written 2026-11-10 ~20:20 WIB; builder not yet spawned)

## Goal

`network.addIntercept` with the `responseStarted` phase works end to
end: the client sees a blocked `network.responseStarted`
(`isBlocked: true` + `intercepts`), and answers with
`network.continueResponse` (optional status / header overrides),
`network.provideResponse` (full body replacement), or
`network.failRequest` (abort). The direct continuation of M60, which
closed the `beforeRequestSent` phase; the response phase is the Tier 2
item M60 left open.

## §0 — Step 0 probe (run FIRST, log it)

Before touching code, prove the gap from the running server:

1. Start `veyra bidi`, connect a raw WebSocket client, `session.new` →
   `browsingContext.create` → `session.subscribe` to `network` →
   `network.addIntercept {phases: ["responseStarted"], contexts: [id]}`.
2. Expected pre-M61: `invalid argument` naming the phase (M60's honest
   rejection — the phase is known, just unsupported).
3. `network.continueResponse {request: "req-1"}` → `unknown method:
   network.continueResponse` (no such arm in the dispatch match).
4. Puppeteer probe: `page.setRequestInterception(true)` still works
   (M60); there is no Puppeteer API that sends `continueResponse`
   (see §1) — record that explicitly.

Log the probe under `~/workspace/m61-logs/step0-probe.log`.

## §1 — What the driver actually needs (parent-verified, Puppeteer-core 25.16.0)

**Puppeteer 25.16.0 NEVER sends `continueResponse` and never adds a
`responseStarted` intercept.** Verified by grep of the whole lib:
the only `responseStarted` reference is a listener in
`bidi/core/Request.js:129` (it stores `this.#response = event.response`
and emits `'response'` — it does NOT check `isBlocked` and has NO
path to answer a blocked responseStarted; compare the
`network.authRequired` handler just above it, which DOES check
`!event.isBlocked` and emits `'authenticate'`). A blocked
`responseStarted` would be swallowed by Puppeteer: `#response` is
set, `'response'` fires, and the navigate stalls waiting for a
`responseCompleted` that never comes while paused. There is no
`continueResponse` string anywhere in the BiDi code.

Consequences for the gates (§5):

- **Gate 2 (raw BiDi) is the PRIMARY gate for `continueResponse`.**
  Puppeteer cannot drive it — no high-level API exists.
- **Gate 1 (Puppeteer) uses the low-level session API:**
  `browser.session.send('network.addIntercept', …)` /
  `session.send('network.continueResponse', …)` on Puppeteer's own
  BiDi session, plus `page.on('response')` / `page.on('requestfailed')`
  for the observable flow. It proves the surface works over a real
  Puppeteer connection and that request-phase interception still works
  alongside it — it does NOT prove a high-level Puppeteer API, because
  none exists.
- The milestone's value is the raw-BiDi spec surface (completeness)
  + future driver support. Say so plainly in the report; do not claim
  a Puppeteer `page.route()`-style flow.

The spec shape the builder must verify (W3C WebDriver BiDi,
`network` module — read it, do not guess): `network.continueResponse
{request, statusCode?, reasonPhrase?, headers?, credentials?}` →
`{}`. `network.provideResponse` and `network.failRequest` are valid
answers to a response-phase pause as well as a request-phase one.
`network.continueRequest` is valid ONLY for a `beforeRequestSent`
pause; `network.continueResponse` ONLY for a `responseStarted` pause.

## §2 — Design

### §2.1 Where the pause lives: a consumption gate, not a streaming pause

The engine's HTTP client returns a COMPLETE `HttpResponse` (headers +
body already read) — `navigate_network_impl` (`lib.rs:2906`) calls
`client.fetch_raw*` and then reads `resp.text_lossy()`; the loader's
batch fetch (`loader.rs:658`, `client.fetch_many(&batch)`) likewise
returns whole responses. Splitting the client into headers-then-body
streaming is out of scope (Tier 2). **M61's pause gates CONSUMPTION,
not the wire:** the bytes are already downloaded; the page does not
see them until the decision. That is the observable Chrome semantics
(the renderer gets nothing until the response-stage decision), and
the plan states the distinction honestly rather than hiding it.

Insertion points (both must land — document AND subresources):

- **Document:** in `navigate_network_impl`, immediately after
  `let resp = match resp { Ok(resp) => resp, Err(e) => … }`
  (lib.rs ~3035) and BEFORE `self.last_http_status`, the MIME gate,
  and any `record_document_*` call. The pause happens before the
  response is recorded, so the record (and the `ResponseReceived` /
  `LoadingFinished` it emits — `network.rs:807`, `record_document_response`
  stores status/headers/body and calls `emit_rest`) carries the
  POST-decision response. That is load-bearing for the gates:
  `responseCompleted` shows the OVERRIDDEN status/headers.
  The pause applies to cached responses too (they are full
  `HttpResponse`s), to request-phase `Fulfill` synthetics (a
  synthetic response can still be overridden at response phase),
  and before the MIME gate (a `continueResponse` content-type
  override can change the gate outcome — Gate 2 asserts this).
  `Err(e)` (no response received) never pauses — there is nothing
  to intercept.
- **Subresources:** in `fetch_many_with_hook` phase 3
  (`loader.rs:658` onward), after the batch results are reassembled
  and BEFORE the per-entry match arm (`Ok(resp) if resp.status >= 400`
  → error; `Ok(resp)` → `finish(req, resp)`). Consult per entry, in
  document order (the finish loop's order), for every `Ok(resp)` of
  any status — a 404 IS a response with headers. `Err(net_err)` never
  pauses. The overridden response flows into `finish()` → the
  `LoadedResource` → `record_loaded` → RR/LF with overrides.
  `data:` URLs never pause (phase 1 inlines them, no HTTP response
  exists). Redirect hops never pause individually: the client follows
  redirects internally, so only the FINAL response per request is
  visible to the pause (same rule as M59's one-`responseCompleted`-
  per-request).

### §2.2 One hook, consulted twice; the server decides

The engine cannot know which phases are armed — the hook is opaque.
So the response hook is consulted **whenever any interception hook is
installed** (same `intercepted` flag as the request phase), and the
CLOSURE / SERVER decides whether to pause:

- The hook query must distinguish phases. The request-phase query is
  `InterceptQuery { url, method, headers, resource_type,
  network_request_id }` (`intercept.rs`). The response-phase query
  needs the response: status + headers (+ url / resource_type /
  network_request_id, same ids). Prescribed: extend the query with a
  phase discriminator + an optional response payload, OR a second
  query type — the builder picks the shape and records it. The
  response query must NOT reuse the request headers as response
  headers (different things).
- The decision type must distinguish phases too. At response phase,
  `url` / `method` / `post_data` are meaningless; status / header
  overrides are the point. Prescribed: a response-phase decision
  shape (e.g. a new `InterceptDecision::ContinueResponse { status:
  Option<u16>, headers: Option<Vec<(String, String)>> }` variant, or
  a separate enum — builder picks). `Fulfill` and `Fail` are shared
  across phases. A `ContinueResponse` returned at request phase (or
  a request-phase `Continue` at response phase) is a programming
  error — the dispatch layer must reject the mismatched command
  BEFORE it reaches the engine (§2.4).
- The actor's hook closure sends a NEW `TargetEvent` variant for the
  response pause (prescribed: a new variant, NOT an overloaded
  `FetchPaused` — the CDP forwarding for `FetchPaused` is
  request-stage and must not change). Suggested fields:
  `target_id, url, method, resource_type, network_request_id,
  status: u16, headers: Vec<(String, String)>, decision_tx`. The
  closure sends it whenever the response hook is consulted AND a
  response-phase intercept matches on the BiDi side; when nothing
  matches it returns `Continue` synchronously (no event, no block).
  How the closure knows what matches: mirror the request-phase
  shape — the closure sends the pause and the SERVER auto-continues
  when no session matches (see §2.3). The builder verifies the
  closure's access to the matching state and records the exact
  mechanism.
- **CDP must not hang.** Each server process runs its OWN actor /
  engine, so a BiDi-process pause never reaches the CDP server. But
  the CDP process's engine ALSO consults the response hook when CDP
  interception is armed (`Fetch.enable`). The CDP server therefore
  gains a small arm for the response-pause event that IMMEDIATELY
  resolves it to Continue (no event emitted, no response-stage
  support in CDP — same auto-continue shape as its `FetchPaused`
  no-receiving-session path). Gate 3 pins CDP behaviour unchanged.

### §2.3 BiDi server: accept the phase, build the blocked event, suppress the echo

- `network.addIntercept` accepts `responseStarted` (M60's honest
  rejection for that phase is REMOVED — keep it for `authRequired`
  and any other unknown phase). `rearm_session` already unions ALL
  of a session's intercepts' targets regardless of phase, so a
  response-only intercept arms the hook — verify this by reading,
  do not re-implement arming.
- The response-pause conversion builds the blocked
  `network.responseStarted` from the PAUSE's response data (status,
  headers, url, request id, navigation = loader id for Document /
  null otherwise, `redirectCount` — the pause carries the final
  hop's count, which is the request's current count; `timestamp` =
  the pause time). `isBlocked: true`, `intercepts: [matching
  response-phase intercept ids]`. The pause ALSO populates
  `network_targets` (request id → tab id) exactly like
  `network_bidi_events` does — `network.getData` routing must work
  for a response-paused request.
- **No hold-and-replace for the response phase.** The pause IS the
  blocked `responseStarted` (the engine has not emitted the
  `ResponseReceived` yet — it comes after the decision). The
  conversion of the LATER `ResponseReceived` for that request id
  must be SUPPRESSED (the blocked event already went out; a second,
  unblocked `responseStarted` would double-emit). Prescribed:
  a per-session set of request ids whose blocked `responseStarted`
  was sent, consumed when the `ResponseReceived` conversion for
  that id runs; also cleaned up on the `LoadingFailed` path (a
  `failRequest` decision produces `LoadingFailed`, not RR — the
  `fetchError` MUST still be emitted, only the `responseStarted`
  suppression applies) and on session end / `resolve_session_intercepts`.
  The `network_targets` population and the `take_held` flush in the
  RR branch are unaffected (a request-phase-held `beforeRequestSent`
  is already taken by then, or was never held — see below).
- Interaction with the M60 hold (read this carefully):
  - Request-phase-only intercept: RWS held → request pause takes it
    → fetch → RR flush finds nothing held. Unchanged.
  - Response-phase-only intercept: `matching_intercept_ids`
    (beforeRequestSent-only) is empty, so the RWS is emitted
    immediately, never held. The response pause is the only blocked
    event. Correct order: `beforeRequestSent` (unblocked) →
    `responseStarted` (blocked) → `responseCompleted`.
  - BOTH phases on the same target: RWS held → request pause →
    decision → fetch → response pause → decision → RR (suppressed)
    → LF (`responseCompleted`, overridden response). The RR branch's
    `take_held` finds nothing (already taken). Correct.
- The blocked `responseStarted` is sent REGARDLESS of the `network`
  subscription (same must-deliver rule as M60's blocked
  `beforeRequestSent`) and LIVE by the pump (§2.5).
- `matching_intercept_ids` needs a phase-aware sibling (filter
  `responseStarted` + target coverage). A pause with no matching
  intercept on the converting session auto-continues immediately
  without emitting a blocked event (same as M60's `FetchPaused` arm).
- The pending table records the pause PHASE per request id (new
  field). The decision handler validates the phase BEFORE the
  pending lookup (same order as M60: `invalid argument` beats an
  unknown id).

### §2.4 The decision commands at response phase

- `network.continueResponse {request, statusCode?, reasonPhrase?,
  headers?, credentials?}`: `request` required. `statusCode` when
  present must be in range (0 / >999 → `invalid argument`, mirror
  M60's `provideResponse` rule). `reasonPhrase` accepted and IGNORED
  (the engine derives `statusText` from the code — same rule as
  everywhere else). `headers` decoded exactly as M60's
  `parse_bidi_headers` (array of `{name, value: {type, value}}`).
  `credentials` present and non-empty → `invalid argument` (Veyra
  has no auth — mirror M60's `cookies` rule). Absent status/headers
  = plain continue. Valid ONLY for a response-phase pause — on a
  request-phase pause → error (builder picks the code from the spec
  / M60's error taxonomy and records it; recommendation:
  `invalid argument` naming the mismatch).
- `network.provideResponse` at response phase: valid (full body
  replacement — the body flows into the record + `getData`).
  `statusCode` still required.
- `network.failRequest` at response phase: valid → `Fail {
  "Aborted" }` → `net::ERR_ABORTED` (same as M60).
- `network.continueRequest` at response phase: INVALID (the request
  already went out) → error, same treatment as `continueResponse`
  at request phase.
- All three M60 commands keep working at request phase unchanged.
  Unknown request id → `no such request` with the verbatim message
  `No resource with given identifier found` (M59/M60).
- The pump's `is_network_decision` (`server.rs:548`) MUST add
  `"network.continueResponse"` — otherwise a decision sent while a
  navigate is in flight is buffered instead of answered inline, and
  the navigate deadlocks (the M60 pump lesson). The pump's
  live-send condition (`method == "network.beforeRequestSent" &&
  isBlocked`) must extend to `network.responseStarted` blocked
  events.

### §2.5 What must NOT change

- CDP `Fetch` request-phase behaviour: Gate 3 runs
  `playwright-intercept` + `cdp-intercept` unmodified. The CDP
  server's only addition is the response-pause auto-continue arm
  (§2.2) — it emits nothing.
- M59/M60 network events: `puppeteer-network-bidi`,
  `raw-network-bidi`, `puppeteer-network-intercept-bidi`,
  `raw-network-intercept-bidi` stay green unmodified — including
  the `fromCache` / `redirect_count` / `navigation` semantics and
  the M60 duplicate-event invariant (request-phase count unchanged).
- The `network.getData` `dataType: "request"` follow-up stays OUT
  (no POST bodies exist). Real request headers in
  `beforeRequestSent` stays OUT (`headers: []`).

## §3 — Files to touch (expected)

- `crates/veyra-resource/src/intercept.rs` — phase-discriminated
  query + response-phase decision shape (§2.2). `loader.rs` phase 3
  — the per-entry response hook consultation (§2.1).
- `crates/veyra-engine-api/src/lib.rs` — `navigate_network_impl`:
  the response hook consultation after fetch, before record/MIME
  gate (§2.1). `network.rs` — read-only expected (the record
  already carries the post-decision response).
- `crates/veyra-devtools/src/actor.rs` — the hook closure: send the
  new response-pause event when a response-phase intercept matches,
  else return Continue synchronously. `server.rs` — the
  response-pause auto-continue arm (CDP emits nothing).
- `crates/veyra-bidi/src/dispatch.rs` — `network.addIntercept`
  accepts `responseStarted`; the response-pause conversion arm;
  the RR-suppression set; the phase-aware matching + pending phase
  field; the four decision commands' phase validation.
- `crates/veyra-bidi/src/server.rs` — `is_network_decision` +
  pump live-send for blocked `responseStarted`.
- `crates/veyra-bidi/src/session.rs` — the pending phase field +
  the RR-suppression set (per session, via `SessionStore`).
- `crates/veyra-bidi/src/protocol.rs` — only if a new error code is
  needed (expected: none — reuse `invalid argument` /
  `no such request`).
- New tests: `crates/veyra-bidi/tests/` (lib) + two new gate scripts
  (§5). Follow the M59/M60 test layout.

## §4 — Out of scope (Tier 2, named follow-ups)

- Streaming response pause (headers → pause → body read). M61 is a
  consumption gate: the full response is in memory before the pause.
- CDP `Fetch` response-stage support (`requestPaused` at response
  stage, `Fetch.continueRequest` at response stage). CDP only gets
  the auto-continue arm.
- `network.continueWithAuth` / `authRequired` (M60 Tier 2, unchanged).
- `network.setCacheDisabled` (BiDi), `browserContext.route()` fan-out,
  `network.getData` for `dataType: "request"`, real request headers
  in `beforeRequestSent`, threading the method through
  `ResponseReceived` / `LoadingFinished` / `LoadingFailed` (M59
  parent finding — `bidi_request` still hardcodes `"GET"`).
- JS `fetch()` interception (both phases — it uses plain
  `fetch_many`, not `_with_hook`; pre-existing M50 limitation).
- Auto-arming for tabs created after `addIntercept` (M60 Tier 1
  limitation, unchanged). The idle-drain limitation (M60 §6).
- Redirect-hop response pauses (only the final response pauses).

## §5 — Gates

Run gates SEQUENTIALLY. `cargo build --offline` (debug + release)
before any gate — the binary is the gate precondition (M59 lesson).

- **Gate 0 (Rust):** BiDi lib tests — `addIntercept` accepts
  `responseStarted` (+ mixed phases on one intercept), rejects
  `authRequired` still; `continueResponse` validation (missing
  request, bad status range, malformed headers, non-empty
  credentials, wrong-phase decisions → error, unknown request →
  `no such request` verbatim); response-phase decision mapping
  (status/headers overrides applied, `provideResponse` /
  `failRequest` valid at response phase, `continueRequest` invalid
  at response phase); the RR-suppression set (blocked
  `responseStarted` sent once; the later RR emits no second one;
  `LoadingFailed` still emits `fetchError`); `is_network_decision`
  includes `continueResponse`. Engine tests: none new expected
  unless the hook path changes. Target: all new tests green;
  existing suites unchanged.
- **Gate 1 (`crates/veyra-bidi/tests/client/puppeteer-network-response-bidi.mjs`,
  NEW):** real Puppeteer over BiDi, fixture server, driven through
  the low-level session API (`browser.session.send(...)` — there is
  NO high-level API for this; §1). Steps:
  1. Control (no intercept): page loads doc + css + js + img;
     `page.on('response')` fires for each with the fixture status.
  2. Raw `addIntercept {phases: ["responseStarted"]}` on the
     session → navigate → the session's `network.responseStarted`
     event arrives with `isBlocked: true` → answer with
     `continueResponse` plain → page loads normally.
  3. `continueResponse {statusCode: 404}` on the CSS → the
     stylesheet is NOT applied (computed style is the default).
  4. Fixture route serving 404 + a valid CSS body →
     `continueResponse {statusCode: 200}` → the stylesheet IS
     applied. (The status override is observable through the page.)
  5. `provideResponse` at response phase (status 200, body = the
     alt stylesheet) → the alt style applies.
  6. `failRequest` at response phase on the script →
     `requestfailed` with `net::ERR_ABORTED`, page still loads.
  7. Mixed phases: `setRequestInterception(true)` (request phase,
     M60) + a raw `responseStarted` intercept on the same session →
     both pauses fire in order for one navigation
     (`beforeRequestSent` blocked, then `responseStarted` blocked),
     both answered, page loads.
  8. `removeIntercept` → next navigation has zero blocked events.
- **Gate 2 (`crates/veyra-bidi/tests/client/raw-network-response-bidi.mjs`,
  NEW):** raw WebSocket BiDi, no Puppeteer. Steps: `session.new` →
  `browsingContext.create` → subscribe `network` → `addIntercept
  {phases: ["responseStarted"], contexts: [id]}` → `{intercept}`;
  navigate a fixture with doc + css + js + img → EXACTLY ONE
  blocked `responseStarted` per request, each field-for-field
  (`isBlocked: true`, `intercepts: [intercept]`, original status +
  headers, `navigation` = loader id for the document / null for
  subresources, `redirectCount: 0`), and exactly ONE
  `beforeRequestSent` per request, all UNBLOCKED; `continueResponse`
  plain → `responseCompleted` shows the original status;
  `continueResponse {statusCode: 418, headers: [{name:
  "x-override", value: {type: "string", value: "yes"}}]}` →
  `responseCompleted` shows status 418 + the header;
  `continueResponse` with a `content-type: text/html` override on a
  `text/plain` HTML-body fixture → the page loads as a document
  (the MIME gate sees the override); `provideResponse` → `getData`
  reads the replaced body; `failRequest` → exactly one `fetchError`
  with `ERR_ABORTED`; `continueRequest` on a response-phase pause
  → error; `continueResponse` on a request-phase pause (add a
  `beforeRequestSent` intercept, answer its pause with
  `continueResponse`) → error; unknown request id on
  `continueResponse` → `no such request` verbatim; `removeIntercept`
  → next navigation has zero blocked events; `addIntercept` with
  BOTH phases → both pauses fire in order per request.
- **Gate 3 (CDP + M59/M60 BiDi, unmodified):**
  `playwright-intercept` + `cdp-intercept` + `playwright-network` +
  `cdp-network` all `{"ok":true}`; M59 `puppeteer-network-bidi` +
  `raw-network-bidi` + M60 `puppeteer-network-intercept-bidi` +
  `raw-network-intercept-bidi` all steps OK.
- **Regression:** the full suite (20 Gate 1 + 30 Gate 2 + BiDi 10 +
  3 extras + 2 raw scripts run separately). Every script green
  except possibly the known environmental `playwright-wikipedia`
  flake (prove it the M59/M60 way: release 30 s-timeout copy +
  `curl`; never weaken the gate, never claim 63/63 when it fails).
- **Battery / M11 / fuzz / true-no-default:** as every milestone —
  default, real-text, no-default, stub, paint, bidi, devtools counts;
  M11 style + geometry hashes unchanged
  (`0x6a9085a8656cf962` / `0xcb0928bc735737b3`,
  `0x4ce347036db9a169` / `0x4b8561e050956a0d` /
  `0x8c6fc9f7a14434c7` / `0xbe223f555cf2551a` /
  `0xd91d7e71817466e3` / `0x096f805fbe8b3dbc`); fuzz 2000/2000,
  0 panics; true-no-default 70/47 with the failure set byte-identical
  to M56's. Battery runs use `--no-fail-fast`; copy
  `~/workspace/m58-logs-v/run-battery.sh` to
  `~/workspace/m61-logs-v/` and update its hardcoded `L=` FIRST.
  Logs outside /tmp. The parent's verification dir is
  `~/workspace/m61-logs-v/`; the builder's is `~/workspace/m61-logs/`.

## §6 — Eval doc

Write `docs/NETWORK_RESPONSE_BIDI_EVALUATION.md` with §§1–6 (scope,
design, driver evidence, gates with measured numbers, deviations).
§7 is the parent's independent verification — the builder does NOT
write it.

## References (read before building)

- `docs/M60_PLAN.md` + `docs/NETWORK_INTERCEPT_BIDI_EVALUATION.md`
  (M60 — the request-phase mechanism, the pump, hold-and-replace,
  and the `page.route()` correction; M61 extends it, it does not
  redo it) and `docs/INTERCEPTION_EVALUATION.md` (M50 — the engine
  hook) and `docs/NETWORK_BIDI_EVALUATION.md` (M59 — event conversion).
- `crates/veyra-engine-api/src/lib.rs:2906-3136`
  (`navigate_network_impl` — the document insertion point),
  `crates/veyra-resource/src/loader.rs:508-730`
  (`fetch_many_with_hook` phases 1–3), `lib.rs:3527-3620`
  (`fetch_many_logged`).
- `crates/veyra-engine-api/src/network.rs:807-870`
  (`record_document_response` / `record_document_body` — the record
  carries the post-decision response), `:998` (`record_loaded`).
- `crates/veyra-devtools/src/actor.rs:130-154` (`FetchPaused`),
  `:707` (`set_interception_enabled`), `:2280-2324` (hook install),
  `crates/veyra-devtools/src/server.rs:4756` (`FetchPaused`
  forwarding), `:1191-1290` (Fetch command handlers).
- `crates/veyra-bidi/src/dispatch.rs:289-380` (`resolve_session_intercepts`,
  `matching_intercept_ids`, `rearm_session`), `:2328-3080` (event
  conversion, hold + flush), `:3179-3560` (addIntercept, decision
  commands), `crates/veyra-bidi/src/server.rs:548-560`
  (`is_network_decision`), `:577-711` (`pump_handle_text`),
  `crates/veyra-bidi/src/session.rs` (per-session state).
- Puppeteer-core 25.16.0: `bidi/core/Request.js:100-160`
  (`responseStarted` listener — no `isBlocked` check, no answer
  path), `bidi/HTTPRequest.js:55-80` (response header note),
  `bidi/Page.js:636-660` (`setRequestInterception` /
  `addIntercept`).
