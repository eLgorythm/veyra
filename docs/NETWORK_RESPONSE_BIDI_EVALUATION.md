# M61 Evaluation — BiDi Response-Phase Interception

`network.addIntercept` with the `responseStarted` phase + `network.continueResponse`
(plus `provideResponse` / `failRequest` valid at response phase). Plan:
`docs/M61_PLAN.md`. Status: **BUILT, gates green, awaiting parent verification (§7).**

## 1. Scope

One hook, consulted twice: the engine's HTTP client returns a complete
`HttpResponse`, so the pause gates CONSUMPTION, not the wire (no streaming
split — Tier 2). The response hook is consulted in `navigate_network_impl`
(after the fetch, before `last_http_status`, the MIME gate, and any
`record_document_*` call) and in `fetch_many_with_hook` phase 3 (per entry,
in document order, for every `Ok(resp)` of any status — a 404 IS a response;
`Err(net_err)` never pauses; `data:` never pauses; redirect hops never pause
individually, only the final response per request pauses).

`network.continueResponse {request, statusCode?, reasonPhrase?, headers?,
credentials?}` → `{}`. `continueRequest` is valid ONLY for a
`beforeRequestSent` pause; `continueResponse` ONLY for a `responseStarted`
pause. `provideResponse` / `failRequest` are valid at either phase (spec:
`failRequest` rejects only `authRequired`).

Puppeteer 25.16.0 NEVER sends `continueResponse` and never adds a
`responseStarted` intercept — its `network.responseStarted` listener in
`bidi/core/Request.js:129` stores `this.#response` and emits `'response'`
with NO `isBlocked` check and NO answer path (compare the `authRequired`
handler above it, which DOES check). There is no `continueResponse` string
anywhere in Puppeteer's BiDi code. Consequence, as the plan prescribes:
**Gate 2 (raw BiDi) is the PRIMARY gate**; Gate 1 drives decisions through
the low-level session API (`browser.connection.send(...)` +
`page.on('response', res => ...)` with `res.request().id` as the network
request id). The milestone's value is the raw-BiDi spec surface + future
driver support — no `page.route()`-style flow is claimed (there is no
`page.route()` in 25.16.0, same as M60).

## 2. Design (as built)

- `crates/veyra-resource/src/intercept.rs`: `InterceptPhase { Request,
  Response }` + `InterceptResponse { status, headers, from_cache, version,
  redirect_count, body_len }`; `InterceptQuery` gains `phase: InterceptPhase`
  + `response: Option<InterceptResponse>` (an extended query, NOT a second
  query type); `InterceptDecision` gains `ContinueResponse { status:
  Option<u16>, headers: Option<Vec<(String, String)>> }` (headers = FULL
  REPLACE per spec step 9; absent = keep). Re-exported from
  `veyra-resource` and `veyra-engine-api` (`lib.rs:17-18`).
- Engine (`lib.rs` `navigate_network_impl`, `loader.rs` phase 3): the
  response-phase consult builds the query from the fetched `resp`
  (`final_url`, status, headers, `from_cache`, version, `redirects.len()`,
  `body.len()`). `Continue` → plain continue. `ContinueResponse` → apply
  status + headers (full replace). `Fulfill` → replace `resp` with an
  `HttpResponse` literal keeping `resp.final_url` (unlike request-phase
  fulfill, which uses `display`). `Fail` → record failed + return the same
  `NavigationError` mapping as the `Err(e)` arm (document) / `NetError::
  Aborted` / `NetError::Io("request failed: {reason}")` (subresource, same
  shape as phase 2). A request-phase `ContinueResponse` reaching the engine
  is an honest `NetError::Io("continueResponse is only valid at the response
  phase")` (programming error — the dispatch layer rejects it first; the
  engine also treats a request-phase `Continue` arriving at response phase
  as a plain continue, a defensive fallback covering the closed-channel
  `cont()` default in `resolve_session_intercepts` and the `Destroyed` arm).
- `crates/veyra-devtools/src/actor.rs`: new `TargetEvent::ResponsePaused {
  target_id, interception_id, url, method, resource_type,
  network_request_id, status, headers, from_cache, version, redirect_count,
  body_len, decision_tx }`; the hook closure branches on `query.phase`
  (Request → `FetchPaused` as before; Response → `ResponsePaused`, with a
  defensive `None` payload → plain `Continue` without sending, fail-open).
  `server.rs`: a `ResponsePaused` arm right after the `FetchPaused` arm —
  auto-continues immediately (`decision_tx.send(InterceptDecision::cont())`),
  emits nothing (CDP has no response-stage Fetch support; a BiDi-process
  pause never reaches the CDP server since each server runs its own
  actor/engine).
- `crates/veyra-bidi/src/session.rs`: `pending` is now `(u64,
  InterceptPhase, mpsc::Sender<InterceptDecision>)` (the phase is recorded
  because decisions are phase-gated; a wrong-phase decision does NOT consume
  the entry); new `response_started_blocked: HashSet<String>` (request ids
  whose blocked `responseStarted` was sent — the RR-suppression set, drained
  on session end).
- `crates/veyra-bidi/src/dispatch.rs`:
  - `matching_intercept_ids` generalized to
    `matching_intercept_ids_for_phase(state, session, target_id, phase)`; the
    old name is kept as the `beforeRequestSent` wrapper.
  - `network_add_intercept` accepts `"responseStarted"` alongside
    `"beforeRequestSent"` (error message now `(only "beforeRequestSent" and
    "responseStarted" in Tier 1)`); `authRequired` and anything else still
    rejected.
  - `TargetEvent::ResponsePaused` arm (after the `FetchPaused` arm):
    matching via the phase-aware matcher; empty → auto-continue + no event.
    Else builds the blocked `network.responseStarted` from the pause fields
    (kind via `kind_from_resource_type`; `navigation_for(kind, request_id)`;
    `redirectCount` = the pause's final hop count; timestamp = pause time
    via `epoch_ms()` for both the event timestamp and the `bidi_request`
    timeOrigin; the response object via `bidi_response` on a CDP-shaped JSON
    built from the pause fields: url, status, `status_text(status)`, headers
    object last-wins, `content_type_of(headers)`, `encodedDataLength` =
    body_len, protocol = pause version, fromCache = pause flag);
    `isBlocked: true`, `intercepts: [matching]`; records pending with
    `InterceptPhase::Response` + inserts into `response_started_blocked`;
    sent REGARDLESS of the `network` subscription (same must-deliver rule as
    M60). No extra `network_targets` insert (the RWS conversion already
    inserts every request id before the hold branch).
  - RR branch in `network_bidi_events`: consumes the suppression marker;
    when set, skips the `responseStarted` push (the held flush still runs
    first). LF branch: consumes the marker WITHOUT suppressing the
    `fetchError` (a `failRequest` decision produces `LoadingFailed`, not RR,
    so the `fetchError` MUST still be emitted).
  - `dispatch_network_decision` + `network_decision_inner`: new
    `"network.continueResponse"` arm — statusCode optional, must be a number
    in 1..=999 (0 / >999 / non-number → `invalid argument`, mirroring M60's
    `provideResponse` rule); `reasonPhrase` accepted and IGNORED (the engine
    derives `statusText` from the code); headers via `parse_bidi_headers`;
    non-null `credentials` → `invalid argument` (no auth); non-empty
    `cookies` → `invalid argument` (cannot apply Set-Cookie at the pause
    layer — the jar is fed by the HTTP client at receive time, see §5).
    Phase check after the pending peek, before remove+send (see §5b):
    `continueRequest` at Response phase or `continueResponse` at Request
    phase → `invalid argument` naming required vs actual phase; wrong-phase
    decisions do NOT consume the entry. `provideResponse` / `failRequest`
    valid at either phase. Unknown request id → `no such request` with the
    verbatim message `No resource with given identifier found` (M59/M60).
  - `resolve_session_intercepts` drains the 3-tuple pending + clears
    `response_started_blocked`; `Destroyed` arm + `network_remove_intercept`
    pending retains updated to the 3-tuple.
- `crates/veyra-bidi/src/server.rs`: `is_network_decision` gains
  `"network.continueResponse"` (otherwise a decision sent while a navigate
  is in flight is buffered instead of answered inline, and the navigate
  deadlocks — the M60 pump lesson). The pump's live-send rule is now
  batch-wise: a conversion batch containing a blocked
  `beforeRequestSent`/`responseStarted` goes live IN FULL, in order (see
  §5a — the milestone's most important find).
- `crates/veyra-engine-api/src/network.rs`: `status_text` gains `418 =>
  "I'm a teapot"` (one line — the Gate 2 418 override exposed the gap, see
  §5c).

## 3. Step 0 probe (pre-M61)

Script `~/workspace/m61-logs/step0-probe.mjs` (raw WebSocket + Puppeteer
probe; temp copy in the client dir, deleted after). Result confirms the gap
exactly as planned:

- `network.addIntercept {phases: ["responseStarted"]}` → error `invalid
  argument`, message `network.addIntercept phase "responseStarted" is not
  supported (only "beforeRequestSent" in Tier 1)`.
- `network.continueResponse {request: "req-1"}` (with and without statusCode)
  → error `unknown method`, message `unknown method:
  network.continueResponse`.
- Puppeteer `setRequestInterception(true)` → OK (M60 still works);
  `page.route is: undefined`.

Spec verified from the W3C BiDi `network` module (read in full 2026-11-10,
crawled 13:20 UTC): `network.continueResponse` — "continues a response
that's blocked by a network intercept. It can be called in the
`responseStarted` phase, to modify the status and headers of the response,
but still provide the network response body." The "update the response"
algorithm: (5) phase `beforeRequestSent` + `continueResponse` → `invalid
argument`; (7) `statusCode` sets the status; (8) `reasonPhrase` sets the
status message; (9) `headers` → "Set response's header list to headers" —
FULL REPLACE, not merge; (10) `cookies` → append `Set-Cookie` entries;
(11) `credentials` → set auth credentials. `network.continueRequest`:
(5) phase not `beforeRequestSent` → `invalid argument`. `network.
failRequest`: (5) phase `authRequired` → `invalid argument` ONLY — valid at
beforeRequestSent AND responseStarted. `network.provideResponse`: calls
"update the response", valid at responseStarted. "Process a network event":
`isBlocked` true iff intercepts non-empty; `intercepts` present only when
blocked; `redirectCount` = the request's redirect count; `navigation` = the
request's navigation id.

## 4. Gates

### Gate 0 — Rust tests

- BiDi lib (`cargo test -p veyra-bidi --lib`): **42/42** (M60: 35; +6 new
  dispatch tests + 1 server test). Log
  `~/workspace/m61-logs/gate0-bidi-lib2.log`.
- Resource lib (`cargo test -p veyra-resource --lib`): **46/46** (2 new
  loader tests + 1 updated). Log
  `~/workspace/m61-logs/gate0-resource-lib.log`.
- Engine intercept (`cargo test -p veyra-engine-api --test intercept`):
  **7/7** (M60: 4; +3 new). Log
  `~/workspace/m61-logs/gate0-engine-intercept.log`.

New tests:

- `loader::tests::fetch_many_with_hook_response_phase_decisions` (routes
  a.css/b.js/c.js/d.js 200, e.css 404): request phase continues everything
  plain; response phase: a.css → `ContinueResponse { status: 404 }` →
  outcome Err `HttpStatus(404)`; b.js → `ContinueResponse { headers:
  [content-type text/html] }` → Err `BadContentType` (proves headers REPLACE
  totally, not a same-name merge); c.js → `Fail Aborted` → Err Aborted; d.js
  → `Fulfill` 200 text/javascript `hooked();` → Ok; e.css →
  `ContinueResponse { status: 200 }` → Ok with body `nope`, status 200 (a
  404 IS a response); asserts 5 request-phase + 5 response-phase hook calls,
  the response payload the hook sees (a.css status 200 + content-type
  header; e.css status 404), request ids carried.
- `loader::tests::fetch_many_with_hook_continue_response_at_request_phase_is_refused`
  (hook returns `ContinueResponse` at request phase → outcome Err with
  `net_error == Some(NetError::Io("continueResponse is only valid at the
  response phase"))`).
- `loader::tests::fetch_many_with_hook_applies_continue_fulfill_fail` hook-call
  count 4 → 7 (a.css 2 + b.js 2 + c.js 1 + d.js 2 — twice per phase per
  fetchable request except the request-phase Fail, which has no response to
  consult; `data:` never consulted).
- Engine `intercept.rs`: `hook_continue_response_turns_stylesheet_404`
  (control navigate without hook proves `#box` IS `#0000ff`; then hook:
  request Continue, response `ContinueResponse { status: 404 }` for
  `/style.css` → script still runs, `#box` background is NOT `#0000ff`),
  `hook_fail_at_response_phase_aborts_document` (response `Fail Aborted` →
  navigate Err containing "request aborted"),
  `hook_fulfill_at_response_phase_replaces_document` (response `Fulfill` 200
  text/html body with title `ResponseFulfilled` → title/body asserted).
- BiDi `server.rs`: `network_decisions_are_the_four_commands` (the four
  commands true; `addIntercept` / `getData` / `browsingContext.navigate`
  false).
- BiDi `dispatch.rs`: `response_started_intercept_arms_target_and_holds_rws`
  (response-only intercept arms target 1; the RWS is HELD, not emitted;
  the response pause flushes it FIRST, then the blocked event — in order,
  in one batch — see §5a),
  `response_pause_converts_to_blocked_response_started` (exactly one blocked
  `network.responseStarted`, field-for-field: isBlocked true, intercepts
  [id], context "1", navigation = "req-1" for Document, redirectCount 0,
  request id/url, response status 200 / statusText "OK" / protocol "http/1.1"
  / fromCache false / mimeType "text/html" / bytesReceived 11 / headers
  `[{name: "content-type", value: "text/html"}]`; pending entry phase is
  Response), `response_pause_no_match_auto_continues` (no intercept → no
  event, channel receives plain Continue),
  `decision_phase_validation` (request-phase pause req-1 + response-phase
  pause req-2; `continueRequest` on req-2 → `invalid argument`, pause stays
  open; `continueResponse` on req-1 → `invalid argument`, pause stays open;
  correct commands then succeed — `ContinueResponse { status: Some(418),
  headers: Some(_) }` for req-2, plain Continue for req-1; `provideResponse`
  (statusCode 200 + body) on req-3 and `failRequest` on req-4 both succeed
  at response phase), `blocked_response_started_suppresses_later_response_received`
  (blocked responseStarted → plain continueResponse → synthetic
  `ResponseReceived` for the same id yields 0 events; synthetic
  `LoadingFinished` yields 1 `responseCompleted` with status 200; fresh
  pause req-2 answered `failRequest` → synthetic `LoadingFailed` yields 1
  `fetchError` with `net::ERR_ABORTED`),
  `dispatch_network_decision_answers_continue_response_inline` (via the pub
  `dispatch_network_decision`; success + `ContinueResponse { status:
  Some(200), headers: None }` reaches the hook).
- Updated: `session_end_fails_open` pending insert → 3-tuple;
  `add_intercept_validation` — `responseStarted` alone and mixed
  `["beforeRequestSent", "responseStarted"]` now SUCCEED, `authRequired`
  is the Tier 2 rejection; `decision_commands_against_empty_pending` —
  `continueResponse` added to the unknown-id loop + validation cases
  (statusCode 0/1000/string, non-empty credentials, non-empty cookies,
  missing request → all `invalid argument`).

### Gate 1 — Puppeteer over BiDi (low-level session API)

`crates/veyra-bidi/tests/client/puppeteer-network-response-bidi.mjs`,
**ALL STEPS OK, 48 assertions**. Log `~/workspace/m61-logs/gate1.log`.

(1) Control load doc+css+js+img, 4 requests / 4 finished / 0 failed, none
blocked, all responses 200, CSS applies red, script runs. (2) Raw
`addIntercept {phases: ["responseStarted"]}` → `continueResponse` plain →
4 response pauses answered, zero handler errors, page loads normally. (3)
`continueResponse {statusCode: 404}` on the CSS → the finished request's
response status is 404, the sheet does NOT apply (colour is the default),
script still runs. (4) Fixture serving 404 + valid CSS → `continueResponse
{statusCode: 200}` → status 200, sheet applies green (`#008000`). (5)
`provideResponse` at response phase (status 200, body = alt stylesheet) →
`getData` reads the alt body, alt style applies blue. (6) `failRequest` at
response phase on the script → 1 requestfailed with `net::ERR_ABORTED`,
other three finished, script never runs, page still loads. (7) Mixed
phases: `setRequestInterception(true)` + raw `responseStarted` intercept →
4 request pauses + 4 response pauses answered, document request-pause
before response-pause, page loads, CSS applies, script runs. (8)
`removeIntercept` → next navigation has zero response pauses, normal load.

The blocked-ness proof at this layer: a blocked `responseStarted` with no
answer HANGS the navigate, and a `continueResponse` with no pause behind it
errors `no such request`. The gate asserts zero handler errors after every
step, so a successful load with N answers proves N pauses existed and were
answered. Gate 2 does the field-for-field `isBlocked: true` check.

### Gate 2 — raw BiDi (PRIMARY gate)

`crates/veyra-bidi/tests/client/raw-network-response-bidi.mjs`,
**ALL STEPS OK, 189 assertions**. Log `~/workspace/m61-logs/gate2.log`.

- Phase A (response-only intercept): exactly 4 blocked `responseStarted`
  (one per request id), field-for-field (isBlocked true, intercepts [id],
  context, navigation = request id for the document / null for subresources,
  redirectCount 0, method GET, integer timestamp + timeOrigin, response
  status 200 / statusText OK / protocol `http/1.1` / fromCache false /
  mimeType per kind / bytesReceived = body length / headers containing
  content-type + x-fixture); exactly 4 `beforeRequestSent`, all unblocked
  (isBlocked false, NO `intercepts` field), same request-id set, each
  preceding its `responseStarted` in the stream; 4 `responseCompleted`, the
  CSS one status 404; `getData` on the CSS returns the original body.
- Phase B (request-phase intercept added): both wrong-phase decisions
  error `invalid argument` AND leave the pauses open (the correct decisions
  then succeed); 4 blocked `beforeRequestSent` (intercepts [request-id]) +
  4 blocked `responseStarted` (intercepts [response-id]), same id sets,
  per-request order; the 418 override shows status 418 + statusText "I'm a
  teapot" + headers EXACTLY `[{name: "x-override", value: "yes"}]` — the
  fixture's content-type and x-fixture are gone (spec step 9, full replace).
- Phase C (MIME gate): `content-type: text/html` override on the
  `text/plain` HTML-body fixture → navigate succeeds with a navigation id;
  control (plain continue) → navigate errors `unsupported content type:
  text/plain`.
- Phase D: `provideResponse` at response phase → `getData` reads the
  replaced body; `failRequest` → exactly 1 `fetchError` with
  `ERR_ABORTED` for the script; 3 `responseCompleted`.
- Phase E: ONE intercept with BOTH phases → 4 blocked `beforeRequestSent`
  + 4 blocked `responseStarted`, all with intercepts [the-one-id],
  per-request order.
- Phase F (errors): unknown id on `continueResponse` → `no such request`
  verbatim; statusCode 0 / non-empty credentials / non-empty cookies →
  `invalid argument`; `addIntercept {phases: ["authRequired"]}` →
  `invalid argument`; non-empty `urlPatterns` → `invalid argument`; unknown
  context → `no such browsing context`.
- Phase G: `removeIntercept` → next navigation has 4 `beforeRequestSent` +
  4 `responseStarted`, zero blocked.

### Gate 3 — CDP + M59/M60 BiDi, unmodified (except the M60 raw contract update, §5d)

All `{"ok":true}` / ALL STEPS OK. Logs `~/workspace/m61-logs/gate3-*.log`.

- CDP: `playwright-intercept`, `cdp-intercept`, `playwright-network`,
  `cdp-network`.
- BiDi: M59 `puppeteer-network-bidi`, `raw-network-bidi`; M60
  `puppeteer-network-intercept-bidi`, `raw-network-intercept-bidi`.

## 5. Deviations (all require the parent's read)

(a) **The plan's §2.3 ordering claim is FALSE in practice — the RWS hold
is now phase-agnostic (the milestone's most important find).** The plan
said response-phase-only → "the RWS is emitted immediately, never held".
That is false because the pump DEFERS unblocked events until the command
completes while a blocked event goes live immediately: a response-only
intercept's "immediately-emitted" RWS was still sitting in the deferred
queue when the blocked `responseStarted` arrived, and the driver cannot
route a `responseStarted` for a request it has never seen — Puppeteer
creates the Request from `beforeRequestSent` and silently drops the
response event, so the navigate HUNG with no handler ever firing (proven:
raw probe showed exactly one event — the blocked `responseStarted` — and
zero `beforeRequestSent`; a Puppeteer probe showed zero `page.on('request')`
events). FIX, three parts: (1) the RWS hold condition is now
`session_arms_target` — ANY intercept covering the target holds the RWS
(`armed_targets` is the union of all of the session's intercepts' targets,
the same set the engine hook is armed for, so hold and consult stay in
lockstep); (2) the `ResponsePaused` arm flushes the held RWS FIRST via
`take_held_raw` — UNGATED, because the RWS is a prerequisite of the
must-deliver blocked event, not an ordinary subscribed event (dropping it
would strand the pause); (3) the pump's live-send rule is now batch-wise —
a conversion batch containing a blocked event goes live IN FULL, in order
(otherwise the flushed RWS would defer past the blocked event again). The
only batch that mixes a blocked event with a prerequisite is the
`ResponsePaused` arm's [held-RWS, blocked-responseStarted]; every other
batch is unchanged (FetchPaused returns a single blocked event; the RR
branch's [held-flush, unblocked responseStarted] still defers whole). This
rewrite also corrects the stale M60 redirect-hop comment (M60 parent
finding 1): the hold branch has NO `redirect_count` guard, so a hop's RWS
IS held and flushed on its response event — the old comment said otherwise.
(b) **The plan's §2.3 sentence "validates the phase BEFORE the pending
lookup" is impossible as written** — the phase lives IN the pending entry,
so the phase check necessarily follows the pending peek (param validation
precedes the lookup). Error codes still match the spec in every case: param
and phase errors are both `invalid argument`, unknown id beats both.
(c) **`status_text` gains 418 → "I'm a teapot"** (`network.rs`, one line).
The Gate 2 418 override exposed the gap (statusText came back `""` — the
table is explicit that unlisted codes report `""`, never guessed). 418 is a
registered standard reason phrase (RFC 9110 §15.5.19); adding it makes the
override's statusText observable end-to-end.
(d) **M60 raw script contract update** (`raw-network-intercept-bidi.mjs`
Phase B): the `responseStarted`-is-Tier-2 rejection assertion is replaced
by an `authRequired` rejection + a positive `responseStarted` success case
(add + remove). Same precedent as the M57 CONTRACT update (eval §7
deviation 7: `unimplemented_web_apis_are_reference_errors` was updated to
assert the M57 shape) — M61's whole point is promoting `responseStarted`
from Tier 2 to Tier 1, so the old assertion's premise is gone by design.
The M60 Gate 0 `add_intercept_validation` test got the same update.
(e) Gate 0 test updates (see §4): `session_end_fails_open` 3-tuple;
`add_intercept_validation` responseStarted success; `decision_commands_
against_empty_pending` extended; `response_started_intercept_arms_target_
and_rws_not_held` renamed `..._and_holds_rws` — its expectation FLIPPED by
the §5a fix (the RWS IS held now).
(f) Gate 1 test fixes only (implementation correct both times):
`conn.send` returns the FULL BiDi message, so context ids live under
`.result.contexts` and the intercept id under `.result.intercept`;
`finishedResponse` returns the LAST request for a URL (`finished`
accumulates across steps — `find` returned step 2's 200 response instead of
step 3's 404; proven by a probe: the finished response status IS 404 and
the sheet does NOT apply).
(g) Gate 2 test fix only: the CSS response-headers assertion is containment
(the fixture server adds date/connection/keep-alive/transfer-encoding).
(h) Engine intercept test fix only: Veyra serializes colours as hex
(`#0000ff`), not `rgb(0, 0, 255)` — the control proved the sheet applies.
(i) Non-empty `cookies` on `continueResponse` → `invalid argument` (BEYOND
the plan, which only names `credentials`): Veyra cannot apply Set-Cookie
headers at the pause layer — the jar is fed by the HTTP client at receive
time (`crates/veyra-net/src/client.rs:827` filters set-cookie headers,
`cookies.rs:250` stores one value). Mirrors M60's `cookies` rule on
`continueRequest`.
(j) Still open (unchanged from M59/M60): `bidi_request` hardcodes `"GET"`
for `responseStarted` / `responseCompleted` / `fetchError` — the engine's
`ResponseReceived` / `LoadingFinished` / `LoadingFailed` variants carry no
method; threading it is a named follow-up for the day a POST exists.

## 6. Regression, battery, M11, fuzz, true-no-default

Regression runner (`~/workspace/m61-logs/run-regressions.sh`, copied from the
M60 runner with `L=` updated): **62/63 in the runner** (20 Gate 1 + 30 Gate
2 + 10 BiDi Puppeteer + 3 extras), + all 3 raw scripts green separately
(`raw-network-bidi`, `raw-network-intercept-bidi`,
`raw-network-response-bidi`) = **65/66 total**. The ONE failure is
`playwright-wikipedia.mjs`, PROVEN environmental the M59/M60 way (log
`~/workspace/m61-logs/reg-playwright-wikipedia.mjs.log`): debug fails
`page.goto: Timeout 10000ms exceeded`; a 30 s-timeout copy against RELEASE
resolves in **9,182 ms** (`{"ok":true,"title":"Internet - Wikipedia",
"bodyChars":145615}`); plain `curl` 1.71 s total, TTFB 1.13 s. The 10 s line
cuts through a 7–11 s distribution on a slow-network day. The gate was NOT
weakened and 65/65 was NOT claimed.

Battery (driver `~/workspace/m61-logs/run-battery.sh`, copied from the M58
parent driver with `L=` updated FIRST; logs `~/workspace/m61-logs/
battery-*.log`): **default 1094/0, real-text 1114/0, no-default 1094/0,
stub 45/0, paint 38/0, bidi 63/0 (lib 42 + integration 21), devtools
106/0, M11 style ✓ / geometry ✓, fuzz 2000/2000, 0 panics (slowest 19,684
µs), true-no-default 70/47 (exit 101, expected)**. Each total is exactly
+12 over M60 (3 engine intercept + 2 loader + 7 BiDi lib tests — the new
Gate 0 tests, no other movement). The true-no-default failure set, diffed
by test name against M60's, is **identical, 47/47** (M60's was already
proven identical to M59/M56). The battery ran slow today (default 5.8 min,
realtext 5.7 min, nodefault 5.2 min; driver total ~17 min) — VM load, not a
regression.

## 7. Parent verification (Itzli, 2026-11-10 ~21:35 WIB)

The builder's numbers are reproduced EXACTLY by the parent's own runs
(logs `~/workspace/m61-logs-v/`). Builds debug + release exit 0
(incremental; the full binary was rebuilt, not just the libraries).
Gate 0: BiDi lib **42/42**, resource lib **46/46**, engine intercept
**7/7**. Gate 1 `puppeteer-network-response-bidi.mjs` **ALL STEPS OK,
48 assertions** (parent's own log: `step3-css-not-applied`,
`step6-err-aborted` present). Gate 2 `raw-network-response-bidi.mjs`
**ALL STEPS OK, 189 assertions** (190 `OK` lines incl. the summary
line). Gate 3: CDP `playwright-intercept` / `cdp-intercept` /
`playwright-network` / `cdp-network` all `{"ok":true}`; M59
`puppeteer-network-bidi` + `raw-network-bidi` and M60
`puppeteer-network-intercept-bidi` + `raw-network-intercept-bidi` all
steps OK. Regression: **62/63 in the runner + all 3 raw scripts green
= 65/66**; the one failure is `playwright-wikipedia.mjs` (debug 10 s
timeout), re-proven environmental below. Battery: **default 1093/1,
real-text 1114/0, no-default 1094/0, stub 45/0, paint 38/0, bidi 63/0,
devtools 106/0, M11 style ✓ / geometry ✓, fuzz 2000/2000, 0 panics
(slowest 16,371 µs), true-no-default 70/47** — every total exactly +12
over M60 (7 BiDi lib + 2 loader + 3 engine intercept tests, the new
Gate 0 tests, no other movement).

### Code read (parent)

- **Response pause arm** (`dispatch.rs:2629`): builds the blocked
  `network.responseStarted` from the pause fields, flushes the held
  RWS first via `take_held_raw` (ungated), records pending with
  `InterceptPhase::Response`, inserts the RR-suppression marker, sent
  regardless of subscription. Read in full; matches §2.
- **Hold change** (`dispatch.rs:3114`): the hold condition is now
  `session_arms_target` — any intercept covering the target holds the
  RWS. The comment now correctly states a redirect hop's RWS IS held
  and flushed on its response event (this closes the M60 §7 finding 1
  — the stale comment is fixed in this tree).
- **RR suppression** (`dispatch.rs:3171`) + **LF cleanup** (`:3259`):
  the RR branch consumes the marker and skips the second
  `responseStarted` while still flushing a held event first; the LF
  branch consumes the marker but still emits `fetchError`. Read; correct.
- **Pump batch rule** (`server.rs:634`): a batch containing a blocked
  `beforeRequestSent`/`responseStarted` goes live IN FULL, in order;
  a batch with no blocked event still defers whole. Read; the only
  batch that mixes a blocked event with a prerequisite is the
  ResponsePaused arm's `[held-RWS, blocked-responseStarted]`.
- **Decision validation** (`dispatch.rs:3585`): param validation →
  pending peek → phase check → remove+send. A wrong-phase decision
  returns `invalid argument` WITHOUT consuming the entry (the peek
  does not remove). Unknown id → `no such request` verbatim. Read in
  full; correct.
- **Engine insertion points**: document (`lib.rs:3089`, after the
  `Ok(resp)` match, before `last_http_status` / MIME gate / record —
  `ContinueResponse` mutates `resp` in place, `Fulfill` keeps
  `final_url`, `Fail` records failed + returns the same error mapping
  as the `Err(e)` arm); subresources (`loader.rs:725`, phase 3, per
  entry in document order, before the ≥400 branch — a 404 IS a
  response). The request-phase consult refuses a `ContinueResponse`
  with an honest `NetError::Io` (parent read the arm). Read; both
  match §2.1.
- **Actor closure** (`actor.rs:2360`) + **CDP auto-continue arm**
  (`server.rs:4829`): the closure branches on `query.phase` (a
  response query without a payload fails open to plain Continue
  without sending); the CDP arm sends plain Continue immediately and
  emits nothing. Read; correct.
- **`network_targets` claim** (§2): `network_bidi_events` inserts
  into the routing index for EVERY event before the match
  (`dispatch.rs:3070`), so the RWS conversion already populated the
  index before any response pause — no extra insert is needed. Verified
  by reading, not assumed.
- **M60 raw script diff**: the `responseStarted` rejection assertion
  is replaced by an `authRequired` rejection (same shape) plus a
  positive `responseStarted` add+remove case. Minimal, legitimate —
  same precedent as the M57 contract update.

### Parent findings

1. **Deviation (a) is real, and the fix is right.** The plan's §2.3
   ordering claim ("the RWS is emitted immediately, never held") is
   false because the pump defers unblocked events while blocked events
   go live — the parent verified the driver side independently:
   Puppeteer's `BrowsingContext` handler (`bidi/core/BrowsingContext.js:241`)
   creates the Request ONLY from a `beforeRequestSent` with
   `redirectCount === 0` and returns early for hops, so a blocked
   `responseStarted` arriving without a preceding RWS is unroutable
   and the navigate hangs. The three-part fix (phase-agnostic hold,
   ungated flush from the pause arm, batch-wise live send) is the
   minimal correct repair, and the M60 duplicate-event invariant is
   preserved (the M60 gates re-ran green unmodified in Gate 3).
2. **The redirect-overwrite worry does NOT materialize.** The parent
   considered whether a redirect hop's RWS could overwrite the held
   rc=0 event before the pause arm flushes it: it cannot, because hop
   RWS events are emitted by `emit_rest` at record time, which happens
   AFTER the pause decision on both paths (document record and
   `fetch_many_logged`'s post-loader record). The held rc=0 is always
   flushed by the pause arm first. No gate covers a redirect +
   response-only intercept yet — named as a follow-up (add a redirect
   fixture to the M61 Gate 2 phases).
3. **Deviation (b) is accepted** — the plan's sentence was impossible
   as written (the phase lives in the pending entry). The code's order
   matches the spec's containment-before-phase order, and both error
   kinds are `invalid argument` anyway.
4. **Deviation (i) is a reasonable extension** — the `cookies`
   refusal on `continueResponse` mirrors M60's `cookies` rule on
   `continueRequest` and is grounded in the client code
   (`client.rs:827` filters set-cookie at receive time).
5. **Battery default flake, re-proven:** the default suite exited
   101 on the KNOWN flake `m12_probe_layouts_stay_out_of_phases`
   (probe-counter race, `layout.rs:2681`); the parent's isolated
   re-run passes (exit 0). So the parent's default is effectively
   1094/0, matching the builder's 1094/0. Not a regression.
6. **Wikipedia, re-proven (with a parent-side correction):** the
   parent's FIRST 30 s probe attempt failed with a `SyntaxError` —
   the parent's own `sed` mangled the `VEYRA_BIN` line (it removed
   `process.env.VEYRA_BIN `, leaving a bare `??`). That failure was
   the parent's tooling, not the engine. The corrected copy (only the
   `10_000` → `30_000` timeout change, verified by `diff`) resolves
   on RELEASE in **4,949 ms** (`{"ok":true,"title":"Internet -
   Wikipedia","bodyChars":145615}`); `curl` total 3.94 s, TTFB 3.22 s
   (a slow-network day; the builder's samples were 9,182 ms /
   1.71 s). The 10 s debug timeout cuts through a 5–10 s distribution
   on such days. Environmental, not a regression; the gate was not
   weakened and 65/65 was not claimed. The 30 s copy was deleted
   after the run.
7. **Timing note:** the builder's battery took ~17 min (VM load); the
   parent's took ~7.4 min (default 2.3 min, realtext 2.8 min,
   nodefault 2.2 min). Same totals, different wall time — VM load,
   not a code difference. No conclusion drawn from timings.

### Follow-ups (named, not done)

- Redirect + response-only intercept: add a redirect fixture to the
  M61 Gate 2 phases (the rc=0 flush reasoning in finding 2 is
  code-traced, not gate-proven).
- `network.continueWithAuth` / `authRequired` / `page.authenticate()`
  (engine has no 401/407 challenge surfacing) — M60 Tier 2, unchanged.
- `network.setCacheDisabled` (BiDi); `browserContext.route()`
  fan-out; `network.getData` for `dataType: "request"` (needs
  POST-body capture first); real request headers in
  `beforeRequestSent`; thread the method through
  `ResponseReceived`/`LoadingFinished`/`LoadingFailed` (`bidi_request`
  still hardcodes `"GET"` — M59 parent finding, still open).
- A streaming (headers-first) response pause; CDP `Fetch`
  response-stage support (CDP only got the auto-continue arm).
- JS `fetch()` interception at both phases (pre-existing M50
  limitation); auto-arming tabs created after `addIntercept`;
  the idle-drain limitation (M60 §6).
