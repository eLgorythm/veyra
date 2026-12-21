# M64 Plan — BiDi `network.continueWithAuth` (authRequired phase)

## §1 — Scope

M60 made the request phase blockable, M61 the response phase. M64 makes the
**auth phase** blockable: `network.addIntercept` with the `authRequired` phase
+ `network.continueWithAuth`, so a 401 challenge pauses, the driver supplies
credentials, and the engine retries with an `Authorization` header.

**Headline (honest):** `page.authenticate({username, password})` works over
BiDi — a Basic-auth navigation resolves to 200. Unlike M61's
`continueResponse` (which Puppeteer 25.16.0 NEVER sends), this one has a real
Puppeteer API, so **Gate 1 is a real Puppeteer gate**.

**What is NOT in scope:**

- **Digest auth is Tier 2.** Basic only in this milestone. A Digest-only
  challenge is still surfaced in the event (`authChallenges` carries the
  scheme); `provideCredentials` against a Digest-only challenge resumes with
  the 401 response (documented deviation, pinned in Gate 2) — never a silent
  Basic attempt against a Digest server.
- **407 / proxy auth is out of scope.** Veyra has no proxy support
  (recorded limitation). A 407 loads as a normal document, no pause.
- **CDP auth support is NOT built.** The CDP server auto-continues an auth
  pause immediately (same shape as M61's `ResponsePaused` arm) — CDP has no
  authRequired support.
- **No credential storage.** Credentials live only in the in-flight decision;
  nothing is persisted, nothing is cached across requests. Each 401 pauses
  afresh (within the one-retry rule below).

## §2 — Audit (parent, verified before this plan)

### §2.1 The engine has NO 401/407 challenge surfacing today

`grep WWW-Authenticate|Proxy-Authenticate` over `veyra-net` + `network.rs`
finds nothing except `status_text` 401 => `"Unauthorized"`
(`crates/veyra-engine-api/src/network.rs:86`). A 401 is a normal response
(M39: 4xx loads as a document). The HTTP client (hyper, `veyra-net`) never
retries with credentials.

### §2.2 The spec (W3C WebDriver BiDi WD 2026-06-22, parent-read)

- `network.authRequired` event (§7.5.6.1) = `{BaseParameters, response:
  ResponseData}`. The trigger steps assert the response data contains
  `authChallenge`; when `isBlocked` is true the blocked-request map stores
  (request, `"authRequired"`, response) and awaits "continue request".
- `network.AuthChallenge` (§7.5.4.1) = `{scheme: text, realm: text}`. The
  "to given response" steps: status 401 → `WWW-Authenticate`, 407 →
  `Proxy-Authenticate`, else null; parse the header value into challenges per
  RFC 9110, extract scheme + realm.
- `network.AuthCredentials` (§7.5.4.2) = `{type: "password", username:
  text, password: text}`.
- `network.continueWithAuth` parameters (§7.5.5.5 — READ IT, do not trust
  this summary): `{request, (action: "provideCredentials", credentials:
  AuthCredentials) | (action: "default" | "cancel")}`. Unknown request → `no
  such request`; phase not `authRequired` → `invalid argument`.
- `failRequest` at `authRequired` → `invalid argument` (§7.5.5.7 step 5 —
  the ONLY phase failRequest rejects).
- **Field-name trap (parent finding):** the trigger steps say the response
  data contains `"authChallenge"` (singular), but the "get the response
  data" steps (§7.5.4, ~L8867/L8960) set the field `authChallenges`
  (PLURAL, `[*network.AuthChallenge]`) on `ResponseData`. Read those steps
  and emit what the spec's data-production actually says; verify against
  what Puppeteer reads (below). Do not guess.
- **Read before coding:** §7.5.5.5 (continueWithAuth), §7.5.5.6
  (provideResponse — which phases it is valid at), §7.5.5.7 (failRequest),
  §7.5.4.1/§7.5.4.2, and the "get the response data" steps. The spec URL is
  `https://www.w3.org/TR/2026/WD-webdriver-bidi-20260622/`.

### §2.3 Puppeteer CAN use this (parent-verified in source)

- `bidi/core/Request.js:108` — `sessionEmitter.on('network.authRequired',
  ...)`: fires only when `event.context === browsingContext.id`,
  `event.request.request === this.id`, AND `event.isBlocked` is true →
  emits `'authenticate'`. It does NOT read `authChallenges` itself.
- `bidi/Page.js:650` — `async authenticate(credentials)` →
  `#toggleInterception([Bidi.Network.InterceptPhase.AuthRequired], ...,
  Boolean(credentials))` → `browsingContext.addIntercept({phases:
  ['authRequired']})` — a GLOBAL intercept (no `contexts`). M63's auto-arm
  covers pages opened after the call, for free.
- `bidi/core/Request.js:95-104` — the redirect logic treats a new request
  WITH an `Authorization` header where the previous had none as
  `isAfterAuth` (a continuation, not a fresh request). This is the
  driver-side shape the engine's retry must be compatible with — see §2.5.

### §2.4 The pause point (engine)

The M61 response-phase consult is the natural place: the response is already
in memory, so the auth pause — like the response pause — gates CONSUMPTION,
not the wire. The hook is consulted a THIRD time per request, only when the
response is a 401 carrying `WWW-Authenticate`:

- **Document** — `navigate_network_impl` (`lib.rs:2914`), after the M61
  response consult (~3089): if `resp.status == 401` and a
  `WWW-Authenticate` header is present, consult the hook with
  `phase: Auth` and the parsed challenges. The decision is applied to the
  fetch, not to `resp` in place (see §2.5).
- **Subresources** — `fetch_many_with_hook` phase 3 (`loader.rs:725`), same
  condition, per entry, after the batch fetch, before the ≥400 branch (a 401
  IS a response and pauses like any other — same rule as M61).
- `Err(e)` never pauses. Cached 401s pause like fresh ones (same rule as
  M61). `data:` never pauses. Redirect hops never pause individually (the
  client follows redirects internally; only the FINAL response pauses).

### §2.5 The retry (design decision, parent-made)

On `provideCredentials`, the engine **re-issues the same request with an
`Authorization: Basic <base64(user:pass)>` header added to the default
headers**, using the existing `fetch_raw_with_headers` /
`fetch_raw_with_headers_no_cache` client API (`client.rs:337,350` — the
request-phase `Continue { headers }` path already re-issues this way, so no
new client API is needed). The retry reuses the SAME network request id:
the driver's `Request` object is keyed by it, the `authRequired` handler
matches `event.request.request === this.id`, and the response events for the
retried fetch must arrive under that id for the driver to adopt them.
(Verify against `Request.js:95-104` `isAfterAuth` and the `responseStarted`
handler at :128 — if the driver needs a second `beforeRequestSent` to adopt
the retried response, say so in §5 with the evidence; do not silently emit
one.)

**One-retry rule (parent-made, non-negotiable):** after a credential retry,
a second 401 does NOT pause again — it loads as a normal 401 document.
Carry the retry mark on the consult (a flag in the query or a local boolean
at each consult site — pick the smaller diff, document it). An infinite
401 loop is a bug, not a feature.

**`default` and `cancel`:** read §7.5.5.5 and follow it exactly. The
working hypothesis (VERIFY against the spec text): both resume with the
response — the 401 loads as a document. If the spec says otherwise, the
spec wins and §5 records the correction.

### §2.6 Types (extend, do not fork)

- `InterceptPhase` gains `Auth` (`intercept.rs`). `InterceptQuery` gains
  `auth_challenges: Vec<(String, String)>` (scheme, realm), present exactly
  when `phase == Auth` — same shape discipline as M61's `response` field.
  Parse challenges in `veyra-resource` (RFC 9110 challenge list: comma
  separated `Scheme param=value, ...`; `realm` is the only parameter kept;
  malformed header value → no challenges → no pause, the 401 loads).
- `InterceptDecision` gains `ContinueWithAuth { credentials:
  Option<(String, String)> }`: `Some` = retry with Basic;
  `None` = resume with the 401 response (covers both `default` and
  `cancel` — the server maps both actions to it; if the spec distinguishes
  them observably, split the variant and say so in §5).
- A `ContinueWithAuth` arriving at Request/Response phase is a programming
  error — refuse honestly (`NetError::Io`, same shape as M61's
  "continueResponse is only valid at the response phase"). A
  `Continue`/`ContinueResponse`/`Fulfill` arriving at the Auth phase is
  likewise refused at the DISPATCH layer (wrong-phase → `invalid argument`,
  entry NOT consumed — same rule as M61).
- New `TargetEvent::AuthPaused` (actor.rs, mirroring `ResponsePaused`):
  target id, interception id, url, method, resource type, network request
  id, status (401), headers, challenges, from_cache, version,
  redirect_count, body_len, decision_tx. The actor closure branches on
  `query.phase` (~2360) — add the Auth branch; a query without challenges
  fails open to plain `Continue` without sending.
- The CDP server gains an `AuthPaused` arm that auto-continues IMMEDIATELY
  and emits NOTHING (same shape as the `ResponsePaused` arm, server.rs:4829
  — the arm must exist even in a CDP-only process because the actor
  consults the hook whenever installed).

### §2.7 BiDi side

- `network_add_intercept` accepts `authRequired` (alone or mixed with the
  other phases). `matching_intercept_ids_for_phase` generalizes (M61
  precedent). The phase is added to the `InterceptPhase` wire enum;
  `authRequired` in `addIntercept` currently → `invalid argument` (Step 0
  pins this).
- The `AuthPaused` arm (dispatch.rs, next to the `ResponsePaused` arm):
  no matching intercept → auto-continue, no event; else **flush the held
  RWS FIRST** (M61 deviation (a) machinery — the RWS hold is
  phase-agnostic since M61, and an `authRequired` intercept arms the
  target so `session_arms_target` holds it), build the blocked
  `network.authRequired` FROM THE PAUSE (status/headers via `bidi_response`
  on a CDP-shaped JSON + `authChallenges: [{scheme, realm}]`; `navigation`
  via `navigation_for(kind, request_id)`; `redirectCount` = the pause's
  final hop count; timestamp = pause time), record pending with
  `InterceptPhase::Auth`, send REGARDLESS of subscription (must-deliver
  control message, M60 precedent).
- **RR-suppression, same pattern as M61:** the auth pause happens BEFORE
  `ResponseReceived` is emitted, so the RR branch must consume a
  suppression marker for the retried response and skip the second
  `responseStarted` — exactly one `responseStarted` per request id. The LF
  branch consumes the marker WITHOUT suppressing the `fetchError`. (If the
  retried fetch itself 401s a second time, the one-retry rule means no
  second pause: the 401 response flows through the normal RR/LF path.)
- `network_continue_with_auth` arm + `network_decision_inner` phase check:
  `continueWithAuth` valid ONLY at phase Auth; `continueRequest` /
  `continueResponse` / `provideResponse` / `failRequest` at Auth →
  `invalid argument` (failRequest per §7.5.5.7 step 5; the others per
  §7.5.5.5/§7.5.5.6 — read them). Param validation first → pending PEEK →
  phase check → remove+send (M61 deviation (b) ordering). `credentials`
  must be `{type: "password", username, password}` (missing/wrong type →
  `invalid argument`); non-null `credentials` with `action: "default"` /
  `"cancel"` → `invalid argument`. Unknown id → `no such request` verbatim.
- `is_network_decision` (server.rs:548) gains `"network.continueWithAuth"`
  — else a paused navigate DEADLOCKS (the M60 pump lesson).
- `Session.pending` stays the 3-tuple `(u64, InterceptPhase,
  Sender<InterceptDecision>)` — `InterceptPhase` just gains a variant.

## §3 — Files changed (expected)

- `crates/veyra-resource/src/intercept.rs` — `InterceptPhase::Auth`,
  `InterceptQuery.auth_challenges`, `InterceptDecision::ContinueWithAuth`,
  challenge parsing + tests.
- `crates/veyra-resource/src/loader.rs` — phase-3 auth consult + retry.
- `crates/veyra-engine-api/src/lib.rs` — document auth consult + retry.
- `crates/veyra-devtools/src/actor.rs` — `TargetEvent::AuthPaused` + the
  closure branch.
- `crates/veyra-devtools/src/server.rs` — CDP `AuthPaused` arm
  (auto-continue, emit nothing).
- `crates/veyra-bidi/src/dispatch.rs` — `authRequired` in addIntercept,
  `AuthPaused` arm, `network_continue_with_auth`, decision phase checks,
  RR-suppression marker.
- `crates/veyra-bidi/src/server.rs` — `is_network_decision` gains the
  method.
- `crates/veyra-bidi/src/session.rs` — doc comment (authRequired is a
  phase like the others).
- Tests + two new gate scripts (below). No other crates.

## §4 — Gates

**Step 0 probe (before any code, log it):** `network.continueWithAuth` →
`unknown method`; `addIntercept` with `authRequired` → `invalid argument`;
`page.authenticate({username, password})` → Protocol error; navigate to the
Basic fixture → 401 document loads, no pause, no event.

**Fixture:** the gate scripts' local HTTP server gains `/basic` (401 +
`WWW-Authenticate: Basic realm="Veyra"` unless `Authorization: Basic
dXNlcjpwYXNz` (user:pass) → 200 + marker body) and `/basic-digest` (401 +
`WWW-Authenticate: Digest realm="Veyra", nonce="..."` always → 401).
Subresource fixture: `/basic-img` (an image behind the same Basic gate).

**Gate 0 — unit tests (new):**

- `veyra-resource`: challenge parsing — `Basic realm="Veyra"` → one
  challenge; multiple challenges (`Basic ..., Digest ...`) → both, order
  kept; no `realm` → empty realm; malformed value → no challenges; 407
  header name is NOT parsed here (engine only consults on 401).
- `veyra-bidi` lib: `addIntercept` accepts `authRequired` (alone + mixed);
  `continueWithAuth` validation (missing request, bad action, bad
  credentials type, credentials with `default`/`cancel` → `invalid
  argument`); wrong-phase decisions rejected without consuming the entry;
  `failRequest` at Auth → `invalid argument`.
- `veyra-engine-api` intercept tests: one-retry rule (second 401 loads,
  no second pause); `default`/`cancel` resume with the 401 response.

**Gate 1 — Puppeteer (`puppeteer-network-auth-bidi.mjs`, NEW, REAL gate):**

1. Control: no authenticate → 401 document loads, body is the 401 marker.
2. `page.authenticate({username: 'user', password: 'pass'})` → navigate
   `/basic` → 200, body marker, `response.status()` 200.
3. Wrong credentials → 401 document loads (one-retry rule, no hang).
4. `page.authenticate(null)` → navigate → 401 loads (intercept removed).
5. Subresource: page with a `/basic-img` behind auth → after authenticate,
   the image loads (loader path).
6. New tab after authenticate → `/basic` resolves 200 (M63 auto-arm
   covers it — assert it, do not assume it).

**Gate 2 — raw BiDi (`raw-network-auth-bidi.mjs`, NEW, PRIMARY for spec
shapes):** phases A–F: A (blocked `authRequired` field-for-field:
`isBlocked: true`, `intercepts: ["intercept-1"]`, `response.authChallenges
== [{scheme: "Basic", realm: "Veyra"}]`, `response.status == 401`, exactly
one `beforeRequestSent` before it, no duplicates, `continueWithAuth`
provideCredentials → 200 + `responseCompleted`); B (Digest-only →
`authChallenges == [{scheme: "Digest", ...}]`, provideCredentials resumes
with the 401 — the Tier 2 deviation, pinned); C (`default` and `cancel`
both resume with the 401 — per §7.5.5.5 as read); D (wrong-phase decisions
+ `failRequest` at Auth → `invalid argument`, entry NOT consumed — a
correct `continueWithAuth` afterwards still works); E (unknown request →
`no such request` verbatim; unknown context in addIntercept → `no such
browsing context`); F (second session: no blocked event — per-session
arming; post-remove: no pause).

**Gate 3 — no regression:** the four CDP scripts + M59/M60/M61/M62/M63
BiDi scripts, unmodified, all green.

**Regression + battery:** the standard drivers (`run-regressions.sh`,
`run-battery.sh` copied from `~/workspace/m63-logs-v/`, `L=` updated
FIRST). Expect +N over M63 (1100/1120/1100/45/38/69/106) where N = the new
Gate 0 tests; true-no-default 70/47 with the failure set normalized-diffed
against M63's.

## §5 — Deviations / Tier 2 (decide during build, record each)

- (a) `default` vs `cancel` semantics — follow §7.5.5.5 exactly; if the
  spec distinguishes them observably, split the decision variant.
- (b) Digest — Tier 2, surfaced but not answered (see §1).
- (c) 407 — out of scope, loads as a document (see §1).
- (d) If the driver needs a second `beforeRequestSent` for the retried
  response (§2.5), that is a design change — record the Puppeteer-source
  evidence, do not silently emit one.
- (e) If `bidi_response` cannot carry `authChallenges` without a helper
  change, extend the helper (do not hand-build the response JSON in the
  arm).

## §6 — Risks

- The retry re-issues the fetch: the network log must record the retried
  fetch under the SAME request id (else `network.getData` and the driver's
  request tracking split). Check `record_document_response` /
  `record_document_ok` and the loader's per-entry record — a second record
  under a new id is a bug.
- The pump: `continueWithAuth` MUST be in `is_network_decision` (M60
  lesson). A paused navigate that deadlocks means this was missed.
- The auth pause fires on EVERY 401 with a challenge while an
  `authRequired` intercept is armed — including subresource 401s on pages
  the user did not expect (e.g. a tracking pixel behind auth). That is the
  spec's behaviour; do not scope it down silently.
