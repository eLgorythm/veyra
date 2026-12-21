# M64 Evaluation — BiDi `network.continueWithAuth` (authRequired phase)

## 1. What was built

`network.addIntercept` accepts the `authRequired` phase (alone or mixed
with `beforeRequestSent` / `responseStarted`) and `network.continueWithAuth`
answers the pause, so a 401 challenge pauses, the driver supplies
credentials, and the engine retries with an `Authorization` header.
Headline (honest): **`page.authenticate({username, password})` works over
BiDi — a Basic-auth navigation resolves to 200.** Unlike M61's
`continueResponse` (Puppeteer 25.16.0 NEVER sends), this one has a real
Puppeteer API, so Gate 1 is a real Puppeteer gate.

Out of scope (per plan): Digest = Tier 2 (surfaced in `authChallenges`,
`provideCredentials` against Digest-only resumes with the 401 — never a
silent Basic attempt); 407/proxy auth out (no proxy support; 407 loads as
a normal document); CDP auth NOT built (CDP server auto-continues an auth
pause immediately, same shape as M61's `ResponsePaused` arm); no
credential storage (each 401 pauses afresh within the one-retry rule).

## 2. Design

### 2.1 The auth pause is a THIRD hook consult per request

Only when the response is a 401 carrying `WWW-Authenticate`:

- Document — `navigate_network_impl` (`crates/veyra-engine-api/src/lib.rs`,
  auth consult inserted between the M61 response consult and
  `self.last_http_status`), after the response consult, BEFORE the MIME
  gate and any `record_document_*` call — so the record (and the emitted
  RR/LF) carries the POST-decision response. Consulted for cached
  responses and request-phase `Fulfill` synthetics too; `Err(e)` never
  pauses.
- Subresources — `fetch_many_with_hook` phase 3
  (`crates/veyra-resource/src/loader.rs`, after the response consult,
  before the ≥400 branch), per entry in document order. A 404 IS a
  response and pauses like any other; `data:` never pauses; redirect hops
  never pause individually (client follows redirects internally — only the
  FINAL response pauses). Other `fetch_many` call sites do NOT consult
  (JS `fetch()` path uses plain `fetch_many` — response-phase coverage
  keeps parity with request-phase coverage: same call sites only).

### 2.2 One-retry rule (parent-made, non-negotiable)

After a credential retry, a second 401 does NOT pause again — it loads as
a normal 401 document. The retry is a single re-issue inside the consult
site (a local `resp` replacement, not a loop), so a second 401 simply
flows on to the record / the ≥400 branch. No retry mark is carried on the
query: the consult happens once per response, and the retried response is
never re-consulted.

### 2.3 Types (`crates/veyra-resource/src/intercept.rs`)

- `InterceptPhase` gains `Auth`.
- `InterceptQuery` gains `auth_challenges: Vec<(String, String)>`
  (scheme, realm), present exactly when `phase == Auth`. Challenges are
  parsed in `veyra-resource` (`parse_auth_challenges`, RFC 9110 challenge
  list; `realm` only parameter kept, default `""`; malformed header →
  no challenges → no pause). The query ALSO carries
  `response: Some(InterceptResponse{...})` — the plan only specified
  `auth_challenges`, but the actor's `AuthPaused` event needs
  status/headers/from_cache/version/redirect_count/body_len, which live in
  the response (see §5(k)).
- `InterceptDecision` gains
  `ContinueWithAuth { credentials: Option<(String, String)> }`:
  `Some` = retry with Basic; `None` = resume with the 401 (covers both
  `default` and `cancel` — see §5(a)). A `ContinueWithAuth` at
  Request/Response phase is a programming error — refused honestly
  (`NetError::Io`, M61 precedent); `Continue`/`ContinueResponse`/`Fulfill`
  at Auth phase refused at the DISPATCH layer (wrong-phase →
  `invalid argument`, entry NOT consumed — M61 rule).
- `basic_auth_header(username, password) -> String` uses the EXISTING
  `encode_base64` from `image.rs` (re-exported from `veyra-resource` and
  `veyra-engine-api`) — no new dependency, no `base64` crate in
  Cargo.lock (see §5(l)).

### 2.4 The retry

On `ContinueWithAuth { Some((u, p)) }`, the engine **re-issues the same
request with an `Authorization: Basic <base64(user:pass)>` header** via
the existing `fetch_raw_with_headers` / `fetch_raw_with_headers_no_cache`
(`client.rs`), reusing the SAME network request id. The retry happens
ONLY if a Basic challenge is present (Digest-only → resume with the 401,
Tier 2 enforced in the engine, not just the dispatch layer). The retried
response replaces `resp` wholesale. A retry transport failure fails the
navigation honestly (same failed-recording as the original fetch error).
Only status 200 responses are cached (`put` refuses non-200), so the
retry can never hit a cached 401 — the `Authorization` header is always
actually sent. The record is AFTER both consults on both paths, so the
retried response is recorded under the SAME loader id.

### 2.5 Actor / CDP

New `TargetEvent::AuthPaused` (`actor.rs`, mirroring `ResponsePaused` +
`challenges: Vec<(String, String)>`); the closure branches on
`query.phase` (~2451); a query without a response payload OR without
challenges fails open to plain `Continue` without sending. The CDP server
gains an `AuthPaused` arm (server.rs, after the `ResponsePaused` arm)
that auto-continues IMMEDIATELY and emits NOTHING (CDP has no
response-stage Fetch support; the arm must exist even in a CDP-only
process because the actor consults the hook whenever installed).

### 2.6 BiDi side

- `network_add_intercept` accepts `authRequired` (alone or mixed);
  `matching_intercept_ids_for_phase` generalizes (M61 precedent).
- The `AuthPaused` arm (dispatch.rs, next to `ResponsePaused`): no
  matching intercept → auto-continue, no event; else **flush the held
  RWS FIRST** (M61 deviation (a) machinery — RWS hold is phase-agnostic
  since M61, and an `authRequired` intercept arms the target so
  `session_arms_target` holds it), build the blocked
  `network.authRequired` FROM THE PAUSE (status/headers via `bidi_response`
  on a CDP-shaped JSON + `authChallenges: [{scheme, realm}]` added
  post-hoc — see §5(e); `navigation` via `navigation_for(kind, request_id)`;
  `redirectCount` = the pause's final hop count; timestamp = pause time),
  record pending with `InterceptPhase::Auth`, send REGARDLESS of
  subscription (must-deliver control message, M60 precedent). **No
  `response_started_blocked` marker** (see §5(f)).
- `network_continue_with_auth` arm + `network_decision_inner` phase check:
  `continueWithAuth` valid ONLY at phase Auth; `continueRequest` /
  `continueResponse` / `provideResponse` / `failRequest` at Auth →
  `invalid argument` (`failRequest` per §7.5.5.7 step 5; the others per
  the phase-ownership rule — see §5(i)). Param validation first →
  pending PEEK → phase check → remove+send (M61 deviation (b) ordering).
  `credentials` must be `{type: "password", username, password}`
  (missing/wrong type → `invalid argument`); non-null `credentials` with
  `action: "default"` / `"cancel"` → `invalid argument`. Unknown id →
  `no such request` verbatim. `is_network_decision` (server.rs) gains
  `"network.continueWithAuth"` — else a paused navigate DEADLOCKS (M60
  pump lesson). `Session.pending` stays the 3-tuple.

## 3. Spec conformance (W3C WD 2026-06-22, re-read 2026-11-11)

- §7.5.5.5 `continueWithAuth`: params `{request,
  (ContinueWithAuthCredentials // ContinueWithAuthNoCredentials)}`;
  Credentials = `{action: "provideCredentials", credentials:
  AuthCredentials}`; NoCredentials = `{action: "default" / "cancel"}`;
  result EmptyResult. Steps: unknown request → `no such request`; phase
  not `authRequired` → `invalid argument`; `cancel` → set response's
  authentication credentials to "cancelled"; `provideCredentials` →
  assert `credentials.type` is `"password"`, set (username, password);
  resume "continue request" with (response, `"incomplete"`).
  **Decisive: `default` has NO credential-setting step — it resumes with
  the response as-is.** So `default` and `cancel` are observably
  identical in Veyra's engine — single `ContinueWithAuth { credentials:
  None}` variant, NO split needed (see §5(a)).
- §7.5.5.3 `continueRequest` step 5: phase not `beforeRequestSent` →
  `invalid argument` (explicit — continueRequest at Auth is rejected).
- §7.5.5.7 `failRequest` step 5: phase IS `authRequired` →
  `invalid argument` (explicit).
- §7.5.5.4 `continueResponse` and §7.5.5.9 `provideResponse` go through
  "update the response"; its step 5 rejects ONLY `continueResponse` at
  `beforeRequestSent`; step 6 (response null → assert phase is
  `beforeRequestSent`) cannot fire at Auth because the response exists.
  **So continueResponse/provideResponse at authRequired are NOT explicitly
  rejected by the spec text as written** — rejected by the phase-ownership
  rule instead (see §5(i)). Plan §2.7's section numbers are stale:
  §7.5.5.6 in the actual spec is `disownData`, NOT provideResponse
  (provideResponse is §7.5.5.9) — see §5(h).
- "Get the response data" steps: step 13 `auth challenges` = extract
  challenges with response; step 14 sets the `authChallenges` field
  (PLURAL, `[*network.AuthChallenge]`) on ResponseData if not null,
  omitted otherwise. The authRequired trigger's singular "authChallenge"
  is an editorial slip; the data production says `authChallenges`.
- §7.5.4.1 `AuthChallenge`: `{scheme: text, realm: text}`; "extract
  challenges": status 401 → `WWW-Authenticate`, 407 →
  `Proxy-Authenticate`, else null; parse per RFC 9110, extract scheme +
  realm (realm defaults to empty string).
- §7.5.4.2 `AuthCredentials`: `{type: "password", username: text,
  password: text}`.

## 4. Puppeteer conformance (25.16.0, source-read 2026-11-11)

- `bidi/core/Request.js:92–104` (beforeRequestSent handler): a second
  `beforeRequestSent` for a request sent after continueWithAuth is
  detected via `isAfterAuth` (new request HAS an `Authorization` header
  where the previous had none) — comment: "This is a workaround to detect
  if a beforeRequestSent is for a request sent after continueWithAuth.
  Currently, only emitted in Firefox." If it arrives (same redirectCount,
  `isAfterAuth` true), the handler treats it as a redirect. **Decisive
  for §5(d): if Veyra does NOT emit a second beforeRequestSent, the
  ORIGINAL Request adopts the retried response** — the `responseStarted`
  handler (:128) checks only `event.context`, `event.request.request ===
  this.id`, and `redirectCount` equality (unchanged by a retry, same
  request id), then sets `this.#response` and emits `'response'`;
  `responseCompleted` similarly. So NO second `beforeRequestSent` is
  needed (Chrome-like behaviour; Firefox emits one, Puppeteer handles
  both).
- `bidi/core/Request.js:108–116` (authRequired handler): fires only when
  `event.context === browsingContext.id`, `event.request.request ===
  this.id`, AND `event.isBlocked` is true → emits `'authenticate'`. It
  does NOT read `authChallenges` itself.
- `bidi/core/Request.js:288–300` (`continueWithAuth(parameters)`):
  provideCredentials → sends `{request, action: 'provideCredentials',
  credentials}`; otherwise → sends `{request, action}` (NO credentials
  field). `bidi/HTTPRequest.js:217–248` (`#handleAuthentication`): if
  `page._credentials` set and not yet handled (`#authenticationHandled`
  per-HTTPRequest) → provideCredentials with `{type: 'password',
  username, password}`; else → `{action: 'cancel'}`. Errors tolerated
  (logged, not thrown). `bidi/Page.js:650` (`authenticate(credentials)`):
  `#toggleInterception([Bidi.Network.InterceptPhase.AuthRequired], ...,
  Boolean(credentials))` → `browsingContext.addIntercept({phases:
  ['authRequired']})` — a GLOBAL intercept (no `contexts`); M63
  auto-arm covers pages opened after the call. `authenticate(null)` →
  removeIntercept.

## 5. Deviations

(a) **`default` vs `cancel` — observably identical, single variant.**
Spec §7.5.5.5 as read: `cancel` sets credentials to "cancelled";
`default` has NO credential-setting step — it resumes with the response
as-is. In Veyra's engine both resume with the 401 response, so
`ContinueWithAuth { credentials: None }` covers both; no variant split.
Pinned by Gate 2 phase C (both resume with the 401, no retry fetch).

(b) **Digest Tier 2.** `provideCredentials` against a Digest-only 401
resumes with the 401 — never a silent Basic attempt. Enforced in the
engine (retry only when a Basic challenge is present), not just the
dispatch layer. Pinned by Gate 2 phase B (one fixture hit: no retry).

(c) **407 out of scope.** No proxy support; a 407 loads as a normal
document. `parse_auth_challenges` parses `WWW-Authenticate` only; the
407 header is NOT parsed here (Gate 0 asserts this).

(d) **NO second `beforeRequestSent` for the retry.** Per §4: Puppeteer's
`Request.js:92–104` `isAfterAuth` workaround is Firefox-only; without a
second BRS the original Request adopts the retried response (same request
id, same redirectCount). Pinned by Gate 1 step 2 (one `request` event,
one `response` event, `response.status() === 200`) and Gate 2 phase A
(exactly one `beforeRequestSent` before the `authRequired`).

(e) **`authChallenges` added post-hoc to `bidi_response` output.** The
helper builds a FIXED ResponseData shape from a CDP-shaped JSON and drops
unknown fields, so the arm adds the one optional field after the call —
the helper itself is unchanged, and the response JSON is NOT hand-built
in the arm.

(f) **NO RR-suppression marker for auth.** The plan prescribed one, but
the record (RR/LF) is emitted ONLY after the auth decision on BOTH paths
(document record after both consults; loader `finish()` after phase 3),
and the blocked event is `network.authRequired`, NOT `responseStarted` —
so there is no second `responseStarted` to suppress. Exactly one
`responseStarted` per request id falls out of the existing flow with NO
marker. Pinned by Gate 2 phase A (exactly one `responseStarted`, status
200, after the retry). Contrast M61, where the blocked event IS a
`responseStarted`, so the marker was genuinely needed.

(g) **Contract updates (M60/M61 raw scripts + Gate 0).** M64 promotes
the `authRequired` phase, so the M60 raw script
(`raw-network-intercept-bidi.mjs`) and M61 raw script
(`raw-network-response-bidi.mjs`) assertions
`addIntercept {phases: ["authRequired"]}` → `invalid argument` are
replaced by positive add+remove cases (M61 §5d precedent), and the Gate 0
`add_intercept_validation` test's Tier-2 `authRequired` rejection is
replaced by the M64 positive case (alone + mixed with
`beforeRequestSent`), with the tail cases renumbered to keep ids unique.
No script asserted the old addIntercept error message verbatim (grep
confirmed).

(h) **Plan §2.7 section numbers stale.** §7.5.5.6 in the actual spec is
`disownData`, NOT provideResponse; provideResponse is §7.5.5.9.

(i) **continueResponse/provideResponse at Auth rejected by
phase-ownership, not by a spec step.** The spec's "update the response"
step 5 names only `beforeRequestSent`; neither command is explicitly
rejected at `authRequired` by the text as written. The implementation
rejects all four existing decision commands at Auth (each decision
command belongs to its own phase — the M61 rule); `failRequest` at Auth
IS explicit per §7.5.5.7 step 5, and `continueRequest` at Auth IS
explicit per §7.5.5.3 step 5.

(j) **Gate 1 step 6 deviation.** The plan's "new tab after authenticate
→ /basic resolves 200" assumes credentials follow the tab, but Puppeteer
stores them per-Page (`bidi/HTTPRequest.js` reads `page._credentials`);
the new page authenticates itself — the 200 still proves the M63
auto-arm, because without it the new tab's request is never paused and
loads the 401.

(k) **Auth query carries the 401 `InterceptResponse` payload.** Not in
the plan's §2.6; required by the actor (the `AuthPaused` event needs
status/headers/from_cache/version/redirect_count/body_len). A query
without a payload fails open to plain `Continue` without sending.

(l) **`basic_auth_header` uses the existing `encode_base64`.** The
builder first hand-rolled an encoder, then replaced it when `encode_base64`
was found already re-exported from `veyra-engine-api`; no new dependency,
no `base64` crate in Cargo.lock.

(m) **Pump live-send predicate missed `authRequired` — deadlock, found
by Gate 1.** The pump's live-send rule (`pump_handle_text`, server.rs)
listed only blocked `beforeRequestSent`/`responseStarted`; a blocked
`network.authRequired` batch fell into `deferred`, which only flushes
after the command completes — but the navigate can only complete after
the decision the client never saw. First symptom: Gate 1 hung >4 min on
step 2 (server + node both alive, idle; fixture got the unauthenticated
GET, zero events arrived). A minimal raw probe reproduced it exactly.
Fix: `authRequired` joins the predicate (extracted as
`batch_has_blocked_event`, Gate 0 test
`batch_has_blocked_event_covers_all_three_pause_types`, BiDi lib 53→54).
This is the M61 deviation (a) class of bug, one milestone later — any
future blocked event type must join this list.

(n) **Pump must not reorder deferred events ahead of a live blocked
batch — `page.goto()` resolved to null, found by Gate 1.** After (m)
was fixed, step 2 failed fast with `resp2` null. Mechanism, verified in
Puppeteer source: the Navigation is created from
`browsingContext.navigationStarted` and only adopts requests arriving
AFTER it (`Navigation.#initialize` subscribes to 'request' at creation;
`#matches` adopts the first navigation id). The engine emits
`navigationStarted` (via `begin_navigation`) BEFORE the RWS, but the
pump deferred it (no blocked event in its batch) while the blocked auth
batch went live — so Puppeteer created the Request before the Navigation
existed, the Navigation never adopted it, and `goto()` resolved to null
(the deferred `responseStarted` still set `#response` on the orphaned
Request — the data was there, the Navigation just never saw it). Latent
since M60 (a blocked BRS goes live the same way) — no earlier gate read
`goto()`'s return value after a paused navigation, so it went unnoticed.
Fix: when a blocked batch goes live, the pump flushes what it deferred
earlier in the same pump FIRST, in order (true arrival order), then the
batch. Gate 1 step 2 (`resp2.status() === 200`) is the pin. (Borrow
note: `deferred.drain(..)` holds the borrow across the early return —
E0505 — so the drained events are collected into an owned `Vec` first.)

(o) **Gate 2 test bug (implementation correct).** Two `authChallenges`
assertions compared `JSON.stringify` of objects whose keys serialize in
insertion order (`{"realm":...,"scheme":...}` vs the expected
`{"scheme":...,"realm":...}`) — values were correct; replaced by
field-by-field comparison (same class as the M63 `[] === []` fix).

## 6. Gates and numbers

- **Step 0 probe** (`~/workspace/m64-logs/step0-probe.log`, exit 0):
  `network.continueWithAuth` → `Protocol error
  (network.continueWithAuth): unknown method`; `addIntercept {phases:
  ["authRequired"]}` → `invalid argument... phase "authRequired" is not
  supported (only "beforeRequestSent" and "responseStarted" in Tier 1)`;
  `page.authenticate({username: 'user', password: 'pass'})` → same
  Protocol error; navigate `/basic` → 401 document loads
  (`UNAUTHORIZED-MARKER`, exactly 1 hit). Probe note: `conn.send`
  THROWS a ProtocolError for error replies instead of returning
  `{type: 'error'}` — the probe was fixed to catch instead of checking a
  return value (first run failed on the probe's own assertion, not on the
  gap).
- **Gate 0:** BiDi lib **54/54** (M63: 48; +5 auth tests — see §6.1 — +1
  pump test, §5(m)); resource lib **56/56** (M61: 46; +10 — 5 intercept
  parse/encode + 5 loader); engine intercept **12/12** (M61: 7; +5).
  Builds debug + release exit 0 (rebuilt after the §5(m)/(n) pump fixes).
- **Gate 1** `puppeteer-network-auth-bidi.mjs` (NEW, REAL gate):
  **ALL STEPS OK, 27 assertions** — (1) control: no authenticate → 401
  document loads; (2) `page.authenticate({username: 'user', password:
  'pass'})` → navigate `/basic` → 200 + marker, exactly one `request` /
  one `response` event; (3) wrong credentials → 401 loads (one-retry, no
  hang); (4) `page.authenticate(null)` → 401 loads (intercept removed);
  (5) subresource `/basic-img` behind auth → image loads after
  authenticate (loader path), `/basic-js` script runs; (6) new tab after
  authenticate → `/basic` resolves 200 (M63 auto-arm).
- **Gate 2** `raw-network-auth-bidi.mjs` (NEW, PRIMARY for spec shapes):
  **ALL STEPS OK, 82 assertions** — A (blocked `authRequired`
  field-for-field: `isBlocked: true`, `intercepts: ["intercept-1"]`,
  `response.authChallenges == [{scheme: "Basic", realm: "Veyra"}]`,
  `response.status == 401`, exactly one `beforeRequestSent` before it,
  no duplicates, `continueWithAuth` provideCredentials → 200 +
  `responseCompleted`, exactly ONE `responseStarted` after the retry);
  B (Digest-only → `authChallenges == [{scheme: "Digest",...}]`,
  provideCredentials resumes with the 401 — Tier 2, pinned, 1 hit);
  C (`default` and `cancel` both resume with the 401 — per §7.5.5.5 as
  read); D (wrong-phase decisions + `failRequest` at Auth →
  `invalid argument`, entry NOT consumed — a correct `continueWithAuth`
  afterwards still works); E (unknown request → `no such request`
  verbatim; unknown context in addIntercept → `no such browsing
  context`); F (second session: no blocked event — per-session arming;
  post-remove: no pause).
- **Gate 3:** the four CDP scripts (`playwright-intercept`,
  `cdp-intercept`, `playwright-network`, `cdp-network`) all
  `{"ok":true}`; M59/M60/M61/M62/M63 BiDi scripts 10/10 ALL STEPS OK,
  unmodified except the §5(g) contract updates.
- **Regression:** runner **65/66** + raw **6/6** = 71/72. The single
  failure is `playwright-wikipedia.mjs` — PROVEN environmental (the known
  flake): the runner log shows `FAIL: goto failed: page.goto: Timeout
  10000ms exceeded`; the release 30 s copy (only the four `10_000` →
  `30_000` strings changed, `diff`-verified, run with `VEYRA_BIN` =
  release, copy deleted after) returns
  `{"ok":true,"ms":5717,"title":"Internet - Wikipedia"}`.
- **Battery** (driver `~/workspace/m64-logs-v/run-battery.sh`, 22.8 min
  wall — VM load, no conclusion drawn): default **1121/0**, real-text
  **1141/0**, no-default **1121/0**, stub **45/0**, paint **38/0**, bidi
  **75/0** (lib 54 + integration 21), devtools **106/0**. Every total is
  exactly +21 over M63 (1100/1120/1100/45/38/69/106) = the 21 new Gate 0
  tests (6 BiDi lib + 10 resource lib + 5 engine intercept); no flakes.
- **M11 hashes:** style `m11_style_hashes_unchanged` ✓, geometry
  `m11_geometry_hashes_unchanged` ✓ (both exit 0).
- **Fuzz:** **2000/2000, 0 panics** (slowest 19,610 µs).
- **True no-default:** **70 passed / 47 failed** (exit 101, expected);
  failed set normalized-diffed against M63's: **identical 47/47**.

### 6.1 Gate 0 detail

- BiDi lib 54: +5 new — `auth_pause_converts_to_blocked_auth_required`,
  `auth_pause_flushes_held_rws_first`,
  `auth_pause_no_match_auto_continues`, `continue_with_auth_validation`,
  `auth_phase_validation`; +1 — `batch_has_blocked_event_covers_all_three_pause_types`
  (§5(m)). `add_intercept_validation`'s Tier-2 `authRequired` rejection
  replaced by the M64 positive case (alone + mixed with
  `beforeRequestSent`), tail cases renumbered json!(4)/json!(5) →
  json!(5)/json!(6) and 6/7/8/9 → 7/8/9/10.
- Resource lib 56: +10 — 5 intercept parse/encode tests (Basic with
  realm; multiple in order; no-realm → `""`; quoted-comma + malformed →
  empty; `basic_auth_header` vectors `user:pass` →
  `Basic dXNlcjpwYXNz`) + 5 loader tests (request-phase refusal; auth
  retry resolves script; wrong-credentials pauses once; Digest-only never
  retries Basic; no-credentials resumes with 401).
- Engine intercept 12: +5 new — resolves basic document; wrong
  credentials pauses once; default resumes with 401; Digest-only never
  retries; resolves basic subresource.
- TestServer (`crates/veyra-engine-api/tests/server.rs`): new
  header-dependent routes after the match (M42 cookie-route pattern):
  `/basic` (401 + `WWW-Authenticate: Basic realm="Veyra"` +
  `UNAUTHORIZED-MARKER` unless `Authorization: Basic dXNlcjpwYXNz` → 200
  + `SECRET-MARKER`), `/basic-digest` (always 401 + Digest challenge +
  `DIGEST-MARKER`), `/basic-js` (script behind the same Basic gate; authed
  → sets `#t` to `'authed'`); `/page-auth.html` added to the route table.
- CannedClient (`crates/veyra-resource/src/loader.rs` tests): `auth` map
  (URL → (expected `Authorization`, success response)) + `with_auth`
  constructor + `loader_with_auth` helper; `fetch_raw_with_headers`
  returns the success response when the passed headers carry the expected
  Authorization value, else falls through to the plain route (the 401) —
  so the loader retry test proves the retried response is USED, not just
  sent.
- Compile fixes during implementation: (1) Two pre-existing test hooks
  matching exhaustively on `InterceptPhase` needed Auth arms: loader.rs
  test at :2059 (M61 refusal test) and :1998 (M61 consult-count test),
  plus three hooks in `crates/veyra-engine-api/tests/intercept.rs`
  (:122,:160,:182 — all M61 tests, fixtures have no 401s, arms are
  `cont()` for exhaustiveness only). (2) A `muse.edit` leaked a literal
  `\n` into line 175 of `tests/intercept.rs` — fixed with a python
  one-liner. (3) The new `CannedClient.auth` map type was written as
  `Vec<u8>)>)>` (extra `>` between the parens) in 3 places — fixed by
  script to `Vec<u8>))>`; lesson: count `<` vs `>` (3 vs 4 gave it away).

## 7. Parent verification (independent)

The parent read the implementation, re-ran every gate from its own
builds, and re-verified the spec and driver claims. Every builder number
below was reproduced exactly, except the regression (parent 71/72 vs
builder 71/72 — same sole failure, same proof) and the battery
(parent-run numbers in §7.10).

### 7.1 Implementation matches the plan

- The actor's `AuthPaused` branch (actor.rs:2441–2467) requires BOTH the
  response payload AND a non-empty challenge list, else fail-open to
  plain `Continue` without sending — a pause the server cannot build
  never blocks the engine thread.
- The document consult (lib.rs:3202–3332) and the loader consult
  (loader.rs:817–925) mirror each other exactly: 401 + parseable
  challenges → consult; `provideCredentials` re-issues the same request
  with `Authorization: Basic` ONLY when a Basic challenge is present
  (Digest-only falls through to resume with the 401 — the Tier 2 guard
  lives in the engine, not just the dispatch layer); the retried response
  replaces `resp`/`result` wholesale under the SAME network request id;
  the consult runs once, so a second 401 loads as a normal document (the
  one-retry rule is structural, not a flag). Wrong-phase decisions are
  refused honestly at the engine level too (defense in depth — the
  dispatch layer rejects them first).
- The `AuthPaused` arm (dispatch.rs:2780+) flushes the held RWS first via
  `take_held_raw`, builds the blocked event from the pause, records
  pending with `InterceptPhase::Auth`, and sends regardless of
  subscription. The CDP arm (devtools server.rs:4845) auto-continues and
  emits nothing. `is_network_decision` gains `network.continueWithAuth`
  (dispatch.rs:180).

### 7.2 Deviation (d) verified in the driver source

Puppeteer `bidi/core/Request.js:92–104` — the comment literally says
"This is a workaround to detect if a beforeRequestSent is for a request
sent after continueWithAuth. Currently, only emitted in Firefox." No
second `beforeRequestSent` is needed: without one, the original Request
adopts the retried response (same id, same redirectCount). Pinned by
Gate 1 step 2 (one `request` event, one `response` event) and Gate 2
phase A (exactly one `beforeRequestSent` before the `authRequired`).

### 7.3 Deviation (i) verified from the spec — and a plan error owned

The parent read the "update the response" steps directly (spec
L8040–8115): step 5 rejects `continueResponse` ONLY when the phase is
`beforeRequestSent`; step 6's assert (response null → phase is
`beforeRequestSent`) cannot fire at Auth because the response exists.
Neither `continueResponse` nor `provideResponse` at `authRequired` is
explicitly rejected by the spec text as written — the phase-ownership
rejection is Veyra's rule (the M61 rule: each decision command belongs
to its phase), not a spec step. Accepted as an honest deviation.

**Plan error, owned by the parent:** the M64 plan cited §7.5.5.6 for
provideResponse. The actual spec has `disownData` at §7.5.5.6;
provideResponse is §7.5.5.9. The builder's spec re-read caught it
(§5(h)) — the plan's section numbers for the decision commands were
stale, the implementation's behaviour is right.

### 7.4 Deviations (a), (b), (f) accepted

- (a) `default`/`cancel` observably identical: §7.5.5.5 as read gives
  `default` no credential-setting step, so both resume with the 401.
  Single variant, pinned by Gate 2 phase C.
- (b) Digest Tier 2 enforced in the engine (the guard is in the consult
  sites, §7.1), pinned by Gate 2 phase B (one fixture hit: no retry).
- (f) No RR-suppression marker needed: the record (RR/LF) is emitted
  only AFTER the auth decision on both paths, and the blocked event is
  `authRequired`, not `responseStarted` — there is no second
  `responseStarted` to suppress. Pinned by Gate 2 phase A (exactly one
  `responseStarted`, status 200, after the retry).

### 7.5 Deviations (m) and (n) — real pump fixes, both verified by reading

- (m) `batch_has_blocked_event` (server.rs:746) lists all three methods
  with the `isBlocked` check, and the Gate 0 test pins all three plus
  the mixed `[unblocked RWS, blocked authRequired]` batch. The original
  predicate listed only `beforeRequestSent`/`responseStarted`, so a
  blocked auth batch sat in `deferred` until the navigate completed —
  and the navigate could only complete after the decision the client
  never saw. A genuine deadlock, found by Gate 1, fixed correctly.
- (n) The blocked branch (server.rs:621–657) drains `deferred` into an
  owned `Vec` first (the E0505 borrow note is real — `deferred.drain(..)`
  cannot hold the borrow across the early return), sends the flushed
  events in order, then the batch. The mechanism checks out against
  Puppeteer's Navigation creation from `navigationStarted`: a blocked
  batch overtaking it leaves the navigation requestless and `goto()`
  resolves to null. Latent since M60 — no earlier gate read `goto()`'s
  return after a paused navigation. Gate 1 step 2 (`resp2.status() ===
  200`) is the pin.
- **Standing rule from (m):** any future blocked event type must join
  `batch_has_blocked_event`. The test is named for "all three pause
  types" — when a fourth appears, the test name and the predicate both
  need updating.

### 7.6 Deviation (j) — CORRECTED, the eval overclaims

Gate 1 step 6 does NOT prove M63 auto-arm, and the eval's §5(j)
reasoning is wrong. `pageB.authenticate()` adds pageB's OWN intercept
(`bidi/Page.js:650` — `#toggleInterception` keys on the Page's own
`#authInterception` field, initially unset), so the new tab's request
would pause and resolve 200 even with NO auto-arm at all. What step 6
actually proves: the auth flow works on a new tab (pause → decision →
200 + SECRET-MARKER). The auto-arm for `authRequired` is inherited from
M63's phase-agnostic `Created` arm (it keys on `contexts.is_none()`
only, never on phase) — no M64 gate isolates it. **Follow-up:** a Gate 2
phase asserting that a new tab's blocked `authRequired` carries the
GLOBAL intercept id in its `intercepts` list would isolate the auto-arm
for the auth phase. The milestone is unaffected; only the claim is
corrected.

### 7.7 Contract updates (g) verified minimal

The M60 raw script (:292–308) and the M61 raw script (:550+) replace
the old `authRequired` → `invalid argument` assertion with a positive
add+remove, with a comment citing the M61 precedent. Same promotion
pattern as M57/M61 — legitimate.

### 7.8 The auth event carries the real method

`bidi_request` (dispatch.rs:3053) takes `method: &str` and passes it
through; the `AuthPaused` arm passes the variant's real method. The M59
"GET" hardcode applies only to the network-log-built response/error
events (whose variants carry no method), not to auth.

### 7.9 Parent-run numbers (logs `~/workspace/m64-logs-v/`)

- Builds debug + release exit 0.
- **Gate 0:** BiDi lib **54/54** (all six new test names present and ok),
  resource lib **56/56**, engine intercept **12/12**.
- **Gate 1** `puppeteer-network-auth-bidi.mjs`: **ALL STEPS OK, 27
  assertions** (28 ` OK$` lines = 27 + summary).
- **Gate 2** `raw-network-auth-bidi.mjs`: **ALL STEPS OK, 82
  assertions** (83 ` OK$` lines).
- **Gate 3:** CDP 4/4 `{"ok":true}` + M59–M63 BiDi 10/10 ALL STEPS OK.
- **Regression:** runner **65/66** + raw **6/6** = **71/72**. The sole
  failure is `playwright-wikipedia.mjs` — PROVEN environmental in the
  parent's own run: `FAIL: goto failed: page.goto: Timeout 10000ms
  exceeded.`; the release 30 s copy (only the four `10_000` → `30_000`
  strings changed, `diff`-verified, copy deleted after) returns
  `{"ok":true,"ms":14550,"title":"Internet - Wikipedia"}` — the network
  is slow today (14.55 s even on release), so the debug 10 s timeout is
  not a regression.

### 7.10 Battery / M11 / fuzz / true-no-default (parent run)

- **Battery** (driver `~/workspace/m64-logs-v/run-battery.sh`, 701 s wall):
  default **1121/0**, real-text **1141/0**, no-default **1121/0**, stub
  **45/0**, paint **38/0**, bidi **75/0** (lib 54 + integration 21),
  devtools **106/0**. Every total is exactly +21 over M63
  (1100/1120/1100/45/38/69/106) = the 21 new Gate 0 tests (6 BiDi lib +
  10 resource lib + 5 engine intercept); no flakes.
- **M11 hashes:** style `m11_style_hashes_unchanged` ✓, geometry
  `m11_geometry_hashes_unchanged` ✓ (both exit 0).
- **Fuzz:** **2000/2000, 0 panics** (slowest 20,375 µs).
- **True no-default:** **70 passed / 47 failed** (exit 101, expected);
  failed set normalized-diffed against the builder's list: **identical
  47/47**.

